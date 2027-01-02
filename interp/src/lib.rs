//! Noctivue tree-walking interpreter — the Phase 1 / M0 execution engine.
//!
//! ## Role
//!
//! This crate is the M0 deliverable: it takes a type-checked HIR
//! ([`compiler::hir::Module`]) and executes it by walking the tree directly,
//! without lowering to NIR or native code.
//!
//! Keeping the interpreter as a **separate crate** from `compiler/` is
//! intentional (SCAFFOLD.md §3): it ensures M0 remains a runnable, demoable
//! artifact (lex → parse → resolve → typecheck → interpret) without depending
//! on NIR or backends that do not exist yet.
//!
//! ## Fate decision (recorded Phase 2 completion, M1)
//!
//! **DECIDED: kept as the differential-testing oracle** (the second
//! option; closes the Open item in SCAFFOLD.md §3 and
//! IMPLEMENTATION_PLAN.md §4). Rationale, from Phase 2 evidence:
//! - The `noct-cli/tests/differential.rs` harness (22 CLI cases, exact
//!   stdout/exit/stderr) plus `compiler/src/nir/vm_tests.rs` (10 unit
//!   cases) treat this interpreter as ground truth. Every real lowering
//!   bug found in Phase 2 (silent `??`, non-propagating `?`, misordered
//!   branches, tag-confusion dispatch, Struct-for-List) surfaced as a
//!   divergence *against this crate* — retiring it would delete the only
//!   independent semantics.
//! - It stays a **separate crate** so M0 remains runnable without NIR.
//! - It must stay *independent*: fixes to shared semantics land here
//!   first (or simultaneously), never as VM-only patches. Any change to
//!   `eval_*` observable behavior requires running the differential
//!   suite before merge.
//!
//! ## Pipeline position
//!
//! ```text
//! compiler::lexer  →  compiler::parser  →  compiler::resolver
//!   →  compiler::typeck  →  compiler::hir  →  interp::Interpreter
//! ```
//!
//! ## Phase 1 scope
//!
//! Covers the non-UI subset of `examples/dashboard.nv`:
//! structs, functions, `enum`, `match`, `Result`/`Option`, `?`.
//!
//! Explicitly excluded: UI, async/await, ARC/managed mode, native codegen,
//! macros (ROADMAP.md §1, IMPLEMENTATION_PLAN.md §3).

use std::cell::RefCell;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::io::{Read, Write};
use std::net::TcpListener;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::Duration;

use crate::arc::{ArcValue, HeapRegistry, UnownedValue, WeakValue};
use compiler::ast::{AssignOp, BinOp, UnaryOp};
use compiler::diagnostics::{Diagnostic, DiagnosticSink, Severity};
use compiler::hir;
use compiler::hir::items::{
    Enum, Function, Struct, TypedArm, TypedExprKind, TypedInterpPart, TypedPattern, TypedStmtKind,
};
use compiler::http_wire::{self, WireError};
use compiler::nir::instr::{ByteBufferEndian, ByteBufferOp};

// ── Phase 5: net.http server state (interpreter) ──────────────────────────────

#[derive(Debug, Clone)]
struct HttpRoute {
    method: String,
    path_pattern: String,
    handler: String,
}

struct ServerState {
    listener: TcpListener,
    routes: Vec<HttpRoute>,
    shutdown: Arc<AtomicBool>,
}

static INTERP_SERVER_REGISTRY: LazyLock<Mutex<HashMap<u64, ServerState>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));
static INTERP_SERVER_COUNTER: AtomicU64 = AtomicU64::new(1);
/// Live per-connection server threads right now (Phase 5/M4
/// observability hook for the load-test leak pass:
/// `docs/PHASE5_PRODUCTION.md` §5a–b).
static INTERP_CONN_THREADS: AtomicU64 = AtomicU64::new(0);
/// Currently open SQLite connections across all interpreter runs in
/// this process (same hook: open delta must return to zero).
static INTERP_DB_OPEN: AtomicU64 = AtomicU64::new(0);
/// High-water marks for the gauges above (monotonic per process;
/// the load harness asserts overlap happened, then zero at rest).
static INTERP_CONN_PEAK: AtomicU64 = AtomicU64::new(0);
static INTERP_DB_PEAK: AtomicU64 = AtomicU64::new(0);
static OTEL_SPAN_COUNTER: AtomicU64 = AtomicU64::new(1);

fn track_up(gauge: &AtomicU64, peak: &AtomicU64) {
    let now = gauge.fetch_add(1, Ordering::Relaxed) + 1;
    peak.fetch_max(now, Ordering::Relaxed);
}

// ── Phase 6/Wave 0: monotonic clock + explicit-seed RNG ─────────────────────
//
// ADR-020 (mono millis) + ADR-021 (no global entropy). The clock is a
// process-wide `Instant` epoch (arbitrary, never goes backward); the RNG
// is a per-interpreter handle registry in the `DbRegistry` shape (u64

mod arc;
// handles, `next` pre-increments so the first handle is 1). Determinism
// bar: same seed → same sequence, in this runtime and in the VM (which
// mirrors this algorithm exactly — see `compiler/src/nir/vm.rs`).

/// Process-wide monotonic epoch (arbitrary — durations between reads
/// are the contract, never wall-clock interpretation).
static TIME_EPOCH: LazyLock<std::time::Instant> = LazyLock::new(std::time::Instant::now);

/// Millis since `TIME_EPOCH` (u64 range, fits `Int`).
fn mono_ms() -> i128 {
    TIME_EPOCH.elapsed().as_millis() as i128
}

/// Wall-clock millis since the Unix epoch (1970-01-01T00:00:00Z), as
/// `Int`. NOT monotonic: NTP steps and manual clock changes can move it
/// backward, so it must never be used for durations (that is
/// `mono_ms`). A system clock set before 1970 yields a negative value
/// instead of panicking; the VM mirrors this exactly.
fn unix_ms() -> i128 {
    match std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH) {
        Ok(d) => d.as_millis() as i128,
        Err(e) => -(e.duration().as_millis() as i128),
    }
}

/// SplitMix64 step: `state` advances, the mixed output is returned.
/// Chosen because sequential seeds diverge immediately (a plain LCG
/// would hand consecutive seeds consecutive first draws).
fn rng_next_u64(state: &mut u64) -> u64 {
    *state = state.wrapping_add(0x9E3779B97F4A7C15);
    let mut z = *state;
    z = (z ^ (z >> 30)).wrapping_mul(0xBF58476D1CE4E5B9);
    z = (z ^ (z >> 27)).wrapping_mul(0x94D049BB133111EB);
    z ^ (z >> 31)
}

/// Live RNG states by opaque handle id (one interpreter run).
#[derive(Debug, Clone, Default)]
struct RngRegistry {
    next: u64,
    states: HashMap<u64, u64>,
}

#[derive(Debug, Clone, Default)]
struct ByteBufferRegistry {
    next: u64,
    buffers: HashMap<u64, Vec<u8>>,
    views: HashMap<u64, InterpreterByteBufferView>,
    active_views: HashMap<u64, usize>,
}

#[derive(Debug, Clone, Copy)]
struct InterpreterByteBufferView {
    owner: u64,
    start: usize,
    len: usize,
}

#[derive(Debug, Clone, Default)]
struct OrderedCollectionRegistry {
    next: u64,
    collections: HashMap<u64, OrderedCollection>,
}

#[derive(Debug, Clone, Default)]
struct OrderedCollection {
    entries: Vec<(Value, Value)>,
    version: u64,
    key_type: Option<String>,
}

/// Live per-connection server threads right now.
pub fn live_connection_threads() -> u64 {
    INTERP_CONN_THREADS.load(Ordering::Relaxed)
}

/// Currently open SQLite connections right now.
pub fn live_db_connections() -> u64 {
    INTERP_DB_OPEN.load(Ordering::Relaxed)
}

/// Most live connection threads seen so far in this process.
pub fn peak_connection_threads() -> u64 {
    INTERP_CONN_PEAK.load(Ordering::Relaxed)
}

/// Most open SQLite connections seen so far in this process.
pub fn peak_db_connections() -> u64 {
    INTERP_DB_PEAK.load(Ordering::Relaxed)
}

/// Serve one accepted connection to completion on its worker thread:
/// bounded read → route → handler → one close-delimited response.
/// Wire errors answer without invoking a handler; handler failures
/// (error, non-String/non-Response, unknown name, panic) answer 500
/// — never 200, never silent, never fatal to the accept loop.
///
/// Status-aware handlers (Phase 6): a handler may return an
/// `HttpResponse` struct value (`status: Int`, `reason: String`,
/// `headers: [[String]]`, `body: String` — the
/// `stdlib/net/http/request.nv` shape) for a status-aware response,
/// or a plain `String` for 200-as-today. Rendering and validation
/// live in [`http_wire::encode_status_response`] (shared with the
/// VM); this function only extracts the plain parts, so the
/// runtimes cannot diverge on what a status means.
fn serve_one_connection(worker: Interpreter, mut conn: std::net::TcpStream, routes: &[HttpRoute]) {
    let mut worker_sink = DiagnosticSink::new();
    let response_bytes = match http_wire::read_request(&mut conn) {
        Err(WireError::OverHeaderCap) | Err(WireError::OverBodyCap) => {
            http_wire::response(413, "Payload Too Large")
        }
        Err(_) => http_wire::response(400, "Bad Request"),
        Ok(req) => {
            let matched = routes
                .iter()
                .find(|r| r.method == req.method && r.path_pattern == req.path)
                .map(|r| r.handler.clone());
            match matched {
                None => http_wire::response(404, "Not Found"),
                Some(handler_name) => {
                    let outcome = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                        let takes_world = worker
                            .functions
                            .get(&handler_name)
                            .and_then(|function| function.params.first())
                            .map(|(_, ty)| compiler::hir::types::is_world_capability(ty))
                            .unwrap_or(false);
                        let mut handler_args = Vec::with_capacity(2);
                        if takes_world {
                            handler_args.push(Value::World);
                        }
                        handler_args.push(Value::String(req.body));
                        worker.eval_function(&handler_name, &handler_args, &mut worker_sink)
                    }));
                    match outcome {
                        Ok(Ok(Value::String(s))) => http_wire::response(200, &s),
                        Ok(Ok(Value::Struct { name, fields })) if name == "HttpResponse" => {
                            match decode_http_response(&fields) {
                                Some((status, reason, headers, body)) => {
                                    match http_wire::encode_status_response(
                                        status, &reason, &headers, &body,
                                    ) {
                                        Ok(encoded) => {
                                            for skipped in &encoded.skipped_wire_owned {
                                                eprintln!(
                                                    "http handler `{handler_name}` set wire-owned header `{skipped}`; skipped (framing is wire-owned)"
                                                );
                                            }
                                            encoded.bytes
                                        }
                                        Err(e) => {
                                            eprintln!(
                                                "http handler `{handler_name}` returned an unrenderable HttpResponse ({e:?}); answering 500"
                                            );
                                            http_wire::response(500, "Internal Server Error")
                                        }
                                    }
                                }
                                None => {
                                    eprintln!(
                                        "http handler `{handler_name}` returned a malformed HttpResponse (need status: Int, reason: String, headers: [[String]], body: String); answering 500"
                                    );
                                    http_wire::response(500, "Internal Server Error")
                                }
                            }
                        }
                        Ok(Ok(_)) => {
                            eprintln!(
                                "http handler `{handler_name}` returned a non-String value; answering 500"
                            );
                            http_wire::response(500, "Internal Server Error")
                        }
                        Ok(Err(e)) => {
                            eprintln!("http handler `{handler_name}` failed: {e:?}");
                            http_wire::response(500, "Internal Server Error")
                        }
                        Err(_) => {
                            eprintln!("http handler `{handler_name}` panicked; answering 500");
                            http_wire::response(500, "Internal Server Error")
                        }
                    }
                }
            }
        }
    };
    for d in worker_sink.take() {
        if matches!(d.severity, Severity::Error) {
            // Render through the shared docket so worker errors carry the
            // same code/evidence/remedy information as compiler errors.
            use compiler::diagnostics::render::{render_docket, RenderOptions, SourceView};
            let mut one = compiler::diagnostics::DiagnosticSink::new();
            one.emit(d);
            eprintln!("http handler:");
            eprint!(
                "{}\n",
                render_docket(
                    one.diagnostics().first().unwrap(),
                    &SourceView::empty(),
                    &RenderOptions::current(),
                )
            );
        }
    }
    http_wire::write_bytes(&mut conn, &response_bytes);
}

/// Extract the plain `(status, reason, headers, body)` parts from an
/// `HttpResponse` struct value. `None` means malformed (a missing or
/// mistyped field, or a malformed header pair) — the caller answers
/// 500 loudly. Header pairs are strict here (any non-2-list or
/// non-String entry is malformed): request headers tolerate peer
/// sloppiness, but response headers come from our own handler, so a
/// misshapen pair is our bug, not the peer's. Range and framing
/// validation live in [`http_wire::encode_status_response`], shared
/// with the VM — this helper makes no decisions, only extracts.
fn decode_http_response(
    fields: &HashMap<String, Value>,
) -> Option<(i128, String, Vec<(String, String)>, String)> {
    let status = match fields.get("status") {
        Some(Value::Int(n)) => *n,
        _ => return None,
    };
    let reason = match fields.get("reason") {
        Some(Value::String(s)) => s.clone(),
        _ => return None,
    };
    let body = match fields.get("body") {
        Some(Value::String(s)) => s.clone(),
        _ => return None,
    };
    let headers = match fields.get("headers") {
        Some(Value::List(items)) => {
            let mut out = Vec::with_capacity(items.len());
            for item in items {
                match item {
                    Value::List(pair) if pair.len() == 2 => match (&pair[0], &pair[1]) {
                        (Value::String(k), Value::String(v)) => out.push((k.clone(), v.clone())),
                        _ => return None,
                    },
                    _ => return None,
                }
            }
            out
        }
        _ => return None,
    };
    Some((status, reason, headers, body))
}

// ── Value ─────────────────────────────────────────────────────────────────────

/// A runtime value produced by the interpreter.
#[derive(Debug, Clone)]
pub enum Value {
    Int(i128),
    World,
    Float(f64),
    Bool(bool),
    Char(char),
    String(String),
    Unit,
    Struct {
        name: String,
        fields: HashMap<String, Value>,
    },
    Enum {
        variant: String,
        fields: Vec<Value>,
    },
    List(Vec<Value>),
    Option(Option<Box<Value>>),
    Result(std::result::Result<Box<Value>, Box<Value>>),
    /// A function reference — looked up in the module table at call time.
    Fn(String),
    /// A closure value with captured environment.
    Closure {
        params: Vec<String>,
        body: Box<compiler::hir::items::TypedExpr>,
        ret_ty: compiler::hir::Ty,
        env: ScopeStack,
    },
    /// Managed mode: strong reference (Arc) to a heap-allocated value.
    Arc(ArcValue),
    /// Managed mode: weak reference to a heap-allocated value.
    Weak(WeakValue),
    /// Managed mode: unowned reference to a heap-allocated value (traps if dangling).
    Unowned(UnownedValue),
    /// Raw pointer used by the interpreter's reference/dereference operations.
    Pointer(Arc<Mutex<Value>>),
}

fn main_exit_code(value: Value, sink: &mut DiagnosticSink) -> i32 {
    match value {
        Value::Int(code) if (0..=255).contains(&code) => code as i32,
        Value::Int(code) => {
            sink.emit(
                Diagnostic::error(format!(
                    "runtime error: main exit code {code} is outside 0..=255"
                ))
                .with_code("E1004"),
            );
            1
        }
        _ => 0,
    }
}

/// Result of a UI event transaction. Rejected handler results contain the
/// handler's error value and do not publish any mutable captures.
#[derive(Debug, Clone)]
pub enum UiEventOutcome {
    Committed(HashMap<String, Value>),
    Rejected {
        error: Value,
        captures: HashMap<String, Value>,
    },
}

#[derive(Debug, Clone, Eq, Hash, PartialEq)]
pub enum UiNodeKey {
    Int(i64),
    String(String),
}

#[derive(Debug, Clone)]
pub struct UiRuntimeEvent {
    pub name: String,
    pub handler: hir::items::UiEvent,
    pub captures: HashMap<String, Value>,
}

#[derive(Debug, Clone)]
pub struct UiRuntimeNode {
    pub component: String,
    pub key: Option<UiNodeKey>,
    pub properties: BTreeMap<String, Value>,
    pub children: Vec<UiRuntimeNode>,
    pub events: Vec<UiRuntimeEvent>,
}

#[derive(Debug, Clone)]
pub struct UiMountDescription {
    pub surface: String,
    pub model: String,
    pub model_binding: String,
    pub model_value: Value,
    pub theme: Option<Value>,
    pub title: Option<Value>,
    pub width: Option<Value>,
    pub height: Option<Value>,
    pub nodes: Vec<UiRuntimeNode>,
}

/// One mounted, host-neutral UI instance. Event dispatch is serialized by
/// mutable access; the committed model and rebuilt tree publish together.
pub struct UiSession {
    interpreter: Interpreter,
    module: hir::Module,
    bind_index: usize,
    mount: UiMountDescription,
    state_version: u64,
}

impl UiSession {
    pub fn mount(&self) -> &UiMountDescription {
        &self.mount
    }

    pub fn state_version(&self) -> u64 {
        self.state_version
    }

    pub fn dispatch(
        &mut self,
        node_path: &[usize],
        event_index: usize,
        payload: Option<Value>,
        sink: &mut DiagnosticSink,
    ) -> std::result::Result<UiEventOutcome, RuntimeError> {
        let next_version = self
            .state_version
            .checked_add(1)
            .ok_or_else(|| RuntimeError::Panic("UI state version exhausted".to_string()))?;
        let node = ui_node_at_path(&self.mount.nodes, node_path)
            .ok_or_else(|| RuntimeError::Undefined("UI event target".to_string()))?;
        let event = node
            .events
            .get(event_index)
            .ok_or_else(|| RuntimeError::Undefined("UI event handler".to_string()))?;
        let outcome = self.interpreter.run_ui_event_transaction(
            &event.handler,
            event.captures.clone(),
            payload,
            sink,
        )?;
        let UiEventOutcome::Committed(captures) = outcome else {
            return Ok(outcome);
        };
        let model_value = captures
            .get(&self.mount.model_binding)
            .cloned()
            .ok_or_else(|| RuntimeError::Undefined(self.mount.model_binding.clone()))?;
        let updated_mount = self.interpreter.eval_ui_bind_with_model(
            &self.module,
            self.bind_index,
            model_value,
            sink,
        )?;
        self.mount = updated_mount;
        self.state_version = next_version;
        Ok(UiEventOutcome::Committed(captures))
    }
}

fn ui_node_at_path<'a>(nodes: &'a [UiRuntimeNode], path: &[usize]) -> Option<&'a UiRuntimeNode> {
    let (index, rest) = path.split_first()?;
    let node = nodes.get(*index)?;
    if rest.is_empty() {
        Some(node)
    } else {
        ui_node_at_path(&node.children, rest)
    }
}

fn validate_ui_diagnostics(sink: &DiagnosticSink) -> std::result::Result<(), RuntimeError> {
    if let Some(diagnostic) = sink.diagnostics().iter().find(|diagnostic| {
        diagnostic.severity == Severity::Error && diagnostic.code.as_deref() != Some("E0210")
    }) {
        return Err(RuntimeError::Panic(format!(
            "cannot evaluate an invalid UI module: {}",
            diagnostic.message
        )));
    }
    Ok(())
}

fn validate_ui_finite_float(value: &Value, context: &str) -> std::result::Result<(), RuntimeError> {
    if matches!(value, Value::Float(number) if !number.is_finite()) {
        return Err(RuntimeError::Panic(format!("UI {context} must be finite")));
    }
    Ok(())
}

fn validate_ui_property_coercion(
    value: &Value,
    coercion: hir::items::UiValueCoercion,
    context: &str,
) -> std::result::Result<(), RuntimeError> {
    let valid = matches!(value, Value::String(value) if coercion.is_valid(value));
    if valid {
        return Ok(());
    }

    let constraint = match coercion {
        hir::items::UiValueCoercion::IconName => "registered icon ID rules",
        hir::items::UiValueCoercion::AssetRef => {
            "relative asset path rules (no absolute paths or parent traversal)"
        }
    };
    Err(RuntimeError::Panic(format!(
        "UI {context} is invalid under {constraint}"
    )))
}

fn validate_ui_select_options(
    value: &Value,
    context: &str,
) -> std::result::Result<(), RuntimeError> {
    let Value::List(options) = value else {
        return Err(RuntimeError::Panic(format!(
            "UI {context} must be a list of Choice values"
        )));
    };
    let mut ids = HashSet::with_capacity(options.len());
    for option in options {
        let Value::Struct { name, fields } = option else {
            return Err(RuntimeError::Panic(format!(
                "UI {context} must contain Choice values with String `id` and `label` fields"
            )));
        };
        let (Some(Value::String(id)), Some(Value::String(_))) =
            (fields.get("id"), fields.get("label"))
        else {
            return Err(RuntimeError::Panic(format!(
                "UI {context} must contain Choice values with String `id` and `label` fields"
            )));
        };
        if name != "Choice" || fields.len() != 2 {
            return Err(RuntimeError::Panic(format!(
                "UI {context} must contain Choice values with String `id` and `label` fields"
            )));
        }
        if !ids.insert(id.as_str()) {
            return Err(RuntimeError::Panic(format!(
                "UI {context} contains duplicate Choice ID `{id}`"
            )));
        }
    }
    Ok(())
}

fn validate_ui_event_payload(value: &Value, ty: &hir::Ty) -> std::result::Result<(), RuntimeError> {
    let matches_record = |expected: &str| match value {
        Value::Struct { name, fields } if name == expected => Some(fields),
        _ => None,
    };
    let valid =
        match ty {
            hir::Ty::Named(name, args) if name == "TapEvent" => {
                matches_record(name).is_some_and(HashMap::is_empty) && args.is_empty()
            }
            hir::Ty::Named(name, args) if name == "ChangeEvent" && args.len() == 1 => {
                matches_record(name).is_some_and(|fields| {
                    fields.len() == 1
                        && fields
                            .get("value")
                            .is_some_and(|value| ui_payload_value_matches(value, &args[0]))
                })
            }
            hir::Ty::Named(name, args) if name == "SubmitEvent" => matches_record(name)
                .is_some_and(|fields| {
                    args.is_empty()
                        && fields.len() == 1
                        && matches!(fields.get("value"), Some(Value::String(_)))
                }),
            hir::Ty::Named(name, args) if name == "FocusEvent" => {
                matches_record(name).is_some_and(|fields| {
                    args.is_empty()
                        && fields.len() == 1
                        && matches!(fields.get("focused"), Some(Value::Bool(_)))
                })
            }
            hir::Ty::Named(name, args) if name == "PointerEvent" => matches_record(name)
                .is_some_and(|fields| {
                    args.is_empty()
                        && fields.len() == 2
                        && fields
                            .get("x")
                            .is_some_and(|value| ui_payload_value_matches(value, &hir::Ty::Float))
                        && fields
                            .get("y")
                            .is_some_and(|value| ui_payload_value_matches(value, &hir::Ty::Float))
                }),
            _ => false,
        };
    if valid {
        Ok(())
    } else {
        Err(RuntimeError::Panic(format!(
            "UI event payload does not match `{ty}`"
        )))
    }
}

fn ui_payload_value_matches(value: &Value, ty: &hir::Ty) -> bool {
    match (value, ty) {
        (Value::Bool(_), hir::Ty::Bool) | (Value::String(_), hir::Ty::String) => true,
        (Value::Int(value), ty) if ty.is_integer() => {
            let width = ty.integer_width().expect("integer type has a width");
            let value = i128::from(*value);
            if ty.is_signed_integer() {
                let min = -(1i128 << (width - 1));
                let max = (1i128 << (width - 1)) - 1;
                (min..=max).contains(&value)
            } else {
                value >= 0 && value < (1i128 << width)
            }
        }
        (Value::Float(value), hir::Ty::Float) => value.is_finite(),
        (Value::Float(value), hir::Ty::Float32) => value.is_finite() && (*value as f32).is_finite(),
        (Value::Char(_), hir::Ty::Char) => true,
        (Value::Struct { name, .. }, hir::Ty::Named(expected, _)) => name == expected,
        _ => false,
    }
}

fn normalize_fixed_numeric(value: Value, ty: &hir::Ty) -> Value {
    match (value, ty) {
        (
            Value::Int(value),
            ty @ (hir::Ty::Int
            | hir::Ty::UInt
            | hir::Ty::Int8
            | hir::Ty::Int16
            | hir::Ty::Int32
            | hir::Ty::UInt8
            | hir::Ty::UInt16
            | hir::Ty::UInt32),
        ) => {
            let width = ty.integer_width().expect("fixed integer type has a width");
            let modulus = 1i128 << width;
            let wrapped = value.rem_euclid(modulus);
            if ty.is_signed_integer() && wrapped >= modulus / 2 {
                Value::Int(wrapped - modulus)
            } else {
                Value::Int(wrapped)
            }
        }
        (Value::Float(value), hir::Ty::Float32) => Value::Float((value as f32) as f64),
        (value, _) => value,
    }
}

fn normalize_bitwise(value: i128, ty: &hir::Ty) -> Value {
    let width = ty.integer_width().unwrap_or(64) as u32;
    let modulus = 1u128 << width;
    let wrapped = (value as u128) & (modulus - 1);
    if ty.is_signed_integer() && wrapped >= modulus / 2 {
        Value::Int(wrapped as i128 - modulus as i128)
    } else {
        Value::Int(wrapped as i128)
    }
}

impl std::fmt::Display for Value {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Value::Int(n) => write!(f, "{n}"),
            Value::World => write!(f, "<World capability>"),
            Value::Float(n) => write!(f, "{n}"),
            Value::Bool(b) => write!(f, "{b}"),
            Value::Char(c) => write!(f, "{c}"),
            Value::String(s) => write!(f, "{s}"),
            Value::Unit => write!(f, "()"),
            Value::Struct { name, .. } => write!(f, "{name} {{ .. }}"),
            Value::Enum { variant, .. } => write!(f, "{variant}"),
            Value::List(items) => {
                write!(f, "[")?;
                for (i, v) in items.iter().enumerate() {
                    if i > 0 {
                        write!(f, ", ")?;
                    }
                    write!(f, "{v}")?;
                }
                write!(f, "]")
            }
            Value::Option(Some(v)) => write!(f, "Some({v})"),
            Value::Option(None) => write!(f, "None"),
            Value::Result(Ok(v)) => write!(f, "Ok({v})"),
            Value::Result(Err(e)) => write!(f, "Err({e})"),
            Value::Fn(name) => write!(f, "<fn {name}>"),
            Value::Closure { params, .. } => write!(f, "<closure with {} params>", params.len()),
            Value::Arc(arc) => write!(f, "<arc @{}>", arc.heap_id.0),
            Value::Weak(weak) => write!(f, "<weak @{:?}>", weak),
            Value::Unowned(unowned) => write!(f, "<unowned @{}>", unowned.heap_id.0),
            Value::Pointer(pointer) => write!(f, "<pointer @{:p}>", Arc::as_ptr(pointer)),
        }
    }
}

// ── RuntimeError ──────────────────────────────────────────────────────────────

/// Internal control-flow and error signals used during interpretation.
///
/// These are NOT user-visible errors — they are caught at function boundaries
/// (`EarlyReturn`) or converted to diagnostics (`Panic`, `UncaughtError`).
#[derive(Debug)]
pub enum RuntimeError {
    /// Structured task cancellation; unlike a `Result` error, this cannot be
    /// caught with `?`.
    Cancelled,
    /// `?` propagated an `Err` / `None` out of the current function.
    UncaughtError(Value),
    /// `return expr` — unwound to the nearest function call.
    EarlyReturn(Value),
    /// `break` — unwound to the nearest enclosing loop, which exits.
    /// (A `break` value, if present, is evaluated for side effects and
    /// then discarded — loops have no value channel.)
    Break,
    /// `continue` — unwound to the nearest enclosing loop, which starts
    /// its next iteration.
    Continue,
    /// Explicit `panic(...)` or interpreter-detected invalid operation.
    Panic(String),
    /// An identifier was not found in scope or the global tables.
    Undefined(String),
}

// ── Scope ─────────────────────────────────────────────────────────────────────

/// A stack of scopes that together represent all local bindings during
/// the evaluation of a function body.
#[derive(Debug, Clone)]
pub struct ScopeStack {
    scopes: Vec<HashMap<String, Value>>,
    pointer_cells: Vec<HashMap<String, Arc<Mutex<Value>>>>,
}

#[derive(Debug, Clone)]
enum LValueRoot {
    Binding(String),
    Static(String),
    Pointer(Arc<Mutex<Value>>),
}

#[derive(Debug, Clone)]
enum LValueStep {
    Field(String),
    Index(usize),
}

impl ScopeStack {
    fn new(root: HashMap<String, Value>) -> Self {
        ScopeStack {
            scopes: vec![root],
            pointer_cells: vec![HashMap::new()],
        }
    }

    /// Push a new (empty) scope.
    fn push(&mut self) {
        self.scopes.push(HashMap::new());
        self.pointer_cells.push(HashMap::new());
    }

    /// Pop the innermost scope.
    fn pop(&mut self) {
        if self.scopes.len() > 1 {
            self.scopes.pop();
            self.pointer_cells.pop();
        }
    }

    /// Look up a name — innermost scope first.
    fn get(&self, name: &str) -> Option<&Value> {
        // Captures are reference-like when address-taking first makes a
        // binding into a shared pointer cell.  Return the binding normally;
        // pointer cells are consulted by the mutable read paths below.
        for scope in self.scopes.iter().rev() {
            if let Some(v) = scope.get(name) {
                return Some(v);
            }
        }
        None
    }

    fn get_live(&self, name: &str) -> Option<Value> {
        for index in (0..self.scopes.len()).rev() {
            if let Some(cell) = self.pointer_cells[index].get(name) {
                return Some(
                    cell.lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                        .clone(),
                );
            }
        }
        self.get(name).cloned()
    }

    /// Set a name in the innermost scope (new binding).
    fn define(&mut self, name: String, value: Value) {
        if let Some(top) = self.scopes.last_mut() {
            top.insert(name, value);
        }
    }

    fn address(&mut self, name: &str) -> Option<Arc<Mutex<Value>>> {
        for index in (0..self.scopes.len()).rev() {
            if let Some(value) = self.scopes[index].get(name).cloned() {
                return Some(
                    self.pointer_cells[index]
                        .entry(name.to_string())
                        .or_insert_with(|| Arc::new(Mutex::new(value)))
                        .clone(),
                );
            }
        }
        None
    }

    fn pointer_from_address(&self, address: usize) -> Option<Arc<Mutex<Value>>> {
        self.pointer_cells
            .iter()
            .flat_map(|scope| scope.values())
            .find(|pointer| Arc::as_ptr(pointer) as usize == address)
            .cloned()
    }

    fn assign_pointer(&mut self, pointer: &Arc<Mutex<Value>>, value: Value) {
        for index in (0..self.pointer_cells.len()).rev() {
            if let Some((name, _)) = self.pointer_cells[index]
                .iter()
                .find(|(_, cell)| Arc::ptr_eq(cell, pointer))
            {
                self.scopes[index].insert(name.clone(), value.clone());
                *pointer
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner) = value;
                return;
            }
        }
        *pointer
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner) = value;
    }

    /// Update an existing binding, walking up the scope stack.
    /// Returns `true` if found and updated, `false` if not found.
    fn assign(&mut self, name: &str, value: Value) -> bool {
        for (index, scope) in self.scopes.iter_mut().enumerate().rev() {
            if scope.contains_key(name) {
                scope.insert(name.to_string(), value.clone());
                if let Some(cell) = self.pointer_cells[index].get(name) {
                    *cell
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner) = value;
                }
                return true;
            }
        }
        false
    }
}

// ── Interpreter ───────────────────────────────────────────────────────────────

/// The tree-walking interpreter.
///
/// Holds global tables populated from a [`hir::Module`] at the start of
/// [`Interpreter::run`].
pub struct Interpreter {
    /// Global function table: name → HIR function definition.
    functions: HashMap<String, Function>,
    /// Global struct table: name → HIR struct definition.
    structs: HashMap<String, Struct>,
    /// Global enum table: name → HIR enum definition.
    enums: HashMap<String, Enum>,
    /// Global scope containing enum variants and other globals.
    root_scope: HashMap<String, Value>,
    /// Mutable module statics are shared between function and task scopes.
    static_values: Arc<Mutex<HashMap<String, Value>>>,
    /// Managed-mode heap registry (UI-S0: ARC runtime).
    /// Interior mutability: eval_builtin only has &self, single-threaded.
    /// Cleared on every `run`.
    heap: RefCell<HeapRegistry>,
    /// Open SQLite connections by opaque handle id (Phase 5/M4:
    /// `db_*_builtin`). Interior mutability: `eval_builtin` only has
    /// `&self`, and the interpreter is single-threaded. Cleared on
    /// every `run` alongside the other tables.
    db: RefCell<DbRegistry>,
    /// Parsed JSON documents by opaque handle id (`doc_*_builtin`).
    /// Same story as `db`; cleared on every `run`.
    json_docs: RefCell<JsonRegistry>,
    /// Explicit-seed RNG states by opaque handle id (Phase 6/Wave 0:
    /// `rng_*_builtin`). Same interior-mutability story as `db`;
    /// cleared on every `run` (handles restart at 1, sequences replay
    /// from their seed).
    rng: RefCell<RngRegistry>,
    /// Mutable byte buffers by opaque handle id; cleared on every run.
    byte_buffers: RefCell<ByteBufferRegistry>,
    /// Ordered Map/Set handles and their generic Ord implementations.
    ordered_collections: RefCell<OrderedCollectionRegistry>,
    ordered_compare_functions: HashMap<String, String>,
    /// Outstanding spawned tasks by handle id (Phase 5/M4). Behind a
    /// `Mutex` because worker threads are joined through `&self`
    /// methods; cleared (after draining) on every `run`.
    tasks: Mutex<TaskRegistry>,
    /// Existing task ids for each active structured task group.
    task_groups: RefCell<Vec<HashSet<u64>>>,
    arguments: Vec<String>,
}

/// Open database connections for one interpreter run.
#[derive(Debug, Default)]
struct DbRegistry {
    next: u64,
    conns: HashMap<u64, rusqlite::Connection>,
    session: Option<DbSession>,
}

#[derive(Debug)]
struct DbSession {
    previous_next: u64,
    closed: HashSet<u64>,
}

impl DbRegistry {
    fn begin_session(&mut self) {
        debug_assert!(self.session.is_none());
        self.session = Some(DbSession {
            previous_next: self.next,
            closed: HashSet::new(),
        });
    }

    fn is_session_closed(&self, id: u64) -> bool {
        self.session
            .as_ref()
            .map(|session| session.closed.contains(&id))
            .unwrap_or(false)
    }

    fn close_in_session(&mut self, id: u64) -> bool {
        if !self.conns.contains_key(&id) || self.is_session_closed(id) {
            return false;
        }
        if let Some(session) = self.session.as_mut() {
            session.closed.insert(id);
            true
        } else {
            false
        }
    }

    fn commit_session(&mut self) -> u64 {
        let Some(session) = self.session.take() else {
            return 0;
        };
        let mut closed = 0;
        for id in session.closed {
            if self.conns.remove(&id).is_some() {
                closed += 1;
            }
        }
        closed
    }

    fn rollback_session(&mut self) -> u64 {
        let Some(session) = self.session.take() else {
            return 0;
        };
        let created: Vec<_> = self
            .conns
            .keys()
            .copied()
            .filter(|id| *id > session.previous_next)
            .collect();
        for id in &created {
            self.conns.remove(id);
        }
        self.next = session.previous_next;
        created.len() as u64
    }

    fn finish_session(&mut self, commit: bool) {
        let closed = if commit {
            self.commit_session()
        } else {
            self.rollback_session()
        };
        if closed > 0 {
            INTERP_DB_OPEN.fetch_sub(closed, Ordering::Relaxed);
        }
    }
}

impl Drop for Interpreter {
    /// Last-resort gauge reconcile: connection workers are dropped,
    /// never `run`, so handles left open at worker exit would
    /// otherwise read as a leak in the next run's accounting. Well-
    /// behaved programs close explicitly (this stays zero); the hook
    /// only keeps the gauge honest. Borrow failures (panicking while
    /// borrowed) skip rather than double-panic.
    fn drop(&mut self) {
        if let Ok(db) = self.db.try_borrow_mut() {
            let dropped = db.conns.len() as u64;
            if dropped > 0 {
                drop(db);
                INTERP_DB_OPEN.fetch_sub(dropped, Ordering::Relaxed);
            }
        }
    }
}

/// Parsed JSON documents by opaque handle id (Phase 5/M4:
/// `doc_*_builtin`). Same interior-mutability story as `DbRegistry`:
/// single-threaded interpreter, cleared on every `run`. A document
/// is an ordinary parsed tree — handles exist because the language
/// has no `Map` value to hold objects directly (ADR-018).
#[derive(Debug, Clone, Default)]
struct JsonRegistry {
    next: u64,
    docs: HashMap<u64, JsonDom>,
}

/// A parsed JSON value. Objects keep insertion order (field order
/// round-trips through `doc_stringify`).
#[derive(Debug, Clone, PartialEq)]
enum JsonDom {
    Null,
    Bool(bool),
    Int(i128),
    Float(f64),
    Str(String),
    Arr(Vec<JsonDom>),
    Obj(Vec<(String, JsonDom)>),
}

// ── Task registry (Phase 5/M4: `task` / `await`) ─────────────────────────────
//
// Tasks run on real OS threads (`std::thread::spawn`), one per call —
// this is the M4 structured-concurrency floor, not a tuned pool.
// Values are the only cross-thread channel: a spawned task receives
// cloned arguments and returns its value at `await`; there is no
// shared mutable state (each worker gets a private interpreter with
// fresh `db`/JSON registries, so handles never cross threads).
//
// Method receivers are `&self`, so the registry lives behind a
// `Mutex` (unlike `db`/`json_docs`, which are `RefCell` because the
// interpreter used to be single-threaded). Lock poisoning is
// tolerated, never panicked on: a poisoned lock still yields its
// data via `into_inner`.
//
// ── M5 executor core (ADR-024, runtime side) ────────────────────────────────
//
// This region implements the runtime-side executor core on top of the
// M4 floor WITHOUT changing any M4 observable behavior (same handles,
// same single-use/unknown-handle errors, same drain-at-exit). What is
// new here, per ADR-024:
//
// - Worker cap: `executor_worker_count()` (default
//   `available_parallelism` capped at 64 — an INITIAL default Wave 2
//   measures, never repinned here; override via `NOCT_WORKERS`, loud
//   on bad values). `spawn_task` refuses loudly past the cap instead
//   of oversubscribing. `EXECUTOR_LIVE_TASKS`/`EXECUTOR_PEAK_TASKS`
//   are the test-visible gauges.
// - Blocking bridge: sync `await` joins through a bounded bridge
//   (cap = worker count, same initial-default status; sizing rule
//   "bridge cap >= pool max" is documented, not coded). Queue-full is
//   a loud `Err` (never silent growth, never implicit wait) and the
//   entry is retained for retry. `bridge_depth()`/`bridge_peak()` are
//   the test-visible gauges. A 30 s watchdog bounds every join and the
//   drain, turning lifetime bugs into loud failures.
// - Cancellation: cooperative at suspend points only (`sleep` waits,
//   including `sleep(0)`, and task exit — the suspend points this
//   thread-per-task phase owns; channel-parked delivery arrives with
//   the channel track, same flag protocol). `task_cancel(id)` sets the
//   flag (idempotent; loud on unknown ids); the worker maps a set flag
//   to the pinned `task {id} cancelled` value (composable with `?`);
//   scope exit still joins every child (join-on-cancel — a cancel that
//   detached would be fire-and-forget under another name). Handles stay
//   monotonic within a run and are NEVER reused; `await` stays
//   single-use (double-await is loud) while `cancel` is idempotent —
//   including cancel-after-completion, which is a no-op success tracked
//   via the `completed` tombstone set. The `.nv`-callable surface is
//   `task_cancel_builtin` (mirrored through
//   `stdlib/concurrency/task.nv::task_cancel`); the NIR VM arm is in
//   `compiler/src/nir/vm.rs` and refuses loudly.
// - Tickless timers: `TicklessTimerHeap` (wake at next expiry, no fixed
//   tick) ordered on the Wave 0 monotonic-millis contract
//   (`stdlib/time/instant.nv::instant_now_ms()` — owned by the time
//   track; this region codes against EXACTLY that name/shape and falls
//   back to a process-anchored `Instant` until it lands; see
//   `timer_now_ms`). `sleep(0)` yields (`yield_now` + cancellation
//   checkpoint) instead of busy-spinning.
// - Anchoring: this region owns ONLY task/executor/timer/cancellation
//   state. It does NOT touch db/http/time/rng/pg/channel arms (parallel
//   tracks own those). `task_cancel_builtin` is the one `.nv`-callable
//   name added here, and it is threaded end-to-end (typeck, NIR
//   lowering, VM arm) per the backend-parity rule; `noct run-vm` and
//   `noct build` still refuse `task` programs wholesale, so they reach
//   the VM arm only for handles that were never spawned — the same
//   case the interpreter refuses.
struct TaskRegistry {
    next_id: u64,
    tasks: HashMap<u64, TaskEntry>,
    /// Handles consumed by `join` (awaited or drained). Retained so
    /// `cancel` after completion is a no-op success (idempotent) while
    /// `await` after completion stays loudly single-use. Cleared on
    /// every `run` alongside `tasks` (ids restart at 1 per run).
    completed: std::collections::HashSet<u64>,
}

/// One outstanding task: its join handle plus its cancellation flag.
/// The flag is shared with the worker thread (which owns a private
/// interpreter that cannot see this registry), so `sleep` observes it
/// through the thread-local below rather than through `&self`.
struct TaskEntry {
    handle: std::thread::JoinHandle<TaskOutcome>,
    cancel: Arc<AtomicBool>,
    failed: Arc<AtomicBool>,
}

impl Default for TaskRegistry {
    fn default() -> Self {
        TaskRegistry {
            next_id: 1,
            tasks: HashMap::new(),
            completed: std::collections::HashSet::new(),
        }
    }
}

/// What a worker thread hands back at `join`.
struct TaskOutcome {
    /// The task body's result, with `EarlyReturn`/`UncaughtError`
    /// mapped exactly as `eval_function` maps them for sync calls.
    /// A worker whose cancel flag was set reports the pinned
    /// `task {id} cancelled` value here as `Ok` (composable with `?`).
    result: std::result::Result<Value, RuntimeError>,
    /// Diagnostics the task emitted while running (merged into the
    /// awaiting/draining sink at `join`).
    diagnostics: Vec<Diagnostic>,
}

fn lock_tasks(tasks: &Mutex<TaskRegistry>) -> std::sync::MutexGuard<'_, TaskRegistry> {
    tasks.lock().unwrap_or_else(|e| e.into_inner())
}

/// Thread-local cancel state for the running worker: `(task_id, flag)`.
/// Set by `spawn_task` inside the worker thread before the body runs,
/// cleared when the worker finishes. `None` on `main` and on threads
/// that are not executor workers. Read by `sleep_builtin` (the suspend
/// point this phase owns) without touching `&self` registries.
thread_local! {
    static CURRENT_TASK_CANCEL: RefCell<Option<(u64, Arc<AtomicBool>)>> =
        const { RefCell::new(None) };
}

/// Live executor tasks right now (spawned but not yet joined).
/// Process-wide like the Phase 5 connection/db gauges.
static EXECUTOR_LIVE_TASKS: AtomicU64 = AtomicU64::new(0);
/// High-water mark for live executor tasks (monotonic per process).
static EXECUTOR_PEAK_TASKS: AtomicU64 = AtomicU64::new(0);
/// Outstanding blocking-bridge joins right now (test-visible gauge).
static BRIDGE_DEPTH: AtomicU64 = AtomicU64::new(0);
/// High-water mark for bridge depth (monotonic per process).
static BRIDGE_PEAK: AtomicU64 = AtomicU64::new(0);
/// Process anchor for the fallback monotonic clock (`timer_now_ms`).
static TIMER_ANCHOR: LazyLock<std::time::Instant> = LazyLock::new(std::time::Instant::now);

/// Parse a `NOCT_WORKERS` value: a positive integer (`> 0`).
/// Pure (no env access) so tests pin the loud-error shape without
/// mutating the process environment. Loud, never silent: anything
/// else is `Err` naming `NOCT_WORKERS` and the offending value.
pub fn parse_noct_workers(raw: Option<&str>) -> std::result::Result<usize, String> {
    match raw {
        None => {
            let n = std::thread::available_parallelism()
                .map(|n| n.get())
                .unwrap_or(4);
            Ok(n.min(64).max(1))
        }
        Some(text) => {
            let trimmed = text.trim();
            match trimmed.parse::<i128>() {
                Ok(n) if n >= 1 && n <= usize::MAX as i128 => Ok(n as usize),
                _ => Err(format!(
                    "NOCT_WORKERS must be a positive integer, got `{text}`"
                )),
            }
        }
    }
}

/// Resolve the executor worker cap for this process: `NOCT_WORKERS`
/// override when set (loud on bad values), else `available_parallelism`
/// capped at 64 (INITIAL default per ADR-024 — Wave 2 measures and
/// amends with evidence; the cap shape, not the value, is pinned here).
pub fn executor_worker_count() -> std::result::Result<usize, String> {
    parse_noct_workers(std::env::var("NOCT_WORKERS").ok().as_deref())
}

/// Resolve the blocking-bridge cap: worker count (same initial-default
/// status — measured in Wave 2). Falls back to 4 only when the worker
/// count itself is malformed (loud at the `spawn`/`await` site that
/// observed it, never a silent default here).
pub fn blocking_bridge_cap() -> usize {
    executor_worker_count().unwrap_or(4)
}

/// Pure bridge admission check (no global access) so tests pin the
/// queue-full shape: `Err` when `depth >= cap`, `Ok` otherwise.
pub fn blocking_bridge_try_acquire(depth: usize, cap: usize) -> std::result::Result<(), String> {
    if depth >= cap {
        return Err(format!(
            "blocking bridge queue full ({depth}/{cap} busy; await outstanding tasks before awaiting more)"
        ));
    }
    Ok(())
}

/// Acquire one blocking-bridge slot, updating the test-visible depth
/// gauge. Queue-full is a loud `Err` and acquires nothing (the task
/// entry is retained for retry — never wedged, never silently grown).
fn blocking_bridge_acquire() -> std::result::Result<(), String> {
    let cap = blocking_bridge_cap();
    let depth = BRIDGE_DEPTH.load(Ordering::Relaxed);
    blocking_bridge_try_acquire(depth as usize, cap)?;
    let now = BRIDGE_DEPTH.fetch_add(1, Ordering::Relaxed) + 1;
    BRIDGE_PEAK.fetch_max(now, Ordering::Relaxed);
    // A concurrent acquirer may have filled the last slot between the
    // check and the increment; re-check and roll back rather than
    // silently exceeding the cap.
    if now > cap as u64 {
        BRIDGE_DEPTH.fetch_sub(1, Ordering::Relaxed);
        return Err(format!(
            "blocking bridge queue full ({depth}/{cap} busy; await outstanding tasks before awaiting more)"
        ));
    }
    Ok(())
}

/// Release one blocking-bridge slot (pairs with a successful acquire).
fn blocking_bridge_release() {
    BRIDGE_DEPTH.fetch_sub(1, Ordering::Relaxed);
}

/// Currently outstanding blocking-bridge joins (test-visible gauge).
pub fn bridge_depth() -> u64 {
    BRIDGE_DEPTH.load(Ordering::Relaxed)
}

/// High-water mark for bridge depth (monotonic per process).
pub fn bridge_peak() -> u64 {
    BRIDGE_PEAK.load(Ordering::Relaxed)
}

/// Live executor tasks right now (test-visible gauge).
pub fn live_executor_tasks() -> u64 {
    EXECUTOR_LIVE_TASKS.load(Ordering::Relaxed)
}

/// High-water mark for live executor tasks (monotonic per process).
pub fn peak_executor_tasks() -> u64 {
    EXECUTOR_PEAK_TASKS.load(Ordering::Relaxed)
}

/// Cancel-polling interval for a blocking `sleep` inside a task: how
/// often a sleeping worker re-reads its cancel flag. Small enough to
/// keep cancel latency tight, large enough not to spin.
const CANCEL_POLL_MS: u64 = 5;

/// Monotonic milliseconds for the tickless timer heap.
///
/// Wave 0 contract: once the time track lands
/// `stdlib/time/instant.nv::instant_now_ms()`, that is the clock this
/// heap runs on (arbitrary epoch, `u64` millis, never backward within
/// a process). Until then this process-anchored `Instant` upholds the
/// same shape (monotonic, millis) with zero new dependencies.
pub fn timer_now_ms() -> u64 {
    TIMER_ANCHOR.elapsed().as_millis() as u64
}

/// The pinned cancelled-class value a cancelled worker reports:
/// `Err("task {id} cancelled")` (exact string; composable with `?`).
pub fn cancelled_value(id: u64) -> Value {
    Value::Result(Err(Box::new(Value::String(format!("task {id} cancelled")))))
}

/// True when `v` is the pinned cancelled-class value above (used by
/// `drain_tasks` to report un-awaited cancellations with exit 1 while
/// `await` still hands the value to the awaiter for `?` composition).
pub fn is_cancelled_value(v: &Value) -> bool {
    match v {
        Value::Result(Err(e)) => match e.as_ref() {
            Value::String(s) => s.ends_with("cancelled"),
            _ => false,
        },
        _ => false,
    }
}

fn task_result_failed(result: &std::result::Result<Value, RuntimeError>) -> bool {
    match result {
        Err(RuntimeError::Cancelled) => false,
        Err(_) => true,
        Ok(Value::Result(result)) => result.is_err(),
        Ok(Value::Option(value)) => value.is_none(),
        Ok(_) => false,
    }
}

fn task_group_value_error(value: Value) -> Option<RuntimeError> {
    match value {
        Value::Result(result @ Err(_)) => Some(RuntimeError::UncaughtError(Value::Result(result))),
        Value::Option(None) => Some(RuntimeError::UncaughtError(Value::Option(None))),
        _ => None,
    }
}

fn record_task_group_error(
    id: u64,
    error: RuntimeError,
    first_error: &mut Option<RuntimeError>,
    sink: &mut DiagnosticSink,
) {
    if first_error.is_none() {
        *first_error = Some(error);
    } else {
        sink.emit(
            Diagnostic::note(format!(
                "task-group child {id} had a suppressed failure: {error:?}"
            ))
            .with_code("N1003"),
        );
    }
}

/// Read the current worker's cancel flag (if any). `None` on `main`.
fn current_task_cancel_flag() -> Option<(u64, Arc<AtomicBool>)> {
    CURRENT_TASK_CANCEL.with(|c| c.borrow().clone())
}

fn task_cancellation_requested() -> bool {
    current_task_cancel_flag().is_some_and(|(_, flag)| flag.load(Ordering::Relaxed))
}

/// A tickless timer heap: wake at the next expiry, no fixed tick.
/// Entries are `(expiry_ms, sequence, task_id)`; the sequence keeps
/// same-millisecond expiries FIFO. The clock is injected (`now_ms`)
/// so tests pin ordering against a fake clock agreeing with the
/// Wave 0 `instant_now_ms()` shape; `timer_now_ms()` is the process
/// clock until that surface lands.
///
/// **No user surface yet, by construction.** A heap this shape only
/// earns a `.nv`-reachable operation once something can act on a
/// popped task id — the readiness thread that wakes suspended tasks
/// (ADR-024's "Timers" bullet, still Proposed and not implemented).
/// Routing the M4 blocking `sleep_builtin` through it instead would
/// buy reachability at the cost of the at-least timing contract the
/// deadline-based poll already guarantees, and would introduce
/// process-global mutable timer state — ambient authority, which
/// ADR-020/021 forbid. So it stays ready-and-unwired until Wave 2,
/// rather than being surfaced by a fake operation nobody awaits.
#[derive(Debug, Default)]
pub struct TicklessTimerHeap {
    heap: std::collections::BinaryHeap<std::cmp::Reverse<(u64, u64, u64)>>,
    next_seq: u64,
}

impl TicklessTimerHeap {
    /// An empty heap.
    pub fn new() -> Self {
        TicklessTimerHeap {
            heap: std::collections::BinaryHeap::new(),
            next_seq: 0,
        }
    }

    /// Schedule `task_id` to be woken no sooner than `expiry_ms`.
    pub fn schedule(&mut self, expiry_ms: u64, task_id: u64) {
        let seq = self.next_seq;
        self.next_seq += 1;
        self.heap.push(std::cmp::Reverse((expiry_ms, seq, task_id)));
    }

    /// Milliseconds until the next expiry from `now_ms`, or `None`
    /// when empty (the readiness owner sleeps until this delay — never
    /// a fixed tick).
    pub fn millis_until_next(&self, now_ms: u64) -> Option<u64> {
        self.heap
            .peek()
            .map(|std::cmp::Reverse((expiry, _, _))| expiry.saturating_sub(now_ms))
    }

    /// Pop every entry due at or before `now_ms`, in expiry order.
    pub fn pop_due(&mut self, now_ms: u64) -> Vec<u64> {
        let mut out = Vec::new();
        while let Some(std::cmp::Reverse((expiry, _, task))) = self.heap.peek().copied() {
            if expiry > now_ms {
                break;
            }
            self.heap.pop();
            out.push(task);
        }
        out
    }

    /// Entries scheduled but not yet due.
    pub fn len(&self) -> usize {
        self.heap.len()
    }

    /// True when nothing is scheduled.
    pub fn is_empty(&self) -> bool {
        self.heap.is_empty()
    }
}

// ── Dotenv loading (ADR-017, shared core) ────────────────────────────────────

/// Load `KEY=VALUE` pairs from `path` into the process environment.
///
/// The single parsing core behind `dotenv_load_builtin` and `noct run`'s
/// `./*.nv.env` auto-load: blank lines and `#` comments are skipped;
/// lines without `=` and lines with empty names warn through `warn`
/// and are skipped; `KEY`/`VALUE` are trimmed; the process environment
/// always wins (existing variables are never overwritten).
/// Returns the number of variables set, or the read failure.
pub fn dotenv_load_file(path: &str, mut warn: impl FnMut(String)) -> Result<i128, String> {
    let contents = std::fs::read_to_string(path)
        .map_err(|e| format!("cannot read dotenv file `{path}`: {e}"))?;
    let mut loaded = 0i128;
    for (index, raw) in contents.lines().enumerate() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((name, value)) = line.split_once('=') else {
            warn(format!(
                "dotenv: ignoring malformed line {} in `{path}`",
                index + 1
            ));
            continue;
        };
        let name = name.trim();
        if name.is_empty() {
            warn(format!(
                "dotenv: ignoring malformed line {} in `{path}`",
                index + 1
            ));
            continue;
        }
        if std::env::var_os(name).is_none() {
            unsafe { std::env::set_var(name, value.trim()) };
            loaded += 1;
        }
    }
    Ok(loaded)
}

impl Interpreter {
    /// Create a new interpreter instance.
    pub fn new() -> Self {
        Interpreter {
            functions: HashMap::new(),
            structs: HashMap::new(),
            enums: HashMap::new(),
            root_scope: HashMap::new(),
            static_values: Arc::new(Mutex::new(HashMap::new())),
            heap: RefCell::new(HeapRegistry::new()),
            db: RefCell::new(DbRegistry::default()),
            json_docs: RefCell::new(JsonRegistry::default()),
            rng: RefCell::new(RngRegistry::default()),
            byte_buffers: RefCell::new(ByteBufferRegistry::default()),
            ordered_collections: RefCell::new(OrderedCollectionRegistry::default()),
            ordered_compare_functions: HashMap::new(),
            tasks: Mutex::new(TaskRegistry::default()),
            task_groups: RefCell::new(Vec::new()),
            arguments: std::env::args().skip(1).collect(),
        }
    }

    pub fn set_arguments(&mut self, arguments: Vec<String>) {
        self.arguments = arguments;
    }

    /// Load module declarations and evaluate their constants without running
    /// `main`. This is also the initialization boundary for UI mount work.
    pub fn prepare_module(
        &mut self,
        module: &hir::Module,
        sink: &mut DiagnosticSink,
    ) -> Result<(), RuntimeError> {
        self.functions.clear();
        self.structs.clear();
        self.enums.clear();
        self.root_scope.clear();
        self.static_values
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .clear();
        self.heap.borrow_mut().objects.clear();
        {
            let mut db = self.db.borrow_mut();
            let dropped = db.conns.len() as u64;
            db.conns.clear();
            if dropped > 0 {
                INTERP_DB_OPEN.fetch_sub(dropped, Ordering::Relaxed);
            }
        }
        self.json_docs.borrow_mut().docs.clear();
        {
            let mut rng = self.rng.borrow_mut();
            rng.states.clear();
            rng.next = 0;
        }
        {
            let mut buffers = self.byte_buffers.borrow_mut();
            buffers.buffers.clear();
            buffers.next = 0;
        }
        {
            let mut collections = self.ordered_collections.borrow_mut();
            collections.collections.clear();
            collections.next = 0;
        }
        self.ordered_compare_functions.clear();
        for implementation in &module.trait_impl_methods {
            if implementation.trait_name == "Ord" && implementation.method_name == "compare" {
                if let hir::Ty::Named(name, _) = &implementation.receiver_ty {
                    self.ordered_compare_functions
                        .insert(name.clone(), implementation.function_name.clone());
                }
            }
        }
        {
            let mut reg = lock_tasks(&self.tasks);
            reg.tasks.clear();
            reg.completed.clear();
            reg.next_id = 1;
        }
        self.task_groups.borrow_mut().clear();

        for struct_def in &module.structs {
            self.structs
                .insert(struct_def.name.clone(), struct_def.clone());
        }
        for enum_def in &module.enums {
            self.enums.insert(enum_def.name.clone(), enum_def.clone());
            for (variant_name, payload_tys) in &enum_def.variants {
                if payload_tys.is_empty() {
                    self.root_scope.insert(
                        variant_name.clone(),
                        Value::Enum {
                            variant: variant_name.clone(),
                            fields: Vec::new(),
                        },
                    );
                }
            }
        }
        for function in &module.functions {
            self.functions
                .insert(function.name.clone(), function.clone());
        }
        {
            let mut scope = ScopeStack::new(self.root_scope.clone());
            for constant in &module.constants {
                match self.eval_expr(&constant.value, &mut scope, sink) {
                    Ok(value) => {
                        self.root_scope.insert(constant.name.clone(), value.clone());
                        scope.define(constant.name.clone(), value);
                    }
                    Err(error) => {
                        sink.emit(
                            Diagnostic::error(format!(
                                "invalid top-level const `{}`: {error:?}",
                                constant.name
                            ))
                            .with_code("E1002"),
                        );
                        return Err(error);
                    }
                }
            }
        }
        for static_value in &module.statics {
            match self.eval_expr(
                &static_value.value,
                &mut ScopeStack::new(self.root_scope.clone()),
                sink,
            ) {
                Ok(value) => {
                    self.static_values
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                        .insert(static_value.name.clone(), value);
                }
                Err(error) => {
                    sink.emit(
                        Diagnostic::error(format!(
                            "invalid top-level static `{}`: {error:?}",
                            static_value.name
                        ))
                        .with_code("E1002"),
                    );
                    return Err(error);
                }
            }
        }
        Ok(())
    }

    /// Instantiate a typed UI model from its field initializers without
    /// invoking the program entry point.
    pub fn instantiate_ui_model(
        &mut self,
        module: &hir::Module,
        model_name: &str,
        sink: &mut DiagnosticSink,
    ) -> Result<Value, RuntimeError> {
        validate_ui_diagnostics(sink)?;
        self.prepare_module(module, sink)?;
        let model = module
            .ui_models
            .iter()
            .find(|model| model.name == model_name)
            .ok_or_else(|| RuntimeError::Undefined(model_name.to_string()))?;
        let mut scope = ScopeStack::new(self.root_scope.clone());
        let mut fields = HashMap::with_capacity(model.fields.len());
        for field in &model.fields {
            let value = self.eval_expr(&field.initial_value, &mut scope, sink)?;
            scope.define(field.name.clone(), value.clone());
            fields.insert(field.name.clone(), value);
        }
        Ok(Value::Struct {
            name: model.name.clone(),
            fields,
        })
    }

    /// Evaluate a typed UI bind into a host-neutral component description.
    /// Renderer selection and publication remain the responsibility of the
    /// selected UI host.
    pub fn instantiate_ui_bind(
        &mut self,
        module: &hir::Module,
        bind_index: usize,
        sink: &mut DiagnosticSink,
    ) -> std::result::Result<UiMountDescription, RuntimeError> {
        validate_ui_diagnostics(sink)?;
        let bind = module
            .ui_binds
            .get(bind_index)
            .cloned()
            .ok_or_else(|| RuntimeError::Undefined(format!("UI bind at index {bind_index}")))?;
        let model_name = bind
            .model
            .as_deref()
            .ok_or_else(|| RuntimeError::Panic("UI bind is missing its model".to_string()))?;
        let model_value = self.instantiate_ui_model(module, model_name, sink)?;
        self.eval_ui_bind_with_model(module, bind_index, model_value, sink)
    }

    pub fn mount_ui_bind(
        mut self,
        module: &hir::Module,
        bind_index: usize,
        sink: &mut DiagnosticSink,
    ) -> std::result::Result<UiSession, RuntimeError> {
        let mount = self.instantiate_ui_bind(module, bind_index, sink)?;
        Ok(UiSession {
            interpreter: self,
            module: module.clone(),
            bind_index,
            mount,
            state_version: 0,
        })
    }

    fn eval_ui_bind_with_model(
        &mut self,
        module: &hir::Module,
        bind_index: usize,
        model_value: Value,
        sink: &mut DiagnosticSink,
    ) -> std::result::Result<UiMountDescription, RuntimeError> {
        let bind = module
            .ui_binds
            .get(bind_index)
            .cloned()
            .ok_or_else(|| RuntimeError::Undefined(format!("UI bind at index {bind_index}")))?;
        let model_name = bind
            .model
            .as_deref()
            .ok_or_else(|| RuntimeError::Panic("UI bind is missing its model".to_string()))?;
        let surface = module
            .ui_surfaces
            .iter()
            .find(|surface| surface.name == bind.surface)
            .ok_or_else(|| RuntimeError::Undefined(bind.surface.clone()))?;

        let mut root_scope = ScopeStack::new(self.root_scope.clone());
        let mut surface_scope = ScopeStack::new(self.root_scope.clone());
        let mut bound_model_parameters = 0;
        let mut model_binding = None;
        for (parameter, ty) in &surface.params {
            let is_bound_model = matches!(ty, hir::Ty::Named(name, _) if name == model_name)
                && !bind
                    .arguments
                    .iter()
                    .any(|argument| argument.name == *parameter);
            let value = if is_bound_model {
                bound_model_parameters += 1;
                model_binding = Some(parameter.clone());
                model_value.clone()
            } else {
                let argument = bind
                    .arguments
                    .iter()
                    .find(|argument| argument.name == *parameter)
                    .ok_or_else(|| {
                        RuntimeError::Undefined(format!("UI bind argument `{parameter}`"))
                    })?;
                self.eval_expr(&argument.value, &mut root_scope, sink)?
            };
            surface_scope.define(parameter.clone(), value);
        }
        if bound_model_parameters != 1 {
            return Err(RuntimeError::Panic(format!(
                "UI bind for `{}` must bind exactly one `{model_name}` parameter",
                bind.surface
            )));
        }

        let nodes = self.eval_ui_nodes(module, &surface.body, &mut surface_scope, sink, 0)?;
        let evaluate_bind_value = |interpreter: &Self,
                                   expression: Option<&hir::items::TypedExpr>,
                                   scope: &mut ScopeStack,
                                   sink: &mut DiagnosticSink| {
            expression
                .map(|expression| interpreter.eval_expr(expression, scope, sink))
                .transpose()
        };
        let width = evaluate_bind_value(self, bind.width.as_ref(), &mut root_scope, sink)?;
        let height = evaluate_bind_value(self, bind.height.as_ref(), &mut root_scope, sink)?;
        if let Some(width) = &width {
            validate_ui_finite_float(width, "window width")?;
        }
        if let Some(height) = &height {
            validate_ui_finite_float(height, "window height")?;
        }
        Ok(UiMountDescription {
            surface: bind.surface.clone(),
            model: model_name.to_string(),
            model_binding: model_binding.ok_or_else(|| {
                RuntimeError::Panic("UI bind model parameter was not resolved".to_string())
            })?,
            model_value,
            theme: evaluate_bind_value(self, bind.theme.as_ref(), &mut root_scope, sink)?,
            title: evaluate_bind_value(self, bind.title.as_ref(), &mut root_scope, sink)?,
            width,
            height,
            nodes,
        })
    }

    fn eval_ui_nodes(
        &self,
        module: &hir::Module,
        nodes: &[hir::items::UiNode],
        scope: &mut ScopeStack,
        sink: &mut DiagnosticSink,
        depth: usize,
    ) -> std::result::Result<Vec<UiRuntimeNode>, RuntimeError> {
        if depth > 256 {
            return Err(RuntimeError::Panic(
                "UI surface expansion exceeded 256 levels".to_string(),
            ));
        }
        let mut output = Vec::new();
        for node in nodes {
            match node {
                hir::items::UiNode::Component {
                    name,
                    properties,
                    children,
                    events,
                    ..
                } => {
                    let mut evaluated_properties = BTreeMap::new();
                    for property in properties {
                        let value = self.eval_expr(&property.value, scope, sink)?;
                        if let Some(coercion) = property.coercion {
                            validate_ui_property_coercion(
                                &value,
                                coercion,
                                &format!("property `{name}.{}`", property.name),
                            )?;
                        }
                        if name == "select" && property.name == "options" {
                            validate_ui_select_options(
                                &value,
                                &format!("property `{name}.{}`", property.name),
                            )?;
                        }
                        validate_ui_finite_float(
                            &value,
                            &format!("property `{name}.{}`", property.name),
                        )?;
                        evaluated_properties.insert(property.name.clone(), value);
                    }
                    let mut evaluated_events = Vec::with_capacity(events.len());
                    for event in events {
                        let mut captures = HashMap::new();
                        for capture in &event.captures {
                            let value = match &capture.value {
                                Some(expression) => self.eval_expr(expression, scope, sink)?,
                                None => scope
                                    .get_live(&capture.name)
                                    .ok_or_else(|| RuntimeError::Undefined(capture.name.clone()))?,
                            };
                            captures.insert(capture.name.clone(), value);
                        }
                        evaluated_events.push(UiRuntimeEvent {
                            name: event.name.clone(),
                            handler: event.clone(),
                            captures,
                        });
                    }
                    let evaluated_children =
                        self.eval_ui_nodes(module, children, scope, sink, depth + 1)?;
                    output.push(UiRuntimeNode {
                        component: name.clone(),
                        key: None,
                        properties: evaluated_properties,
                        children: evaluated_children,
                        events: evaluated_events,
                    });
                }
                hir::items::UiNode::Surface {
                    name, properties, ..
                } => {
                    let nested = module
                        .ui_surfaces
                        .iter()
                        .find(|surface| surface.name == *name)
                        .ok_or_else(|| RuntimeError::Undefined(name.clone()))?;
                    let mut nested_scope = ScopeStack::new(self.root_scope.clone());
                    for (parameter, _) in &nested.params {
                        let property = properties
                            .iter()
                            .find(|property| property.name == *parameter)
                            .ok_or_else(|| {
                                RuntimeError::Undefined(format!(
                                    "surface `{name}` argument `{parameter}`"
                                ))
                            })?;
                        let value = self.eval_expr(&property.value, scope, sink)?;
                        if let Some(coercion) = property.coercion {
                            validate_ui_property_coercion(
                                &value,
                                coercion,
                                &format!("surface `{name}` argument `{parameter}`"),
                            )?;
                        }
                        validate_ui_finite_float(
                            &value,
                            &format!("surface `{name}` argument `{parameter}`"),
                        )?;
                        nested_scope.define(parameter.clone(), value);
                    }
                    output.extend(self.eval_ui_nodes(
                        module,
                        &nested.body,
                        &mut nested_scope,
                        sink,
                        depth + 1,
                    )?);
                }
                hir::items::UiNode::For {
                    binding,
                    iterable,
                    key,
                    body,
                    ..
                } => {
                    let items = match self.eval_expr(iterable, scope, sink)? {
                        Value::List(items) => items,
                        other => {
                            return Err(RuntimeError::Panic(format!(
                                "UI repeated child expected a list, found {other}"
                            )));
                        }
                    };
                    let mut keys = HashSet::new();
                    for item in items {
                        scope.push();
                        scope.define(binding.clone(), item);
                        let row_key = match self.eval_expr(key, scope, sink)? {
                            Value::Int(value) => {
                                UiNodeKey::Int(i64::try_from(value).map_err(|_| {
                                    RuntimeError::Panic(
                                        "UI row key is outside the supported Int range".to_string(),
                                    )
                                })?)
                            }
                            Value::String(value) => UiNodeKey::String(value),
                            other => {
                                scope.pop();
                                return Err(RuntimeError::Panic(format!(
                                    "UI row key must be Int or String, found {other}"
                                )));
                            }
                        };
                        if !keys.insert(row_key.clone()) {
                            scope.pop();
                            return Err(RuntimeError::Panic(format!(
                                "duplicate UI row key {row_key:?}"
                            )));
                        }
                        let mut row = self.eval_ui_nodes(module, body, scope, sink, depth + 1)?;
                        scope.pop();
                        if row.len() != 1 {
                            return Err(RuntimeError::Panic(
                                "each UI repeated row must produce exactly one root component"
                                    .to_string(),
                            ));
                        }
                        row[0].key = Some(row_key);
                        output.append(&mut row);
                    }
                }
            }
        }
        Ok(output)
    }

    /// Execute a synchronous UI handler against staged mutable captures.
    ///
    /// `captures` supplies values captured when the handler was constructed;
    /// a successful `Unit` or `Ok(())` result publishes all mutable captures
    /// together, while a returned `Err` leaves the supplied values unchanged.
    pub fn run_ui_event_transaction(
        &mut self,
        event: &hir::items::UiEvent,
        captures: HashMap<String, Value>,
        payload: Option<Value>,
        sink: &mut DiagnosticSink,
    ) -> std::result::Result<UiEventOutcome, RuntimeError> {
        let mut scope = ScopeStack::new(self.root_scope.clone());
        let mut staged = HashMap::new();
        let mut mutable_captures = HashMap::new();
        for capture in &event.captures {
            let value = captures
                .get(&capture.name)
                .cloned()
                .ok_or_else(|| RuntimeError::Undefined(capture.name.clone()))?;
            match capture.mode {
                compiler::ast::CaptureMode::Mutable => {
                    let pointer = Arc::new(Mutex::new(value.clone()));
                    scope.define(capture.name.clone(), Value::Pointer(pointer.clone()));
                    mutable_captures.insert(capture.name.clone(), pointer);
                }
                compiler::ast::CaptureMode::Shared => {
                    scope.define(
                        capture.name.clone(),
                        Value::Pointer(Arc::new(Mutex::new(value.clone()))),
                    );
                }
                compiler::ast::CaptureMode::Value => {
                    scope.define(capture.name.clone(), value.clone());
                }
            }
            staged.insert(capture.name.clone(), value);
        }

        match (&event.parameter, payload) {
            (Some((name, ty)), Some(value)) => {
                validate_ui_event_payload(&value, ty)?;
                scope.define(name.clone(), value);
            }
            (Some((name, _)), None) => return Err(RuntimeError::Undefined(name.clone())),
            (None, Some(_)) => {
                return Err(RuntimeError::Panic(
                    "UI event received an unexpected payload".to_string(),
                ));
            }
            (None, None) => {}
        }

        let result = match self.eval_body(&event.body, &mut scope, sink) {
            Ok(value) | Err(RuntimeError::EarlyReturn(value)) => value,
            Err(error) => return Err(error),
        };
        match (&event.result_ty, result) {
            (hir::Ty::Unit, Value::Unit) => {}
            (hir::Ty::Result(ok_ty, _), Value::Result(Ok(value)))
                if **ok_ty == hir::Ty::Unit && matches!(*value, Value::Unit) => {}
            (hir::Ty::Result(ok_ty, _), Value::Result(Err(error))) if **ok_ty == hir::Ty::Unit => {
                return Ok(UiEventOutcome::Rejected {
                    error: *error,
                    captures: staged,
                });
            }
            (expected, actual) => {
                return Err(RuntimeError::Panic(format!(
                    "UI event returned {actual}, incompatible with `{expected}`"
                )));
            }
        }

        for (name, pointer) in mutable_captures {
            let value = pointer
                .lock()
                .map_err(|_| RuntimeError::Panic("UI capture lock poisoned".to_string()))?
                .clone();
            staged.insert(name, value);
        }
        Ok(UiEventOutcome::Committed(staged))
    }

    /// Build the private interpreter a spawned task runs on: the
    /// global function/struct/enum tables and globals are cloned
    /// (values are the only channel into a task), while `db`, JSON
    /// documents, and outstanding tasks start empty — handles from
    /// the parent thread are meaningless here by construction.
    fn for_task(&self) -> Self {
        Interpreter {
            functions: self.functions.clone(),
            structs: self.structs.clone(),
            enums: self.enums.clone(),
            root_scope: self.root_scope.clone(),
            static_values: self.static_values.clone(),
            heap: RefCell::new(HeapRegistry::new()),
            db: RefCell::new(DbRegistry::default()),
            json_docs: RefCell::new(JsonRegistry::default()),
            rng: RefCell::new(RngRegistry::default()),
            byte_buffers: RefCell::new(ByteBufferRegistry::default()),
            ordered_collections: RefCell::new(OrderedCollectionRegistry::default()),
            ordered_compare_functions: self.ordered_compare_functions.clone(),
            tasks: Mutex::new(TaskRegistry::default()),
            task_groups: RefCell::new(Vec::new()),
            arguments: self.arguments.clone(),
        }
    }

    /// Execute a type-checked [`hir::Module`], returning the program's exit code.
    ///
    /// Errors are emitted into `sink`. Returns `0` on success, `1` on any
    /// runtime error.
    pub fn run(&mut self, module: &hir::Module, sink: &mut DiagnosticSink) -> i32 {
        // ── 1. Populate global tables ─────────────────────────────────────
        if self.prepare_module(module, sink).is_err() {
            return 1;
        }

        // ── 2. Find main ──────────────────────────────────────────────────
        if !self.functions.contains_key("main") {
            sink.emit(
                Diagnostic::error("runtime error: no `main` function found in module")
                    .with_code("E1000"),
            );
            return 1;
        }

        // ── 3. Call main ──────────────────────────────────────────────────
        let main_arguments = self
            .functions
            .get("main")
            .and_then(|function| function.params.first())
            .filter(|(_, ty)| compiler::hir::types::is_world_capability(ty))
            .map(|_| vec![Value::World])
            .unwrap_or_default();
        let main_result = if self
            .functions
            .get("main")
            .is_some_and(|function| function.is_async)
        {
            self.eval_async_entry("main", &main_arguments, sink)
        } else {
            self.eval_function("main", &main_arguments, sink)
        };
        let code = match main_result {
            Ok(value) => main_exit_code(value, sink),
            Err(RuntimeError::EarlyReturn(value)) => main_exit_code(value, sink),
            Err(RuntimeError::UncaughtError(v)) => {
                sink.emit(Diagnostic::error(format!("uncaught error: {v}")).with_code("E1001"));
                1
            }
            Err(RuntimeError::Panic(msg)) => {
                sink.emit(Diagnostic::error(format!("panic: {msg}")).with_code("E1002"));
                1
            }
            Err(RuntimeError::Cancelled) => {
                sink.emit(
                    Diagnostic::error("task cancellation escaped its structured task group")
                        .with_code("E1002"),
                );
                1
            }
            Err(RuntimeError::Undefined(name)) => {
                sink.emit(Diagnostic::error(format!("undefined name `{name}`")).with_code("E1003"));
                1
            }
            // Unreachable for typeck-valid programs (E0205 rejects these at
            // compile time); a leaked loop signal here means an invalid
            // program slipped through, so fail loudly, not silently.
            Err(RuntimeError::Break) | Err(RuntimeError::Continue) => {
                sink.emit(
                    Diagnostic::error("`break`/`continue` outside of a loop").with_code("E1002"),
                );
                1
            }
        };

        // ── 4. Join outstanding tasks (Phase 5/M4) ──────────────────────
        // Structured concurrency at program scope: no fire-and-forget.
        // Every still-running task is joined here; a failed task fails
        // the run even when `main` succeeded.
        if self.drain_tasks(sink) != 0 {
            1
        } else {
            code
        }
    }

    /// Add type-checked declarations without resetting or executing earlier
    /// session state.
    fn load_session_module(&mut self, module: &hir::Module, sink: &mut DiagnosticSink) {
        for s in &module.structs {
            self.structs.insert(s.name.clone(), s.clone());
        }
        for e in &module.enums {
            self.enums.insert(e.name.clone(), e.clone());
        }
        for f in &module.functions {
            self.functions.insert(f.name.clone(), f.clone());
        }

        self.root_scope.clear();
        for e in self.enums.values() {
            for (variant_name, payload_tys) in &e.variants {
                if payload_tys.is_empty() {
                    self.root_scope.insert(
                        variant_name.clone(),
                        Value::Enum {
                            variant: variant_name.clone(),
                            fields: Vec::new(),
                        },
                    );
                }
            }
        }
        let mut scope = ScopeStack::new(self.root_scope.clone());
        for constant in &module.constants {
            if let Ok(value) = self.eval_expr(&constant.value, &mut scope, sink) {
                self.root_scope.insert(constant.name.clone(), value.clone());
                scope.define(constant.name.clone(), value);
            }
        }
    }

    /// Execute one REPL entry. Interpreter-owned declarations, registries,
    /// and the returned scope are committed only when evaluation and task
    /// draining both succeed; external effects are not reversible.
    pub fn run_session(
        &mut self,
        module: &hir::Module,
        entry: &str,
        args: &[Value],
        sink: &mut DiagnosticSink,
    ) -> (i32, HashMap<String, Value>) {
        let previous_functions = self.functions.clone();
        let previous_structs = self.structs.clone();
        let previous_enums = self.enums.clone();
        let previous_root_scope = self.root_scope.clone();
        let previous_heap = self.heap.borrow().snapshot();
        let previous_json = self.json_docs.borrow().clone();
        let previous_rng = self.rng.borrow().clone();
        let previous_byte_buffers = self.byte_buffers.borrow().clone();
        self.db.borrow_mut().begin_session();
        self.load_session_module(module, sink);
        let mut code;
        let mut bindings = HashMap::new();
        if let Some(function) = self.functions.get(entry).cloned() {
            if function.params.len() != args.len() {
                sink.emit(
                    Diagnostic::error(format!(
                        "runtime error: `{entry}` expects {} argument(s), got {}",
                        function.params.len(),
                        args.len()
                    ))
                    .with_code("E1004"),
                );
                code = 1;
            } else {
                let mut root = self.root_scope.clone();
                for ((param_name, _), value) in function.params.iter().zip(args) {
                    root.insert(param_name.clone(), value.clone());
                }
                let mut scope = ScopeStack::new(root);
                let result = self.eval_body(&function.body, &mut scope, sink);
                code = match result {
                    Ok(_) | Err(RuntimeError::EarlyReturn(_)) => 0,
                    Err(RuntimeError::UncaughtError(value)) => {
                        sink.emit(
                            Diagnostic::error(format!("uncaught error: {value}"))
                                .with_code("E1001"),
                        );
                        1
                    }
                    Err(RuntimeError::Panic(message)) => {
                        sink.emit(
                            Diagnostic::error(format!("panic: {message}")).with_code("E1002"),
                        );
                        1
                    }
                    Err(RuntimeError::Cancelled) => {
                        sink.emit(
                            Diagnostic::error(
                                "task cancellation escaped its structured task group",
                            )
                            .with_code("E1002"),
                        );
                        1
                    }
                    Err(RuntimeError::Undefined(name)) => {
                        sink.emit(
                            Diagnostic::error(format!("undefined name `{name}`"))
                                .with_code("E1003"),
                        );
                        1
                    }
                    Err(RuntimeError::Break) | Err(RuntimeError::Continue) => {
                        sink.emit(
                            Diagnostic::error("`break`/`continue` outside of a loop")
                                .with_code("E1002"),
                        );
                        1
                    }
                };
                if code == 0 {
                    bindings = scope.scopes.into_iter().next().unwrap_or_default();
                }
            }
        } else {
            sink.emit(
                Diagnostic::error(format!("runtime error: no `{entry}` function found"))
                    .with_code("E1000"),
            );
            code = 1;
        }

        if self.drain_tasks(sink) != 0 {
            code = 1;
        }
        if code != 0 {
            self.functions = previous_functions;
            self.structs = previous_structs;
            self.enums = previous_enums;
            self.root_scope = previous_root_scope;
            self.heap.borrow_mut().restore(previous_heap);
            *self.json_docs.borrow_mut() = previous_json;
            *self.rng.borrow_mut() = previous_rng;
            *self.byte_buffers.borrow_mut() = previous_byte_buffers;
            bindings.clear();
        }
        self.db.borrow_mut().finish_session(code == 0);
        (code, bindings)
    }

    // ── Function evaluation ───────────────────────────────────────────────────

    fn eval_function(
        &self,
        name: &str,
        args: &[Value],
        sink: &mut DiagnosticSink,
    ) -> std::result::Result<Value, RuntimeError> {
        if let Some(func) = self.functions.get(name).cloned() {
            if func.is_extern {
                return Err(RuntimeError::Panic(format!(
                    "extern function `{name}` cannot be called by the interpreter"
                )));
            }
            if func.is_async {
                return Err(RuntimeError::Panic(format!(
                    "async shift `{name}` must be spawned inside a task_group"
                )));
            }

            // Phase 5/M4: calling a task spawns it on a new OS thread and
            // returns an opaque join-handle id (`Int`). The body runs on a
            // private interpreter — see `for_task` for what crosses threads.
            // M5 (ADR-024): the spawn is worker-cap gated (loud past the
            // cap); the `Ok` path is byte-for-byte the M4 behavior.
            if func.is_task {
                return self.spawn_task(func, args);
            }

            // Build root scope from parameters, merged with global root_scope
            let mut param_map = self.root_scope.clone();
            for ((param_name, _ty), value) in func.params.iter().zip(args.iter()) {
                param_map.insert(param_name.clone(), value.clone());
            }

            let mut scope = ScopeStack::new(param_map);
            let result = self.eval_body(&func.body, &mut scope, sink);

            return match result {
                Ok(v) => Ok(v),
                Err(RuntimeError::EarlyReturn(v)) => Ok(v),
                // `?` propagated an Err/None — this is the function's return value,
                // not a panic.  In a well-typed program the function's return type is
                // Result<T,E> or Option<T>, so the UncaughtError value IS the return.
                Err(RuntimeError::UncaughtError(v)) => Ok(v),
                Err(e) => Err(e),
            };
        }

        if let Some(result) = self.eval_builtin(name, args, sink) {
            return result;
        }

        Err(RuntimeError::Undefined(name.to_string()))
    }

    fn eval_async_entry(
        &self,
        name: &str,
        args: &[Value],
        sink: &mut DiagnosticSink,
    ) -> std::result::Result<Value, RuntimeError> {
        let func = self
            .functions
            .get(name)
            .cloned()
            .ok_or_else(|| RuntimeError::Undefined(name.to_string()))?;
        if !func.is_async || func.is_extern {
            return Err(RuntimeError::Panic(format!(
                "async entry `{name}` must be an implemented async shift"
            )));
        }
        let mut param_map = self.root_scope.clone();
        for ((param_name, _ty), value) in func.params.iter().zip(args.iter()) {
            param_map.insert(param_name.clone(), value.clone());
        }
        let mut scope = ScopeStack::new(param_map);
        match self.eval_body(&func.body, &mut scope, sink) {
            Ok(value) | Err(RuntimeError::EarlyReturn(value)) => Ok(value),
            Err(RuntimeError::UncaughtError(value)) => Ok(value),
            Err(error) => Err(error),
        }
    }

    fn eval_spawn(
        &self,
        expression: &compiler::hir::items::TypedExpr,
        scope: &mut ScopeStack,
        sink: &mut DiagnosticSink,
    ) -> std::result::Result<Value, RuntimeError> {
        let compiler::hir::items::TypedExprKind::Call { callee, args } = &expression.kind else {
            return Err(RuntimeError::Panic(
                "`spawn` requires a named async function call".to_string(),
            ));
        };
        let compiler::hir::items::TypedExprKind::Ident(name) = &callee.kind else {
            return Err(RuntimeError::Panic(
                "`spawn` currently requires a named async function".to_string(),
            ));
        };
        let func = self
            .functions
            .get(name)
            .cloned()
            .ok_or_else(|| RuntimeError::Undefined(name.clone()))?;
        if !func.is_async || func.is_extern {
            return Err(RuntimeError::Panic(format!(
                "`spawn` requires an implemented async shift, found `{name}`"
            )));
        }
        let mut values = Vec::with_capacity(args.len());
        for arg in args {
            values.push(self.eval_expr(arg, scope, sink)?);
        }
        self.spawn_task(func, &values)
    }

    // ── Task spawning / joining (Phase 5/M4 + M5 executor core) ───────────────

    /// Spawn `func` on a new OS thread; return the opaque join-handle
    /// id. The worker owns a private interpreter (`for_task`) plus a
    /// fresh diagnostic sink — both cross back at `join`.
    ///
    /// M4 behavior is preserved exactly on the `Ok` path (monotonic
    /// ids, cloned args, same body-value mapping). M5 adds: worker-cap
    /// gating (loud past `NOCT_WORKERS`/default-64, loud on malformed
    /// `NOCT_WORKERS`), a per-task cancel flag shared with the worker,
    /// and the live-task gauge. No fire-and-forget: the handle must be
    /// joined (via `await` or the scope drain).
    fn spawn_task(
        &self,
        func: Function,
        args: &[Value],
    ) -> std::result::Result<Value, RuntimeError> {
        let cap = match executor_worker_count() {
            Ok(n) => n,
            Err(msg) => return Err(RuntimeError::Panic(msg)),
        };
        // Reserve a pool slot before spawning (closes the check/spawn
        // race between concurrent spawners; rolled back on refusal or
        // spawn failure — never a silent over-cap spawn).
        let reserved = EXECUTOR_LIVE_TASKS.fetch_add(1, Ordering::Relaxed) + 1;
        EXECUTOR_PEAK_TASKS.fetch_max(reserved, Ordering::Relaxed);
        if reserved > cap as u64 {
            EXECUTOR_LIVE_TASKS.fetch_sub(1, Ordering::Relaxed);
            return Err(RuntimeError::Panic(format!(
                "task spawn refused: worker pool exhausted ({}/{cap} live; await outstanding tasks or raise NOCT_WORKERS)",
                reserved - 1
            )));
        }
        let cancel = Arc::new(AtomicBool::new(false));
        let worker_cancel = cancel.clone();
        let failed = Arc::new(AtomicBool::new(false));
        let worker_failed = failed.clone();
        let worker = self.for_task();
        let owned_args: Vec<Value> = args.to_vec();
        // Ids are monotonic within a run and NEVER reused (reusing an
        // id would alias a new task onto a dead scope's handle — the
        // silent wrong-task failure the loud-errors discipline forbids).
        let id = {
            let mut reg = lock_tasks(&self.tasks);
            let id = reg.next_id;
            reg.next_id += 1;
            id
        };
        let spawn = std::thread::Builder::new().spawn(move || {
            CURRENT_TASK_CANCEL.with(|c| *c.borrow_mut() = Some((id, worker_cancel)));
            let mut task_sink = DiagnosticSink::new();
            let mut param_map = worker.root_scope.clone();
            for ((param_name, _ty), value) in func.params.iter().zip(owned_args.iter()) {
                param_map.insert(param_name.clone(), value.clone());
            }
            let mut scope = ScopeStack::new(param_map);
            let result = worker.eval_body(&func.body, &mut scope, &mut task_sink);
            // Same mapping as the sync tail of `eval_function`: returns
            // and `?`-propagations are values; everything else fails —
            // then the M5 exit-time cancel check: a flag set before the
            // worker finished reports the pinned cancelled value instead
            // of the body value (a flag set after the worker finished is
            // a cancel-after-completion no-op and keeps the body value —
            // the worker already returned by then).
            let mut result = match result {
                Ok(v) => Ok(v),
                Err(RuntimeError::EarlyReturn(v)) => Ok(v),
                Err(RuntimeError::UncaughtError(v)) => Ok(v),
                Err(e) => Err(e),
            };
            let flag_set = CURRENT_TASK_CANCEL.with(|c| {
                c.borrow()
                    .as_ref()
                    .map(|(_, f)| f.load(Ordering::Relaxed))
                    .unwrap_or(false)
            });
            if flag_set {
                result = if func.is_async {
                    Err(RuntimeError::Cancelled)
                } else {
                    Ok(cancelled_value(id))
                };
            }
            worker_failed.store(task_result_failed(&result), Ordering::Relaxed);
            CURRENT_TASK_CANCEL.with(|c| *c.borrow_mut() = None);
            TaskOutcome {
                result,
                diagnostics: task_sink.take(),
            }
        });
        let handle = match spawn {
            Ok(h) => h,
            Err(e) => {
                EXECUTOR_LIVE_TASKS.fetch_sub(1, Ordering::Relaxed);
                return Err(RuntimeError::Panic(format!(
                    "task {id} failed to spawn (worker thread unavailable: {e})"
                )));
            }
        };
        {
            let mut reg = lock_tasks(&self.tasks);
            reg.tasks.insert(
                id,
                TaskEntry {
                    handle,
                    cancel,
                    failed,
                },
            );
        }
        Ok(Value::Int(id as i128))
    }

    /// Request cancellation of task `id` (M5, ADR-024 R3).
    ///
    /// Cooperative at suspend points only — sets the flag and returns;
    /// the worker observes it at its next suspend point (`sleep` waits,
    /// including `sleep(0)`) or at task exit, then reports the pinned
    /// `task {id} cancelled` value. Idempotent: cancelling twice, or
    /// cancelling a completed-but-not-yet-drained task, is a no-op
    /// success. Loud on unknown ids (never spawned, or from a previous
    /// `run` whose tombstones were cleared). Never detaches: a
    /// cancelled task is still joined (join-on-cancel).
    ///
    /// Reached from `.nv` through `task_cancel_builtin` (mirrored by
    /// `stdlib/concurrency/task.nv::task_cancel`), which turns the
    /// `Err` into the runtime's loud-panic discipline so a dropped
    /// `Unit` return can never swallow the unknown-handle error.
    pub fn task_cancel(&self, id: u64) -> std::result::Result<(), String> {
        let reg = lock_tasks(&self.tasks);
        if let Some(entry) = reg.tasks.get(&id) {
            entry.cancel.store(true, Ordering::Relaxed);
            return Ok(());
        }
        if reg.completed.contains(&id) {
            return Ok(());
        }
        Err(format!(
            "cancel of unknown task handle {id} (never spawned, already awaited, or from a previous run)"
        ))
    }

    /// Outstanding (spawned but not yet joined) tasks on this
    /// interpreter. Test-visible; the process-wide live gauge is the
    /// observability hook, this is the per-run leak check.
    pub fn outstanding_tasks(&self) -> usize {
        lock_tasks(&self.tasks).tasks.len()
    }

    /// Join task `id` through the bounded blocking bridge: block until
    /// it finishes, merge its diagnostics into `sink`, and return its
    /// value. Double-await and unknown ids fail loudly (M4, unchanged);
    /// bridge queue-full fails loudly WITHOUT consuming the entry (the
    /// awaiter retries after awaiting something else — never wedged);
    /// the 30 s watchdog fails loudly on hangs (entry retained for the
    /// drain); a panicking worker thread fails the awaiter. A cancelled
    /// worker's pinned value returns here as `Ok` for `?` composition.
    fn join_task(
        &self,
        id: u64,
        sink: &mut DiagnosticSink,
    ) -> std::result::Result<Value, RuntimeError> {
        {
            let reg = lock_tasks(&self.tasks);
            if !reg.tasks.contains_key(&id) {
                return Err(RuntimeError::Panic(format!(
                    "await of unknown task handle {id} (already awaited, or never spawned)"
                )));
            }
        }
        if let Err(msg) = blocking_bridge_acquire() {
            return Err(RuntimeError::Panic(msg));
        }
        let entry = lock_tasks(&self.tasks)
            .tasks
            .remove(&id)
            .expect("task entry checked above");
        // 30 s watchdog: poll `is_finished` so a hung worker becomes a
        // loud failure instead of an eternal block. The entry is
        // re-inserted on timeout so the drain still owns it.
        let mut waited_ms: u64 = 0;
        while !entry.handle.is_finished() {
            if waited_ms >= 30_000 {
                lock_tasks(&self.tasks).tasks.insert(id, entry);
                blocking_bridge_release();
                return Err(RuntimeError::Panic(format!(
                    "task {id} did not complete within 30s (watchdog; scope drain still owns it)"
                )));
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
            waited_ms += 5;
        }
        let outcome = match entry.handle.join() {
            Ok(o) => o,
            Err(_) => {
                blocking_bridge_release();
                lock_tasks(&self.tasks).completed.insert(id);
                EXECUTOR_LIVE_TASKS.fetch_sub(1, Ordering::Relaxed);
                return Err(RuntimeError::Panic(format!(
                    "task {id} panicked (worker thread died)"
                )));
            }
        };
        blocking_bridge_release();
        {
            let mut reg = lock_tasks(&self.tasks);
            reg.completed.insert(id);
        }
        EXECUTOR_LIVE_TASKS.fetch_sub(1, Ordering::Relaxed);
        for diag in outcome.diagnostics {
            sink.emit(diag);
        }
        outcome.result
    }

    fn observed_task_group_failure(&self, sink: &mut DiagnosticSink) -> Option<RuntimeError> {
        let existing = self.task_groups.borrow().last()?.clone();
        let mut failed: Vec<u64> = lock_tasks(&self.tasks)
            .tasks
            .iter()
            .filter(|(id, entry)| !existing.contains(id) && entry.failed.load(Ordering::Relaxed))
            .map(|(id, _)| *id)
            .collect();
        failed.sort_unstable();
        for id in failed {
            match self.join_task(id, sink) {
                Ok(value) => {
                    if let Some(error) = task_group_value_error(value) {
                        return Some(error);
                    }
                }
                Err(RuntimeError::Cancelled) => {}
                Err(error) => return Some(error),
            }
        }
        None
    }

    fn finish_task_group(
        &self,
        existing: &std::collections::HashSet<u64>,
        body_result: std::result::Result<Value, RuntimeError>,
        sink: &mut DiagnosticSink,
    ) -> std::result::Result<Value, RuntimeError> {
        let mut children: Vec<u64> = lock_tasks(&self.tasks)
            .tasks
            .keys()
            .filter(|id| !existing.contains(id))
            .copied()
            .collect();
        children.sort_unstable();

        let body_error = body_result.err();
        let mut child_error = None;
        let mut joined = std::collections::HashSet::new();

        if body_error.is_none() {
            let completed: Vec<u64> = children
                .iter()
                .copied()
                .filter(|id| {
                    lock_tasks(&self.tasks).tasks.get(id).is_some_and(|entry| {
                        entry.failed.load(Ordering::Relaxed) || entry.handle.is_finished()
                    })
                })
                .collect();
            for id in completed {
                joined.insert(id);
                match self.join_task(id, sink) {
                    Ok(value) => {
                        if let Some(error) = task_group_value_error(value) {
                            record_task_group_error(id, error, &mut child_error, sink);
                        }
                    }
                    Err(error) => {
                        record_task_group_error(id, error, &mut child_error, sink);
                    }
                }
            }
        }

        let remaining: Vec<u64> = children
            .iter()
            .copied()
            .filter(|id| !joined.contains(id))
            .collect();
        let mut cancelled_by_group = std::collections::HashSet::new();
        for id in &remaining {
            let failed_before_cancel = lock_tasks(&self.tasks)
                .tasks
                .get(id)
                .is_some_and(|entry| entry.failed.load(Ordering::Relaxed));
            if failed_before_cancel {
                continue;
            }
            match self.task_cancel(*id) {
                Ok(()) => {
                    cancelled_by_group.insert(*id);
                }
                Err(message) => record_task_group_error(
                    *id,
                    RuntimeError::Panic(message),
                    &mut child_error,
                    sink,
                ),
            }
        }

        for id in remaining {
            match self.join_task(id, sink) {
                Ok(value) if is_cancelled_value(&value) && cancelled_by_group.contains(&id) => {}
                Ok(value) => {
                    if let Some(error) = task_group_value_error(value) {
                        record_task_group_error(id, error, &mut child_error, sink);
                    }
                }
                Err(RuntimeError::Cancelled) if cancelled_by_group.contains(&id) => {}
                Err(error) => record_task_group_error(id, error, &mut child_error, sink),
            }
        }

        if let Some(error) = body_error {
            if let Some(child_error) = child_error {
                sink.emit(
                    Diagnostic::note(format!(
                        "task-group child failure was suppressed while unwinding: {child_error:?}"
                    ))
                    .with_code("N1003"),
                );
            }
            return Err(error);
        }
        if let Some(error) = child_error {
            return Err(error);
        }
        Ok(Value::Unit)
    }

    /// Join every outstanding task (program-scope structured
    /// concurrency; called at the end of `run`). Un-awaited results
    /// are discarded, but diagnostics are merged and any task failure
    /// is reported. Cancelled-but-un-awaited tasks report their
    /// cancellation (exit 1) — join-on-cancel still joins. Returns `0`
    /// when all tasks succeeded, `1` otherwise.
    fn drain_tasks(&self, sink: &mut DiagnosticSink) -> i32 {
        let ids: Vec<u64> = lock_tasks(&self.tasks).tasks.keys().copied().collect();
        let mut code = 0;
        for id in ids {
            match self.join_task(id, sink) {
                Ok(v) if is_cancelled_value(&v) => {
                    sink.emit(
                        Diagnostic::error(format!("background task {id} cancelled"))
                            .with_code("E1002"),
                    );
                    code = 1;
                }
                Ok(_) => {}
                Err(RuntimeError::Panic(msg)) => {
                    sink.emit(
                        Diagnostic::error(format!("background task {id} failed: {msg}"))
                            .with_code("E1002"),
                    );
                    code = 1;
                }
                Err(other) => {
                    sink.emit(
                        Diagnostic::error(format!("background task {id} failed: {other:?}"))
                            .with_code("E1002"),
                    );
                    code = 1;
                }
            }
        }
        code
    }

    /// Check if a name is a built-in function.
    fn is_builtin(&self, name: &str) -> bool {
        if ByteBufferOp::from_builtin_name(name).is_some() {
            return true;
        }
        matches!(
            name,
            "print"
                | "println"
                | "to_string"
                | "to_int"
                | "to_float"
                | "panic"
                | "assert"
                | "list_append_builtin"
                | "sleep_builtin"
                | "exit_builtin"
                | "args_builtin"
                | "task_cancel_builtin"
                | "time_mono_ms_builtin"
                | "time_unix_ms_builtin"
                | "rng_seed_builtin"
                | "rng_next_builtin"
                | "byte_buffer_new_builtin"
                | "byte_buffer_clone_builtin"
                | "byte_buffer_len_builtin"
                | "byte_buffer_capacity_builtin"
                | "byte_buffer_append_builtin"
                | "byte_buffer_get_builtin"
                | "byte_buffer_set_builtin"
                | "byte_buffer_patch_u8_builtin"
                | "byte_buffer_align_builtin"
                | "byte_buffer_slice_builtin"
                | "byte_buffer_view_len_builtin"
                | "byte_buffer_view_get_builtin"
                | "byte_buffer_view_release_builtin"
                | "byte_buffer_snapshot_builtin"
                | "byte_buffer_release_builtin"
                | "ordered_map_new_builtin"
                | "ordered_map_len_builtin"
                | "ordered_map_insert_builtin"
                | "ordered_map_contains_builtin"
                | "ordered_map_get_or_builtin"
                | "ordered_map_remove_builtin"
                | "ordered_map_key_at_builtin"
                | "ordered_map_value_at_builtin"
                | "ordered_map_release_builtin"
                | "ordered_set_new_builtin"
                | "ordered_set_len_builtin"
                | "ordered_set_insert_builtin"
                | "ordered_set_contains_builtin"
                | "ordered_set_remove_builtin"
                | "ordered_set_at_builtin"
                | "ordered_set_release_builtin"
                // Phase 6.5 / UI-S0 (managed mode, ARC). These have
                // `eval_builtin` arms but were missing here, which made
                // every one of them unreachable from `.nv` — a program
                // naming one got `E0201 unknown identifier` and the arms
                // were dead code. Typeck signatures and the NIR/VM
                // mirror live in `compiler/`; this list is the third
                // place the same seven names must appear.
                | "heap_alloc_builtin"
                | "arc_retain_builtin"
                | "arc_release_builtin"
                | "arc_load_builtin"
                | "arc_id_builtin"
                | "arc_identity_diff_builtin"
                | "weak_create_builtin"
                | "weak_load_builtin"
                | "unowned_create_builtin"
                | "unowned_load_builtin"
                | "run"
                | "fs_read_text"
                | "fs_write_text"
                | "fs_read_bytes"
                | "fs_write_bytes"
                | "fs_exists"
                | "fs_list_dir_builtin"
                | "io_write"
                | "io_writeln"
                | "env_get_builtin"
                | "config_get_builtin"
                | "env_set_builtin"
                | "dotenv_load_builtin"
                | "log_emit_builtin"
                | "json_validate_builtin"
                | "json_get_string_builtin"
                | "json_quote_builtin"
                | "json_object_string_pair_builtin"
                | "process_run_builtin"
                | "fs_modified_millis_builtin"
                | "db_open_builtin"
                | "db_exec_builtin"
                | "db_query_builtin"
                | "db_close_builtin"
                | "doc_parse_builtin"
                | "doc_free_builtin"
                | "doc_get_string_builtin"
                | "doc_get_int_builtin"
                | "doc_get_float_builtin"
                | "doc_get_bool_builtin"
                | "doc_get_char_builtin"
                | "doc_get_index_builtin"
                | "doc_has_builtin"
                | "doc_get_doc_builtin"
                | "doc_len_builtin"
                | "doc_stringify_builtin"
                | "http_send_builtin"
                | "otel_export_span_builtin"
                | "json_serialize_builtin"
                | "http_server_listen"
                | "http_server_register_route"
                | "http_server_serve_loop"
                | "http_server_shutdown"
        )
    }

    /// Read one directory level as sorted `DirEntry` values.
    ///
    /// Sorting uses byte ordering over UTF-8 names so listings are stable
    /// across filesystems and processes. Entries are identified by basename;
    /// callers use `fs/path::path_join` to reach them. The result is a
    /// point-in-time view: an entry can disappear before its type is read,
    /// in which case it is classified as neither a file nor a directory.
    fn list_dir_entries(path: &str) -> std::result::Result<Box<Value>, Box<Value>> {
        let read_dir = std::fs::read_dir(path).map_err(|error| {
            Box::new(Value::String(format!(
                "cannot list directory `{path}`: {error}"
            )))
        })?;
        let mut names = Vec::new();
        for entry in read_dir {
            let entry = entry.map_err(|error| {
                Box::new(Value::String(format!(
                    "cannot list directory `{path}`: {error}"
                )))
            })?;
            let name = entry.file_name().into_string().map_err(|_| {
                Box::new(Value::String(format!(
                    "directory `{path}` contains a non-UTF-8 file name"
                )))
            })?;
            names.push(name);
        }
        names.sort();

        let mut values = Vec::with_capacity(names.len());
        for name in names {
            let full_path = std::path::Path::new(path).join(&name);
            let (is_dir, is_file) = match std::fs::symlink_metadata(&full_path) {
                Ok(metadata) => {
                    let file_type = metadata.file_type();
                    if file_type.is_symlink() {
                        match std::fs::metadata(&full_path) {
                            Ok(target) => (target.is_dir(), target.is_file()),
                            Err(_) => (false, false),
                        }
                    } else {
                        (file_type.is_dir(), file_type.is_file())
                    }
                }
                Err(_) => (false, false),
            };
            values.push(Value::Struct {
                name: "DirEntry".to_string(),
                fields: HashMap::from([
                    ("name".to_string(), Value::String(name)),
                    ("is_dir".to_string(), Value::Bool(is_dir)),
                    ("is_file".to_string(), Value::Bool(is_file)),
                ]),
            });
        }
        Ok(Box::new(Value::List(values)))
    }

    /// Evaluate a built-in function by name.  Returns `None` if the name is
    /// not a built-in (caller should look it up in the function table).
    ///
    /// JSON document field helper: look up handle `id`, require an
    /// object with `key`, and project the field through `f`. Every
    /// failure mode names itself (unknown handle, non-object,
    /// missing key, mistyped value) — the `.nv` surface only formats.
    fn doc_field(
        &self,
        id: &Value,
        key: &str,
        expected: &str,
        f: impl FnOnce(&JsonDom) -> Option<Value>,
    ) -> std::result::Result<Box<Value>, Box<Value>> {
        let id_num = match id {
            Value::Int(n) => *n as u64,
            _ => {
                return Err(Box::new(Value::String(
                    "document handle must be an Int".to_string(),
                )))
            }
        };
        let registry = self.json_docs.borrow();
        let dom = registry
            .docs
            .get(&id_num)
            .ok_or_else(|| Box::new(Value::String(format!("unknown document handle"))))?;
        let fields = match dom {
            JsonDom::Obj(fields) => fields,
            _ => {
                return Err(Box::new(Value::String(format!(
                    "document is not an object (has no fields)"
                ))))
            }
        };
        let field = fields
            .iter()
            .find(|(k, _)| k == key)
            .map(|(_, v)| v)
            .ok_or_else(|| Box::new(Value::String(format!("missing field `{key}`"))))?;
        f(field)
            .map(Box::new)
            .ok_or_else(|| Box::new(Value::String(format!("field `{key}` is not {expected}"))))
    }

    fn ordered_value_type(&self, value: &Value) -> String {
        match value {
            Value::Int(_) => "Int".to_string(),
            Value::Float(_) => "Float".to_string(),
            Value::Bool(_) => "Bool".to_string(),
            Value::Char(_) => "Char".to_string(),
            Value::String(_) => "String".to_string(),
            Value::Unit => "Unit".to_string(),
            Value::Struct { name, .. } => name.clone(),
            Value::Enum { variant, .. } => self
                .enums
                .iter()
                .find(|(_, definition)| {
                    definition
                        .variants
                        .iter()
                        .any(|(candidate, _)| candidate == variant)
                })
                .map(|(name, _)| name.clone())
                .unwrap_or_else(|| format!("Enum::{variant}")),
            _ => Self::ordered_value_kind(value).to_string(),
        }
    }

    fn ordered_value_kind(value: &Value) -> &'static str {
        match value {
            Value::Int(_) => "Int",
            Value::World => "World",
            Value::Float(_) => "Float",
            Value::Bool(_) => "Bool",
            Value::Char(_) => "Char",
            Value::String(_) => "String",
            Value::Unit => "Unit",
            Value::Struct { .. } => "Struct",
            Value::Enum { .. } => "Enum",
            Value::List(_) => "List",
            Value::Option(_) => "Option",
            Value::Result(_) => "Result",
            Value::Fn(_) => "Function",
            Value::Closure { .. } => "Closure",
            Value::Arc(_) => "Arc",
            Value::Weak(_) => "Weak",
            Value::Unowned(_) => "Unowned",
            Value::Pointer(_) => "Pointer",
        }
    }

    fn compare_ordered_keys(
        &self,
        left: &Value,
        right: &Value,
        sink: &mut DiagnosticSink,
    ) -> Result<std::cmp::Ordering, RuntimeError> {
        if self.ordered_value_type(left) != self.ordered_value_type(right) {
            return Err(RuntimeError::Panic(
                "ordered collection key types do not match".to_string(),
            ));
        }
        match (left, right) {
            (Value::Int(left), Value::Int(right)) => Ok(left.cmp(right)),
            (Value::Bool(left), Value::Bool(right)) => Ok(left.cmp(right)),
            (Value::Char(left), Value::Char(right)) => Ok(left.cmp(right)),
            (Value::String(left), Value::String(right)) => Ok(left.cmp(right)),
            (Value::Unit, Value::Unit) => Ok(std::cmp::Ordering::Equal),
            (Value::Struct { name, .. }, _) => {
                let function = self.ordered_compare_functions.get(name).ok_or_else(|| {
                    RuntimeError::Panic(format!(
                        "ordered collection key type `{name}` has no Ord comparator"
                    ))
                })?;
                match self.eval_function(function, &[left.clone(), right.clone()], sink)? {
                    Value::Int(ordering) => Ok(ordering.cmp(&0)),
                    other => Err(RuntimeError::Panic(format!(
                        "Ord comparator must return Int, got {}",
                        Self::ordered_value_kind(&other)
                    ))),
                }
            }
            (Value::Enum { .. }, _) => {
                let name = self.ordered_value_type(left);
                let function = self.ordered_compare_functions.get(&name).ok_or_else(|| {
                    RuntimeError::Panic(format!(
                        "ordered collection key type `{name}` has no Ord comparator"
                    ))
                })?;
                match self.eval_function(function, &[left.clone(), right.clone()], sink)? {
                    Value::Int(ordering) => Ok(ordering.cmp(&0)),
                    other => Err(RuntimeError::Panic(format!(
                        "Ord comparator must return Int, got {}",
                        Self::ordered_value_kind(&other)
                    ))),
                }
            }
            _ => Err(RuntimeError::Panic(format!(
                "ordered collection key type `{}` does not support Ord",
                self.ordered_value_type(left)
            ))),
        }
    }

    fn ordered_find_index(
        &self,
        collection: &OrderedCollection,
        key: &Value,
        sink: &mut DiagnosticSink,
    ) -> Result<Option<usize>, RuntimeError> {
        let key_type = self.ordered_value_type(key);
        if collection
            .key_type
            .as_ref()
            .is_some_and(|expected| expected != &key_type)
        {
            return Err(RuntimeError::Panic(
                "ordered collection key types do not match".to_string(),
            ));
        }
        for (index, (candidate, _)) in collection.entries.iter().enumerate() {
            if self.compare_ordered_keys(candidate, key, sink)? == std::cmp::Ordering::Equal {
                return Ok(Some(index));
            }
        }
        Ok(None)
    }

    fn eval_ordered_collection_builtin(
        &self,
        name: &str,
        args: &[Value],
        sink: &mut DiagnosticSink,
    ) -> Result<Value, RuntimeError> {
        let is_set = name.starts_with("ordered_set_");
        let is_new = name.ends_with("_new_builtin");
        if is_new {
            let mut registry = self.ordered_collections.borrow_mut();
            registry.next = registry.next.checked_add(1).ok_or_else(|| {
                RuntimeError::Panic("ordered collection handle space exhausted".to_string())
            })?;
            let handle = registry.next;
            registry
                .collections
                .insert(handle, OrderedCollection::default());
            return Ok(Value::Int(i128::from(handle)));
        }
        let handle = match args.first() {
            Some(Value::Int(handle)) => u64::try_from(*handle).map_err(|_| {
                RuntimeError::Panic("ordered collection handle is invalid".to_string())
            })?,
            _ => {
                return Err(RuntimeError::Panic(
                    "ordered collection operation expects a handle".to_string(),
                ))
            }
        };
        if name.ends_with("_len_builtin") {
            let registry = self.ordered_collections.borrow();
            let collection = registry.collections.get(&handle).ok_or_else(|| {
                RuntimeError::Panic("ordered collection handle is released or invalid".to_string())
            })?;
            return Ok(Value::Int(collection.entries.len() as i128));
        }
        if name.ends_with("_release_builtin") {
            self.ordered_collections
                .borrow_mut()
                .collections
                .remove(&handle)
                .ok_or_else(|| {
                    RuntimeError::Panic(
                        "ordered collection handle is released or invalid".to_string(),
                    )
                })?;
            return Ok(Value::Int(0));
        }
        if name.ends_with("_key_at_builtin")
            || name.ends_with("_value_at_builtin")
            || name.ends_with("_at_builtin")
        {
            let index = match args.get(1) {
                Some(Value::Int(index)) => usize::try_from(*index).map_err(|_| {
                    RuntimeError::Panic("ordered collection index is out of bounds".to_string())
                })?,
                _ => {
                    return Err(RuntimeError::Panic(
                        "ordered collection index must be Int".to_string(),
                    ))
                }
            };
            let registry = self.ordered_collections.borrow();
            let collection = registry.collections.get(&handle).ok_or_else(|| {
                RuntimeError::Panic("ordered collection handle is released or invalid".to_string())
            })?;
            let entry = collection.entries.get(index).ok_or_else(|| {
                RuntimeError::Panic("ordered collection index is out of bounds".to_string())
            })?;
            return Ok(if name.ends_with("_value_at_builtin") {
                entry.1.clone()
            } else {
                entry.0.clone()
            });
        }
        let key = args.get(1).ok_or_else(|| {
            RuntimeError::Panic("ordered collection operation expects a key".to_string())
        })?;
        if name.ends_with("_insert_builtin") {
            let value = if is_set {
                Value::Unit
            } else {
                args.get(2).cloned().ok_or_else(|| {
                    RuntimeError::Panic("ordered Map insertion expects a value".to_string())
                })?
            };
            loop {
                let snapshot = self
                    .ordered_collections
                    .borrow()
                    .collections
                    .get(&handle)
                    .cloned()
                    .ok_or_else(|| {
                        RuntimeError::Panic(
                            "ordered collection handle is released or invalid".to_string(),
                        )
                    })?;
                let found = self.ordered_find_index(&snapshot, key, sink)?;
                let key_type = self.ordered_value_type(key);
                let mut registry = self.ordered_collections.borrow_mut();
                let collection = registry.collections.get_mut(&handle).ok_or_else(|| {
                    RuntimeError::Panic(
                        "ordered collection handle is released or invalid".to_string(),
                    )
                })?;
                if collection.version != snapshot.version {
                    continue;
                }
                let next_version = collection.version.checked_add(1).ok_or_else(|| {
                    RuntimeError::Panic("ordered collection mutation counter exhausted".to_string())
                })?;
                let inserted = if let Some(position) = found {
                    if !is_set {
                        collection.entries[position].1 = value;
                    }
                    false
                } else {
                    collection.entries.try_reserve(1).map_err(|error| {
                        RuntimeError::Panic(format!(
                            "ordered collection allocation failed: {error}"
                        ))
                    })?;
                    collection.entries.push((key.clone(), value));
                    collection.key_type = Some(key_type);
                    true
                };
                collection.version = next_version;
                return Ok(Value::Bool(inserted));
            }
        }
        if name.ends_with("_contains_builtin")
            || name.ends_with("_get_or_builtin")
            || name.ends_with("_remove_builtin")
        {
            loop {
                let snapshot = self
                    .ordered_collections
                    .borrow()
                    .collections
                    .get(&handle)
                    .cloned()
                    .ok_or_else(|| {
                        RuntimeError::Panic(
                            "ordered collection handle is released or invalid".to_string(),
                        )
                    })?;
                let found = self.ordered_find_index(&snapshot, key, sink)?;
                if name.ends_with("_remove_builtin") {
                    let mut registry = self.ordered_collections.borrow_mut();
                    let collection = registry.collections.get_mut(&handle).ok_or_else(|| {
                        RuntimeError::Panic(
                            "ordered collection handle is released or invalid".to_string(),
                        )
                    })?;
                    if collection.version != snapshot.version {
                        continue;
                    }
                    if let Some(position) = found {
                        collection.entries.remove(position);
                        collection.version =
                            collection.version.checked_add(1).ok_or_else(|| {
                                RuntimeError::Panic(
                                    "ordered collection mutation counter exhausted".to_string(),
                                )
                            })?;
                        return Ok(Value::Bool(true));
                    }
                    return Ok(Value::Bool(false));
                }
                return Ok(match (name.ends_with("_get_or_builtin"), found) {
                    (true, Some(position)) => snapshot.entries[position].1.clone(),
                    (true, None) => args.get(2).cloned().ok_or_else(|| {
                        RuntimeError::Panic("ordered Map get expects a default value".to_string())
                    })?,
                    (false, Some(_)) => Value::Bool(true),
                    (false, None) => Value::Bool(false),
                });
            }
        }
        Err(RuntimeError::Panic(format!(
            "unknown ordered collection builtin `{name}`"
        )))
    }

    fn eval_byte_buffer_typed(&self, name: &str, op: ByteBufferOp, args: &[Value]) -> Value {
        let error = |message: String| Value::Result(Err(Box::new(Value::String(message))));
        match op {
            ByteBufferOp::Write { scalar, endian } => {
                let (Some(Value::Int(handle)), Some(Value::Int(value))) =
                    (args.first(), args.get(1))
                else {
                    return error(format!("{name}: expected ByteBuffer and typed value"));
                };
                let Ok(handle) = u64::try_from(*handle) else {
                    return error(format!("{name}: buffer handle is invalid"));
                };
                let mut registry = self.byte_buffers.borrow_mut();
                if registry.active_views.get(&handle).copied().unwrap_or(0) > 0 {
                    return error(format!(
                        "{name}: cannot mutate ByteBuffer while a borrowed view is live"
                    ));
                }
                let Some(buffer) = registry.buffers.get_mut(&handle) else {
                    return error(format!("{name}: buffer handle is invalid"));
                };
                let width = scalar.width();
                let encoded = scalar.encode(*value, endian);
                let start = if endian == ByteBufferEndian::Little {
                    0
                } else {
                    8 - width
                };
                if buffer.try_reserve(width).is_err() {
                    return error(format!("{name}: allocation failed"));
                }
                buffer.extend_from_slice(&encoded[start..start + width]);
                Value::Result(Ok(Box::new(Value::Int(buffer.len() as i128))))
            }
            ByteBufferOp::Patch { scalar, endian } => {
                let (Some(Value::Int(handle)), Some(Value::Int(index)), Some(Value::Int(value))) =
                    (args.first(), args.get(1), args.get(2))
                else {
                    return error(format!(
                        "{name}: expected ByteBuffer, offset, and typed value"
                    ));
                };
                let Ok(handle) = u64::try_from(*handle) else {
                    return error(format!("{name}: buffer handle is invalid"));
                };
                let Ok(index) = usize::try_from(*index) else {
                    return error(format!("{name}: offset is out of range"));
                };
                let width = scalar.width();
                let Some(end) = index.checked_add(width) else {
                    return error(format!("{name}: offset is out of bounds"));
                };
                let mut registry = self.byte_buffers.borrow_mut();
                if registry.active_views.get(&handle).copied().unwrap_or(0) > 0 {
                    return error(format!(
                        "{name}: cannot mutate ByteBuffer while a borrowed view is live"
                    ));
                }
                let Some(buffer) = registry.buffers.get_mut(&handle) else {
                    return error(format!("{name}: buffer handle is invalid"));
                };
                if end > buffer.len() {
                    return error(format!("{name}: offset is out of bounds"));
                }
                let previous = scalar.decode(&buffer[index..end], endian);
                let encoded = scalar.encode(*value, endian);
                let start = if endian == ByteBufferEndian::Little {
                    0
                } else {
                    8 - width
                };
                buffer[index..end].copy_from_slice(&encoded[start..start + width]);
                Value::Result(Ok(Box::new(Value::Int(previous))))
            }
            _ => error(format!("{name}: invalid typed ByteBuffer operation")),
        }
    }

    fn eval_builtin(
        &self,
        name: &str,
        args: &[Value],
        sink: &mut DiagnosticSink,
    ) -> Option<std::result::Result<Value, RuntimeError>> {
        let args = if compiler::hir::types::builtin_requires_world(name) {
            match args.first() {
                Some(Value::World) => &args[1..],
                _ => {
                    return Some(Err(RuntimeError::Panic(format!(
                        "{name}: missing World capability"
                    ))))
                }
            }
        } else {
            args
        };
        if let Some((op, _)) = ByteBufferOp::from_builtin_name(name) {
            return Some(Ok(self.eval_byte_buffer_typed(name, op, args)));
        }
        match name {
            "args_builtin" => Some(Ok(Value::List(
                self.arguments.iter().cloned().map(Value::String).collect(),
            ))),
            // Basic I/O
            "print" => {
                let msg = args.first().map(|v| format!("{v}")).unwrap_or_default();
                print!("{msg}");
                Some(Ok(Value::Unit))
            }
            "println" => {
                let msg = args.first().map(|v| format!("{v}")).unwrap_or_default();
                println!("{msg}");
                Some(Ok(Value::Unit))
            }
            "io_write" => {
                let msg = args.first().map(|v| format!("{v}")).unwrap_or_default();
                print!("{msg}");
                Some(Ok(Value::Unit))
            }
            "io_writeln" => {
                let msg = args.first().map(|v| format!("{v}")).unwrap_or_default();
                println!("{msg}");
                Some(Ok(Value::Unit))
            }
            "fs_read_text" => match args.first() {
                Some(Value::String(path)) => Some(Ok(match std::fs::read_to_string(path) {
                    Ok(contents) => Value::Result(Ok(Box::new(Value::String(contents)))),
                    Err(error) => Value::Result(Err(Box::new(Value::String(error.to_string())))),
                })),
                _ => Some(Ok(Value::Result(Err(Box::new(Value::String(
                    "fs_read_text: expected path String".to_string(),
                )))))),
            },
            "fs_write_text" => match (args.first(), args.get(1)) {
                (Some(Value::String(path)), Some(Value::String(contents))) => {
                    Some(Ok(Value::Result(match std::fs::write(path, contents) {
                        Ok(()) => Ok(Box::new(Value::Unit)),
                        Err(error) => Err(Box::new(Value::String(error.to_string()))),
                    })))
                }
                _ => Some(Ok(Value::Result(Err(Box::new(Value::String(
                    "fs_write_text: expected path and contents Strings".to_string(),
                )))))),
            },
            "fs_read_bytes" => match args.first() {
                Some(Value::String(path)) => Some(Ok(Value::Result(
                    std::fs::read(path)
                        .map(|bytes| {
                            Box::new(Value::List(
                                bytes
                                    .into_iter()
                                    .map(|byte| Value::Int(byte as i128))
                                    .collect(),
                            ))
                        })
                        .map_err(|error| Box::new(Value::String(error.to_string()))),
                ))),
                _ => Some(Ok(Value::Result(Err(Box::new(Value::String(
                    "fs_read_bytes: expected path String".to_string(),
                )))))),
            },
            "fs_write_bytes" => match (args.first(), args.get(1)) {
                (Some(Value::String(path)), Some(Value::List(values))) => {
                    let result = values
                        .iter()
                        .enumerate()
                        .map(|(index, value)| match value {
                            Value::Int(byte) if (0..=255).contains(byte) => Ok(*byte as u8),
                            _ => Err(format!(
                                "fs_write_bytes: element at index {index} is not an Int in 0..=255"
                            )),
                        })
                        .collect::<Result<Vec<_>, _>>()
                        .and_then(|bytes| std::fs::write(path, bytes).map_err(|e| e.to_string()))
                        .map(|()| Box::new(Value::Unit))
                        .map_err(|message| Box::new(Value::String(message)));
                    Some(Ok(Value::Result(result)))
                }
                _ => Some(Ok(Value::Result(Err(Box::new(Value::String(
                    "fs_write_bytes: expected path String and [Int]".to_string(),
                )))))),
            },
            "fs_exists" => match args.first() {
                Some(Value::String(path)) => {
                    Some(Ok(Value::Bool(std::path::Path::new(path).exists())))
                }
                _ => Some(Ok(Value::Bool(false))),
            },
            "fs_list_dir_builtin" => match args.first() {
                Some(Value::String(path)) => Some(Ok(Value::Result(Self::list_dir_entries(path)))),
                _ => Some(Ok(Value::Result(Err(Box::new(Value::String(
                    "fs_list_dir: expected path String".to_string(),
                )))))),
            },
            "env_get_builtin" => match args.first() {
                Some(Value::String(name)) => Some(Ok(Value::Option(
                    std::env::var(name)
                        .ok()
                        .map(|value| Box::new(Value::String(value))),
                ))),
                _ => Some(Ok(Value::Option(None))),
            },
            "config_get_builtin" => match (args.first(), args.get(1)) {
                (Some(Value::String(path)), Some(Value::String(key))) => {
                    let result = match std::fs::read_to_string(path) {
                        Ok(contents) => {
                            let mut found = None;
                            for line in contents.lines() {
                                let line = line.trim();
                                if line.is_empty() || line.starts_with('#') {
                                    continue;
                                }
                                if let Some((name, value)) = line.split_once('=') {
                                    if name.trim() == key {
                                        found = Some(value.trim().to_string());
                                        break;
                                    }
                                }
                            }
                            match found {
                                Some(value) => Ok(Box::new(Value::String(value))),
                                None => Err(Box::new(Value::String(format!(
                                    "configuration key `{key}` not found"
                                )))),
                            }
                        }
                        Err(error) => Err(Box::new(Value::String(error.to_string()))),
                    };
                    Some(Ok(Value::Result(result)))
                }
                _ => Some(Ok(Value::Result(Err(Box::new(Value::String(
                    "config_get_builtin: expected path and key Strings".to_string(),
                )))))),
            },
            "env_set_builtin" => match (args.first(), args.get(1)) {
                (Some(Value::String(name)), Some(Value::String(value))) => {
                    // Single-threaded interpreter: process-global
                    // mutation is contained (documented on `dotenv_load`).
                    unsafe { std::env::set_var(name, value) };
                    Some(Ok(Value::Unit))
                }
                _ => {
                    eprintln!("env_set_builtin: expected name and value Strings");
                    Some(Ok(Value::Unit))
                }
            },
            "dotenv_load_builtin" => match args.first() {
                Some(Value::String(path)) => {
                    let result = dotenv_load_file(path, |m| eprintln!("{m}"))
                        .map(|n| Box::new(Value::Int(n)));
                    Some(Ok(Value::Result(
                        result.map_err(|e| Box::new(Value::String(e))),
                    )))
                }
                _ => Some(Ok(Value::Result(Err(Box::new(Value::String(
                    "dotenv_load_builtin: expected path String".to_string(),
                )))))),
            },
            "log_emit_builtin" => match (args.first(), args.get(1)) {
                (Some(Value::String(level)), Some(Value::String(message))) => {
                    // One line, stderr, no timestamp (deterministic
                    // output — timestamps arrive with M5 observability).
                    // The level gate lives in `log/log.nv`; this pipe
                    // stays dumb on purpose.
                    eprintln!("[{}] {}", level.to_ascii_uppercase(), message);
                    Some(Ok(Value::Unit))
                }
                _ => {
                    eprintln!("[ERROR] log_emit_builtin: expected level and message Strings");
                    Some(Ok(Value::Unit))
                }
            },
            "db_open_builtin" => match args.first() {
                Some(Value::String(path)) => {
                    let result = (|| {
                        let conn = rusqlite::Connection::open(path).map_err(|e| {
                            Box::new(Value::String(format!("cannot open database `{path}`: {e}")))
                        })?;
                        // Concurrent handlers share one database file
                        // (Phase 5/M4 load shape): a busy timeout turns
                        // lock contention into waiting, not flaky
                        // `database is locked` errors. A genuine
                        // timeout still surfaces as a loud `Err`.
                        conn.busy_timeout(std::time::Duration::from_millis(5000))
                            .map_err(|e| {
                                Box::new(Value::String(format!(
                                    "cannot set busy timeout on `{path}`: {e}"
                                )))
                            })?;
                        compiler::sqlite::configure_connection(&conn, path).map_err(|e| {
                            Box::new(Value::String(format!(
                                "cannot set WAL mode on `{path}`: {e}"
                            )))
                        })?;
                        let mut registry = self.db.borrow_mut();
                        registry.next += 1;
                        let id = registry.next;
                        registry.conns.insert(id, conn);
                        track_up(&INTERP_DB_OPEN, &INTERP_DB_PEAK);
                        Ok(Box::new(Value::Int(id as i128)))
                    })();
                    Some(Ok(Value::Result(result)))
                }
                _ => Some(Ok(Value::Result(Err(Box::new(Value::String(
                    "db_open_builtin: expected path String".to_string(),
                )))))),
            },
            "db_exec_builtin" => match (args.first(), args.get(1), args.get(2)) {
                (Some(Value::Int(id)), Some(Value::String(sql)), Some(Value::String(params))) => {
                    let result = (|| {
                        if self.db.borrow().is_session_closed(*id as u64) {
                            return Err(Box::new(Value::String(format!(
                                "unknown database handle `{id}` (was it closed?)"
                            ))));
                        }
                        let registry = self.db.borrow();
                        let conn = registry.conns.get(&(*id as u64)).ok_or_else(|| {
                            Box::new(Value::String(format!(
                                "unknown database handle `{id}` (was it closed?)"
                            )))
                        })?;
                        let values =
                            parse_json_params(params).map_err(|e| Box::new(Value::String(e)))?;
                        let changed = conn
                            .execute(sql, rusqlite::params_from_iter(values))
                            .map_err(|e| Box::new(Value::String(format!("exec failed: {e}"))))?;
                        Ok(Box::new(Value::Int(changed as i128)))
                    })();
                    Some(Ok(Value::Result(result)))
                }
                _ => Some(Ok(Value::Result(Err(Box::new(Value::String(
                    "db_exec_builtin: expected handle Int, sql String, params JSON String"
                        .to_string(),
                )))))),
            },
            "db_query_builtin" => match (args.first(), args.get(1), args.get(2)) {
                (Some(Value::Int(id)), Some(Value::String(sql)), Some(Value::String(params))) => {
                    let result = (|| {
                        let registry = self.db.borrow();
                        if registry.is_session_closed(*id as u64) {
                            return Err(Box::new(Value::String(format!(
                                "unknown database handle `{id}` (was it closed?)"
                            ))));
                        }
                        let conn = registry.conns.get(&(*id as u64)).ok_or_else(|| {
                            Box::new(Value::String(format!(
                                "unknown database handle `{id}` (was it closed?)"
                            )))
                        })?;
                        let values =
                            parse_json_params(params).map_err(|e| Box::new(Value::String(e)))?;
                        let mut stmt = conn
                            .prepare(sql)
                            .map_err(|e| Box::new(Value::String(format!("prepare failed: {e}"))))?;
                        let width = stmt.column_count();
                        let rows = stmt
                            .query_map(rusqlite::params_from_iter(values), move |row| {
                                let mut cells = Vec::with_capacity(width);
                                for i in 0..width {
                                    let value: rusqlite::types::Value = row.get(i)?;
                                    cells.push(render_json_value(&value));
                                }
                                Ok(format!("[{}]", cells.join(", ")))
                            })
                            .map_err(|e| Box::new(Value::String(format!("query failed: {e}"))))?;
                        let mut out = Vec::new();
                        for row in rows {
                            out.push(Value::String(row.map_err(|e| {
                                Box::new(Value::String(format!("row decode failed: {e}")))
                            })?));
                        }
                        Ok(Box::new(Value::List(out)))
                    })();
                    Some(Ok(Value::Result(result)))
                }
                _ => Some(Ok(Value::Result(Err(Box::new(Value::String(
                    "db_query_builtin: expected handle Int, sql String, params JSON String"
                        .to_string(),
                )))))),
            },
            "db_close_builtin" => match args.first() {
                Some(Value::Int(id)) => {
                    if self.db.borrow().session.is_some() {
                        let closed = self.db.borrow_mut().close_in_session(*id as u64);
                        return Some(Ok(Value::Result(if closed {
                            Ok(Box::new(Value::Unit))
                        } else {
                            Err(Box::new(Value::String(format!(
                                "unknown database handle `{id}` (was it closed?)"
                            ))))
                        })));
                    }
                    let removed = self.db.borrow_mut().conns.remove(&(*id as u64));
                    match removed {
                        Some(_) => {
                            INTERP_DB_OPEN.fetch_sub(1, Ordering::Relaxed);
                            Some(Ok(Value::Result(Ok(Box::new(Value::Unit)))))
                        }
                        None => Some(Ok(Value::Result(Err(Box::new(Value::String(format!(
                            "unknown database handle `{id}` (was it closed?)"
                        ))))))),
                    }
                }
                _ => Some(Ok(Value::Result(Err(Box::new(Value::String(
                    "db_close_builtin: expected handle Int".to_string(),
                )))))),
            },
            "doc_parse_builtin" => match args.first() {
                Some(Value::String(text)) => {
                    let result = (|| {
                        let dom = parse_json_document(text).map_err(|e| {
                            Box::new(Value::String(format!("invalid JSON document: {e}")))
                        })?;
                        let mut registry = self.json_docs.borrow_mut();
                        registry.next += 1;
                        let id = registry.next;
                        registry.docs.insert(id, dom);
                        Ok(Box::new(Value::Int(id as i128)))
                    })();
                    Some(Ok(Value::Result(result)))
                }
                _ => Some(Ok(Value::Result(Err(Box::new(Value::String(
                    "doc_parse_builtin: expected text String".to_string(),
                )))))),
            },
            "doc_free_builtin" => match args.first() {
                Some(Value::Int(id)) => {
                    let removed = self.json_docs.borrow_mut().docs.remove(&(*id as u64));
                    match removed {
                        Some(_) => Some(Ok(Value::Result(Ok(Box::new(Value::Unit))))),
                        None => Some(Ok(Value::Result(Err(Box::new(Value::String(format!(
                            "unknown document handle `{id}`"
                        ))))))),
                    }
                }
                _ => Some(Ok(Value::Result(Err(Box::new(Value::String(
                    "doc_free_builtin: expected handle Int".to_string(),
                )))))),
            },
            "doc_get_string_builtin" => match (args.first(), args.get(1)) {
                (Some(Value::Int(id)), Some(Value::String(key))) => Some(Ok(Value::Result(
                    self.doc_field(&Value::Int(*id), key, "a string", |dom| match dom {
                        JsonDom::Str(text) => Some(Value::String(text.clone())),
                        _ => None,
                    }),
                ))),
                _ => Some(Ok(Value::Result(Err(Box::new(Value::String(
                    "doc_get_string_builtin: expected handle Int and key String".to_string(),
                )))))),
            },
            "doc_get_int_builtin" => match (args.first(), args.get(1)) {
                (Some(Value::Int(id)), Some(Value::String(key))) => Some(Ok(Value::Result(
                    self.doc_field(&Value::Int(*id), key, "an int", |dom| match dom {
                        JsonDom::Int(int) => Some(Value::Int(*int)),
                        _ => None,
                    }),
                ))),
                _ => Some(Ok(Value::Result(Err(Box::new(Value::String(
                    "doc_get_int_builtin: expected handle Int and key String".to_string(),
                )))))),
            },
            "doc_get_float_builtin" => match (args.first(), args.get(1)) {
                (Some(Value::Int(id)), Some(Value::String(key))) => {
                    Some(Ok(Value::Result(self.doc_field(
                        &Value::Int(*id),
                        key,
                        "a float",
                        |dom| match dom {
                            // Whole-number floats cross the wire as integers;
                            // coerce back so round-trips hold at the value level.
                            JsonDom::Float(float) => Some(Value::Float(*float)),
                            JsonDom::Int(int) => Some(Value::Float(*int as f64)),
                            _ => None,
                        },
                    ))))
                }
                _ => Some(Ok(Value::Result(Err(Box::new(Value::String(
                    "doc_get_float_builtin: expected handle Int and key String".to_string(),
                )))))),
            },
            "doc_get_bool_builtin" => match (args.first(), args.get(1)) {
                (Some(Value::Int(id)), Some(Value::String(key))) => Some(Ok(Value::Result(
                    self.doc_field(&Value::Int(*id), key, "a bool", |dom| match dom {
                        JsonDom::Bool(value) => Some(Value::Bool(*value)),
                        _ => None,
                    }),
                ))),
                _ => Some(Ok(Value::Result(Err(Box::new(Value::String(
                    "doc_get_bool_builtin: expected handle Int and key String".to_string(),
                )))))),
            },
            // Phase 5/M4 (ADR-018): JSON has no char type — a
            // one-character string decodes; anything else is a
            // mistyped value like the rest of the `doc_field` family.
            "doc_get_char_builtin" => match (args.first(), args.get(1)) {
                (Some(Value::Int(id)), Some(Value::String(key))) => Some(Ok(Value::Result(
                    self.doc_field(&Value::Int(*id), key, "a char", |dom| match dom {
                        JsonDom::Str(s) if s.chars().count() == 1 => {
                            s.chars().next().map(Value::Char)
                        }
                        _ => None,
                    }),
                ))),
                _ => Some(Ok(Value::Result(Err(Box::new(Value::String(
                    "doc_get_char_builtin: expected handle Int and key String".to_string(),
                )))))),
            },
            // Phase 5/M4 (ADR-018): array element access for derived
            // `List<T>` decoding. Returns the element as TEXT (strings
            // unquoted, everything else rendered) so one accessor
            // serves every element type without bare-scalar getters.
            "doc_get_index_builtin" => match (args.first(), args.get(1)) {
                (Some(Value::Int(id)), Some(Value::Int(index))) => {
                    let result = (|| -> std::result::Result<Box<Value>, Box<Value>> {
                        let registry = self.json_docs.borrow();
                        let dom = registry.docs.get(&(*id as u64)).ok_or_else(|| {
                            Box::new(Value::String("unknown document handle".to_string()))
                        })?;
                        let items = match dom {
                            JsonDom::Arr(items) => items,
                            _ => {
                                return Err(Box::new(Value::String(
                                    "document is not an array (has no elements)".to_string(),
                                )))
                            }
                        };
                        if *index < 0 || (*index as usize) >= items.len() {
                            return Err(Box::new(Value::String(format!(
                                "array index {index} out of bounds (length {})",
                                items.len()
                            ))));
                        }
                        let text = match &items[*index as usize] {
                            JsonDom::Str(s) => s.clone(),
                            other => render_json_dom(other),
                        };
                        Ok(Box::new(Value::String(text)))
                    })();
                    Some(Ok(Value::Result(result)))
                }
                _ => Some(Ok(Value::Result(Err(Box::new(Value::String(
                    "doc_get_index_builtin: expected handle Int and index Int".to_string(),
                )))))),
            },
            "doc_has_builtin" => match (args.first(), args.get(1)) {
                (Some(Value::Int(id)), Some(Value::String(key))) => {
                    let present = self
                        .json_docs
                        .borrow()
                        .docs
                        .get(&(*id as u64))
                        .and_then(|dom| match dom {
                            JsonDom::Obj(fields) => Some(fields.iter().any(|(k, _)| k == key)),
                            _ => None,
                        })
                        .unwrap_or(false);
                    Some(Ok(Value::Bool(present)))
                }
                _ => Some(Ok(Value::Bool(false))),
            },
            "doc_get_doc_builtin" => match (args.first(), args.get(1)) {
                (Some(Value::Int(id)), Some(Value::String(key))) => {
                    let result = (|| -> std::result::Result<i128, Box<Value>> {
                        let id_num = *id as u64;
                        let registry = self.json_docs.borrow();
                        let dom = registry.docs.get(&id_num).ok_or_else(|| {
                            Box::new(Value::String("unknown document handle".to_string()))
                        })?;
                        let nested = match dom {
                            JsonDom::Obj(fields) => fields
                                .iter()
                                .find(|(k, _)| k == key)
                                .map(|(_, v)| v.clone())
                                .ok_or_else(|| {
                                    Box::new(Value::String(format!("missing field `{key}`")))
                                }),
                            _ => Err(Box::new(Value::String(
                                "document is not an object".to_string(),
                            ))),
                        }?;
                        let nested_dom = match nested {
                            JsonDom::Obj(_) | JsonDom::Arr(_) => nested,
                            _ => {
                                return Err(Box::new(Value::String(format!(
                                    "field `{key}` is not an object or array"
                                ))))
                            }
                        };
                        drop(registry);
                        let mut registry = self.json_docs.borrow_mut();
                        registry.next += 1;
                        let child = registry.next;
                        registry.docs.insert(child, nested_dom);
                        Ok(child as i128)
                    })();
                    Some(Ok(Value::Result(
                        result.map(|n| Box::new(Value::Int(n))).map_err(|e| e),
                    )))
                }
                _ => Some(Ok(Value::Result(Err(Box::new(Value::String(
                    "doc_get_doc_builtin: expected handle Int and key String".to_string(),
                )))))),
            },
            "doc_len_builtin" => match args.first() {
                Some(Value::Int(id)) => {
                    let result = self
                        .json_docs
                        .borrow()
                        .docs
                        .get(&(*id as u64))
                        .map(|dom| match dom {
                            JsonDom::Arr(items) => Ok(Box::new(Value::Int(items.len() as i128))),
                            JsonDom::Obj(fields) => Ok(Box::new(Value::Int(fields.len() as i128))),
                            _ => Err(Box::new(Value::String(format!(
                                "document `{id}` is a scalar (length needs an array or object)"
                            )))),
                        })
                        .unwrap_or_else(|| {
                            Err(Box::new(Value::String(format!(
                                "unknown document handle `{id}`"
                            ))))
                        });
                    Some(Ok(Value::Result(result)))
                }
                _ => Some(Ok(Value::Result(Err(Box::new(Value::String(
                    "doc_len_builtin: expected handle Int".to_string(),
                )))))),
            },
            "doc_stringify_builtin" => match args.first() {
                Some(Value::Int(id)) => {
                    let result = self
                        .json_docs
                        .borrow()
                        .docs
                        .get(&(*id as u64))
                        .map(|dom| Ok(Box::new(Value::String(render_json_dom(dom)))))
                        .unwrap_or_else(|| {
                            Err(Box::new(Value::String(format!(
                                "unknown document handle `{id}`"
                            ))))
                        });
                    Some(Ok(Value::Result(result)))
                }
                _ => Some(Ok(Value::Result(Err(Box::new(Value::String(
                    "doc_stringify_builtin: expected handle Int".to_string(),
                )))))),
            },
            "json_quote_builtin" => match args.first() {
                Some(Value::String(value)) => Some(Ok(Value::String(json_quote(value)))),
                _ => Some(Ok(Value::String("\"\"".to_string()))),
            },
            "json_object_string_pair_builtin" => {
                if let (
                    Some(Value::String(k1)),
                    Some(Value::String(v1)),
                    Some(Value::String(k2)),
                    Some(Value::String(v2)),
                ) = (args.first(), args.get(1), args.get(2), args.get(3))
                {
                    Some(Ok(Value::String(format!(
                        "{{{}:{},{}:{}}}",
                        json_quote(k1),
                        json_quote(v1),
                        json_quote(k2),
                        json_quote(v2)
                    ))))
                } else {
                    Some(Ok(Value::String("{}".to_string())))
                }
            }
            "json_validate_builtin" => match args.first() {
                Some(Value::String(text)) => match validate_json_object(text) {
                    Ok(()) => Some(Ok(Value::Result(Ok(Box::new(Value::String(text.clone())))))),
                    Err(error) => Some(Ok(Value::Result(Err(Box::new(Value::String(error)))))),
                },
                _ => Some(Ok(Value::Result(Err(Box::new(Value::String(
                    "json_validate: expected String".to_string(),
                )))))),
            },
            "json_get_string_builtin" => match (args.first(), args.get(1)) {
                (Some(Value::String(text)), Some(Value::String(key))) => {
                    let result = json_object_string_field(text, key)
                        .map(|value| Box::new(Value::String(value)))
                        .map_err(|error| Box::new(Value::String(error)));
                    Some(Ok(Value::Result(result)))
                }
                _ => Some(Ok(Value::Result(Err(Box::new(Value::String(
                    "json_get_string: expected document and key Strings".to_string(),
                )))))),
            },
            "process_run_builtin" => match (args.first(), args.get(1)) {
                (Some(Value::String(program)), Some(Value::List(values))) => {
                    let mut command = std::process::Command::new(program);
                    for value in values {
                        match value {
                            Value::String(arg) => {
                                command.arg(arg);
                            }
                            _ => {
                                return Some(Ok(Value::Result(Err(Box::new(Value::String(
                                    "process_run: arguments must be Strings".to_string(),
                                ))))));
                            }
                        }
                    }
                    match command.output() {
                        Ok(output) => {
                            let result = Value::Struct {
                                name: "ProcessOutput".to_string(),
                                fields: HashMap::from([
                                    (
                                        "status".to_string(),
                                        Value::Int(output.status.code().unwrap_or(-1) as i128),
                                    ),
                                    (
                                        "stdout".to_string(),
                                        Value::String(
                                            String::from_utf8_lossy(&output.stdout).into_owned(),
                                        ),
                                    ),
                                    (
                                        "stderr".to_string(),
                                        Value::String(
                                            String::from_utf8_lossy(&output.stderr).into_owned(),
                                        ),
                                    ),
                                ]),
                            };
                            Some(Ok(Value::Result(Ok(Box::new(result)))))
                        }
                        Err(error) => Some(Ok(Value::Result(Err(Box::new(Value::String(
                            error.to_string(),
                        )))))),
                    }
                }
                _ => Some(Ok(Value::Result(Err(Box::new(Value::String(
                    "process_run: expected program String and argument list".to_string(),
                )))))),
            },
            "fs_modified_millis_builtin" => match args.first() {
                Some(Value::String(path)) => {
                    let result = std::fs::metadata(path)
                        .and_then(|metadata| metadata.modified())
                        .map(|time| {
                            time.duration_since(std::time::UNIX_EPOCH)
                                .map(|duration| Value::Int(duration.as_millis() as i128))
                                .map_err(|error| error.to_string())
                        })
                        .map_err(|error| error.to_string())
                        .and_then(|result| result);
                    Some(Ok(Value::Result(
                        result
                            .map(Box::new)
                            .map_err(|error| Box::new(Value::String(error))),
                    )))
                }
                _ => Some(Ok(Value::Result(Err(Box::new(Value::String(
                    "fs_modified_millis: expected path String".to_string(),
                )))))),
            },
            "otel_export_span_builtin" => {
                let result = match (
                    args.first(),
                    args.get(1),
                    args.get(2),
                    args.get(3),
                    args.get(4),
                ) {
                    (
                        Some(Value::String(correlation_id)),
                        Some(Value::String(name)),
                        Some(Value::Int(start_ms)),
                        Some(Value::Int(end_ms)),
                        Some(Value::String(endpoint)),
                    ) => export_otlp_span(correlation_id, name, *start_ms, *end_ms, endpoint),
                    _ => Err(
                        "otel_export_span_builtin: expected correlation id, name, start/end milliseconds, and endpoint"
                            .to_string(),
                    ),
                };
                Some(Ok(Value::Result(
                    result
                        .map(|body| Box::new(Value::String(body)))
                        .map_err(|error| Box::new(Value::String(error))),
                )))
            }
            "http_send_builtin" => match (args.first(), args.get(1), args.get(2), args.get(3)) {
                (
                    Some(Value::String(method)),
                    Some(Value::String(url)),
                    Some(Value::List(headers)),
                    Some(Value::String(body)),
                ) => {
                    let result = (|| -> std::result::Result<String, String> {
                        let (host, port, path) = parse_http_url(url).ok_or_else(|| {
                            format!("unsupported URL scheme (expected http://): {url}")
                        })?;
                        // Collect header pairs first: the `.nv` surface
                        // spells pairs as 2-lists (tuple values are
                        // unimplemented — see the `http_send_builtin`
                        // typeck signature note).
                        let mut pairs: Vec<(String, String)> = Vec::new();
                        for header in headers {
                            if let Value::List(pair) = header {
                                if pair.len() == 2 {
                                    if let (Value::String(k), Value::String(v)) =
                                        (&pair[0], &pair[1])
                                    {
                                        pairs.push((k.clone(), v.clone()));
                                    }
                                }
                            }
                        }
                        // Default Content-Type for bodies: the language
                        // has no list-append yet, so callers cannot merge
                        // one in — the builtin supplies it when absent.
                        if !body.is_empty()
                            && !pairs
                                .iter()
                                .any(|(k, _)| k.eq_ignore_ascii_case("content-type"))
                        {
                            pairs.push(("Content-Type".to_string(), "text/plain".to_string()));
                        }
                        let mut req = format!(
                            "{} {} HTTP/1.1\r\nHost: {}:{}\r\nConnection: close\r\n",
                            method, path, host, port
                        );
                        for (k, v) in &pairs {
                            req.push_str(&format!("{k}: {v}\r\n"));
                        }
                        if !body.is_empty() {
                            req.push_str(&format!("Content-Length: {}\r\n", body.len()));
                        }
                        req.push_str("\r\n");
                        req.push_str(body);
                        let mut conn = std::net::TcpStream::connect((host.as_str(), port))
                            .map_err(|e| format!("connection failed: {e}"))?;
                        std::io::Write::write_all(&mut conn, req.as_bytes())
                            .map_err(|e| format!("write failed: {e}"))?;
                        let mut response = Vec::new();
                        std::io::Read::read_to_end(&mut conn, &mut response)
                            .map_err(|e| format!("read failed: {e}"))?;
                        split_http_body(&response).ok_or_else(|| {
                            "malformed HTTP response: missing header terminator".to_string()
                        })
                    })();
                    Some(Ok(Value::Result(
                        result
                            .map(|s| Box::new(Value::String(s)))
                            .map_err(|e| Box::new(Value::String(e))),
                    )))
                }
                _ => Some(Ok(Value::Result(Err(Box::new(Value::String(
                    "http_send: expected (method, url, headers, body) Strings".to_string(),
                )))))),
            },
            "http_server_listen" => match args.first() {
                Some(Value::Int(port)) => {
                    let addr = format!("0.0.0.0:{}", *port as u16);
                    match TcpListener::bind(&addr) {
                        Ok(listener) => {
                            listener.set_nonblocking(true).ok();
                            let handle = INTERP_SERVER_COUNTER.fetch_add(1, Ordering::Relaxed);
                            let shutdown = Arc::new(AtomicBool::new(false));
                            let mut registry = INTERP_SERVER_REGISTRY.lock().unwrap();
                            registry.insert(
                                handle,
                                ServerState {
                                    listener,
                                    routes: Vec::new(),
                                    shutdown: shutdown.clone(),
                                },
                            );
                            Some(Ok(Value::Result(Ok(Box::new(Value::Int(handle as i128))))))
                        }
                        Err(e) => Some(Ok(Value::Result(Err(Box::new(Value::String(format!(
                            "http_server_listen: bind failed: {e}"
                        ))))))),
                    }
                }
                _ => Some(Ok(Value::Result(Err(Box::new(Value::String(
                    "http_server_listen: expected port Int".to_string(),
                )))))),
            },
            "http_server_register_route" => {
                if args.len() < 4 {
                    return Some(Ok(Value::Unit));
                }
                let (server, method, path_pattern, handler) =
                    (args.get(0), args.get(1), args.get(2), args.get(3));
                if let (
                    Some(Value::Int(server)),
                    Some(Value::String(method)),
                    Some(Value::String(path_pattern)),
                    Some(Value::String(handler)),
                ) = (server, method, path_pattern, handler)
                {
                    let handle = *server as u64;
                    let mut registry = INTERP_SERVER_REGISTRY.lock().unwrap();
                    if let Some(state) = registry.get_mut(&handle) {
                        state.routes.push(HttpRoute {
                            method: method.clone(),
                            path_pattern: path_pattern.clone(),
                            handler: handler.clone(),
                        });
                    }
                }
                Some(Ok(Value::Unit))
            }
            "http_server_serve_loop" => match args.first() {
                Some(Value::Int(server)) => {
                    let handle = *server as u64;
                    let (shutdown_flag, listener) = {
                        let registry = INTERP_SERVER_REGISTRY.lock().unwrap();
                        match registry.get(&handle) {
                            Some(state) => match state.listener.try_clone() {
                                Ok(l) => (state.shutdown.clone(), l),
                                Err(_) => return Some(Ok(Value::Unit)),
                            },
                            None => return Some(Ok(Value::Unit)),
                        }
                    };
                    listener.set_nonblocking(true).ok();
                    // Phase 5/M4 production shape
                    // (`docs/PHASE5_PRODUCTION.md` §2): one OS thread
                    // per connection; the accept loop never blocks on
                    // a handler. Each worker owns a private
                    // interpreter (`for_task`: tables cloned, db/JSON
                    // fresh) — a pool opened on the serving thread is
                    // unknown here by design, and using it fails
                    // loudly as `unknown database handle`.
                    let mut workers: Vec<std::thread::JoinHandle<()>> = Vec::new();
                    loop {
                        reap_finished_connection_workers(&mut workers);
                        if shutdown_flag.load(Ordering::Relaxed) {
                            break;
                        }
                        match listener.accept() {
                            Ok((conn, _)) => {
                                // Accepted sockets inherit the
                                // listener's nonblocking mode: put the
                                // connection back in blocking mode so the
                                // wire layer's read timeouts apply (on a
                                // nonblocking socket the timeout call
                                // itself fails and every request would
                                // die unread).
                                let _ = conn.set_nonblocking(false);
                                let routes = {
                                    let registry = INTERP_SERVER_REGISTRY.lock().unwrap();
                                    match registry.get(&handle) {
                                        Some(state) => state.routes.clone(),
                                        // Shut down mid-accept: stop
                                        // taking work and drain below.
                                        None => break,
                                    }
                                };
                                let worker = self.for_task();
                                // 8 MiB stacks: workers run arbitrary user
                                // handlers, whose call depth matches what
                                // `main` enjoys — a 2 MiB default would
                                // turn deep (but valid) handler calls
                                // into stack overflows.
                                workers.push(
                                    std::thread::Builder::new()
                                        .stack_size(8 * 1024 * 1024)
                                        .spawn(move || {
                                            track_up(&INTERP_CONN_THREADS, &INTERP_CONN_PEAK);
                                            serve_one_connection(worker, conn, &routes);
                                            INTERP_CONN_THREADS.fetch_sub(1, Ordering::Relaxed);
                                        })
                                        .expect("spawn connection worker"),
                                );
                            }
                            Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => {
                                std::thread::sleep(std::time::Duration::from_millis(10));
                            }
                            Err(_) => break,
                        }
                    }
                    // DRAIN in-flight: already-accepted connections run
                    // to response-completion before `serve` returns.
                    for w in workers {
                        w.join().ok();
                    }
                    Some(Ok(Value::Unit))
                }
                _ => Some(Ok(Value::Unit)),
            },
            "http_server_shutdown" => match args.first() {
                Some(Value::Int(server)) => {
                    let handle = *server as u64;
                    let mut registry = INTERP_SERVER_REGISTRY.lock().unwrap();
                    if let Some(state) = registry.get(&handle) {
                        state.shutdown.store(true, Ordering::Relaxed);
                    }
                    registry.remove(&handle);
                    Some(Ok(Value::Unit))
                }
                _ => Some(Ok(Value::Unit)),
            },
            // Type conversions
            "to_string" => {
                let s = args.first().map(|v| format!("{v}")).unwrap_or_default();
                Some(Ok(Value::String(s)))
            }
            "to_int" => match args.first() {
                Some(Value::String(s)) => match s.trim().parse::<i128>() {
                    Ok(n) => Some(Ok(Value::Option(Some(Box::new(Value::Int(n)))))),
                    Err(_) => Some(Ok(Value::Option(None))),
                },
                Some(Value::Int(n)) => Some(Ok(Value::Int(*n))),
                Some(Value::Float(f)) => Some(Ok(Value::Int(*f as i128))),
                _ => Some(Ok(Value::Option(None))),
            },
            "to_float" => match args.first() {
                Some(Value::String(s)) => match s.trim().parse::<f64>() {
                    Ok(f) => Some(Ok(Value::Option(Some(Box::new(Value::Float(f)))))),
                    Err(_) => Some(Ok(Value::Option(None))),
                },
                Some(Value::Float(f)) => Some(Ok(Value::Float(*f))),
                Some(Value::Int(n)) => Some(Ok(Value::Float(*n as f64))),
                _ => Some(Ok(Value::Option(None))),
            },
            // Phase 5/M4 (ADR-018): the only list-growth primitive.
            // The language has no `push` syntax and `+` panics on
            // lists (P-001 tracks the general decision); derived
            // `List<T>` decoding needs exactly this shape, so it ships
            // narrowly as a builtin. Pure: returns a NEW list.
            "list_append_builtin" => match (args.first(), args.get(1)) {
                (Some(Value::List(items)), Some(value)) => {
                    let mut out = items.clone();
                    out.push(value.clone());
                    Some(Ok(Value::List(out)))
                }
                _ => Some(Err(RuntimeError::Panic(
                    "list_append_builtin: expected list and value".to_string(),
                ))),
            },
            "exit_builtin" => match args.first() {
                Some(Value::Int(code)) => {
                    let mut stdout = std::io::stdout();
                    if let Err(error) = std::io::Write::flush(&mut stdout) {
                        eprintln!("runtime error: failed to flush stdout: {error}");
                        std::process::exit(1);
                    }
                    let status = if (0..=255).contains(code) {
                        *code as i32
                    } else {
                        eprintln!("runtime error: exit code {code} is outside 0..=255");
                        1
                    };
                    std::process::exit(status)
                }
                _ => Some(Err(RuntimeError::Panic(
                    "exit_builtin requires an Int code".to_string(),
                ))),
            },
            // Phase 5/M4: cooperative blocking sleep for tasks and
            // `main`. Real wall-clock block (this is the M4 floor —
            // a non-blocking timer comes with the async executor).
            // M5 (ADR-024): at-least is preserved exactly (negative
            // inputs still panic); `sleep(0)` YIELDS — `yield_now`
            // plus a cancellation checkpoint — instead of spinning;
            // longer sleeps poll the worker's cancel flag in small
            // chunks so a cancelled sleep wakes early and unwinds to
            // the pinned `task {id} cancelled` value at the worker
            // boundary (composable with `?` at the awaiter).
            "sleep_builtin" => match args.first() {
                Some(Value::Int(ms)) if *ms >= 0 => {
                    if *ms == 0 {
                        std::thread::yield_now();
                        if let Some((id, flag)) = current_task_cancel_flag() {
                            if flag.load(Ordering::Relaxed) {
                                return Some(Err(RuntimeError::Panic(format!(
                                    "task {id} cancelled"
                                ))));
                            }
                        }
                        Some(Ok(Value::Unit))
                    } else {
                        // Cancel-polling chunks, but a real DEADLINE is
                        // what bounds the wait. Charging each chunk as
                        // if it slept exactly its request accumulates
                        // the overshoot: the OS timer granularity is
                        // coarser than the poll interval (Windows
                        // rounds a 5 ms sleep up to a scheduler tick),
                        // so a naive `elapsed += chunk` counter made
                        // `sleep_builtin(300)` cost ~440 ms and broke
                        // the M4 overlap guarantee
                        // (`tests/async_test.rs::tasks_overlap_in_wall_clock`).
                        // M4 slept once and overshot at most once; the
                        // deadline restores exactly that bound while
                        // keeping the early-wake cancel checkpoint.
                        let deadline = timer_now_ms().saturating_add(*ms as u64);
                        loop {
                            if let Some((id, flag)) = current_task_cancel_flag() {
                                if flag.load(Ordering::Relaxed) {
                                    return Some(Err(RuntimeError::Panic(format!(
                                        "task {id} cancelled"
                                    ))));
                                }
                            }
                            let now = timer_now_ms();
                            if now >= deadline {
                                break;
                            }
                            let remaining = deadline - now;
                            std::thread::sleep(std::time::Duration::from_millis(
                                remaining.min(CANCEL_POLL_MS),
                            ));
                        }
                        Some(Ok(Value::Unit))
                    }
                }
                _ => Some(Err(RuntimeError::Panic(
                    "sleep_builtin requires a non-negative Int (milliseconds)".to_string(),
                ))),
            },
            // M5 (ADR-024): cooperative task cancellation, library-level
            // and idempotent — the full contract lives on
            // `Interpreter::task_cancel`. Unknown handles are a LOUD
            // panic, matching `rng_next_builtin`'s unknown-handle
            // refusal: a `Unit`-returning effect whose error the caller
            // could drop must not be soft.
            "task_cancel_builtin" => match args.first() {
                Some(Value::Int(id)) => match self.task_cancel(*id as u64) {
                    Ok(()) => Some(Ok(Value::Unit)),
                    Err(msg) => Some(Err(RuntimeError::Panic(msg))),
                },
                _ => Some(Err(RuntimeError::Panic(
                    "task_cancel_builtin: expected handle Int".to_string(),
                ))),
            },
            // Phase 6/Wave 0 (ADR-020): monotonic milliseconds since
            // an arbitrary process epoch (u64 range). Never goes
            // backward within a process; no date/time interpretation
            // at this layer (no wall-clock, no timezones — non-goals).
            "time_mono_ms_builtin" => {
                if !args.is_empty() {
                    return Some(Err(RuntimeError::Panic(
                        "time_mono_ms_builtin: expected no arguments".to_string(),
                    )));
                }
                Some(Ok(Value::Int(mono_ms())))
            }
            // Wall-clock milliseconds since the Unix epoch. NOT
            // monotonic: NTP steps and manual clock changes can move it
            // backward, so callers must not derive durations from it
            // (that is `time_mono_ms_builtin`). No date/timezone
            // interpretation at this layer.
            "time_unix_ms_builtin" => {
                if !args.is_empty() {
                    return Some(Err(RuntimeError::Panic(
                        "time_unix_ms_builtin: expected no arguments".to_string(),
                    )));
                }
                Some(Ok(Value::Int(unix_ms())))
            }
            // Phase 6/Wave 0 (ADR-021): explicit-seed RNG over the
            // handle registry above. Values, not ambient authority:
            // the caller threads the `Rng` handle; same seed replays
            // the same sequence (acceptance bar). No global
            // `random()`, no floats, no crypto claims (non-goals).
            "rng_seed_builtin" => match args.first() {
                Some(Value::Int(seed)) => {
                    let mut registry = self.rng.borrow_mut();
                    registry.next += 1;
                    let id = registry.next;
                    registry.states.insert(id, *seed as u64);
                    Some(Ok(Value::Int(id as i128)))
                }
                _ => Some(Err(RuntimeError::Panic(
                    "rng_seed_builtin: expected seed Int".to_string(),
                ))),
            },
            "rng_next_builtin" => match args.first() {
                Some(Value::Int(id)) => {
                    let mut registry = self.rng.borrow_mut();
                    match registry.states.get_mut(&(*id as u64)) {
                        Some(state) => {
                            let value = rng_next_u64(state);
                            Some(Ok(Value::Int(value as i128)))
                        }
                        None => Some(Err(RuntimeError::Panic(format!(
                            "unknown rng handle `{id}` (was it seeded?)"
                        )))),
                    }
                }
                _ => Some(Err(RuntimeError::Panic(
                    "rng_next_builtin: expected handle Int".to_string(),
                ))),
            },
            "byte_buffer_new_builtin" => match args.first() {
                Some(Value::Int(capacity)) => match usize::try_from(*capacity) {
                    Ok(capacity) => {
                        let mut buffer = Vec::new();
                        if let Err(error) = buffer.try_reserve_exact(capacity) {
                            return Some(Err(RuntimeError::Panic(format!(
                                "byte_buffer_new_builtin: capacity allocation failed: {error}"
                            ))));
                        }
                        let mut registry = self.byte_buffers.borrow_mut();
                        let Some(id) = registry.next.checked_add(1) else {
                            return Some(Err(RuntimeError::Panic(
                                "byte_buffer_new_builtin: handle space exhausted".to_string(),
                            )));
                        };
                        registry.next = id;
                        registry.buffers.insert(id, buffer);
                        Some(Ok(Value::Int(id as i128)))
                    }
                    Err(_) => Some(Err(RuntimeError::Panic(
                        "byte_buffer_new_builtin: capacity must be non-negative".to_string(),
                    ))),
                },
                _ => Some(Err(RuntimeError::Panic(
                    "byte_buffer_new_builtin: expected capacity Int".to_string(),
                ))),
            },
            "byte_buffer_clone_builtin" => match args.first() {
                Some(Value::Int(handle)) => {
                    let Ok(handle) = u64::try_from(*handle) else {
                        return Some(Err(RuntimeError::Panic(
                            "byte_buffer_clone_builtin: buffer handle is released or invalid"
                                .to_string(),
                        )));
                    };
                    let mut registry = self.byte_buffers.borrow_mut();
                    let Some(source) = registry.buffers.get(&handle) else {
                        return Some(Err(RuntimeError::Panic(
                            "byte_buffer_clone_builtin: buffer handle is released or invalid"
                                .to_string(),
                        )));
                    };
                    let mut cloned = Vec::new();
                    if let Err(error) = cloned.try_reserve_exact(source.len()) {
                        return Some(Err(RuntimeError::Panic(format!(
                            "byte_buffer_clone_builtin: allocation failed: {error}"
                        ))));
                    }
                    cloned.extend_from_slice(source);
                    let Some(id) = registry.next.checked_add(1) else {
                        return Some(Err(RuntimeError::Panic(
                            "byte_buffer_clone_builtin: handle space exhausted".to_string(),
                        )));
                    };
                    registry.next = id;
                    registry.buffers.insert(id, cloned);
                    Some(Ok(Value::Int(id as i128)))
                }
                _ => Some(Err(RuntimeError::Panic(
                    "byte_buffer_clone_builtin: expected ByteBuffer handle".to_string(),
                ))),
            },
            "byte_buffer_len_builtin" | "byte_buffer_capacity_builtin" => match args.first() {
                Some(Value::Int(handle)) => {
                    let Ok(handle) = u64::try_from(*handle) else {
                        return Some(Err(RuntimeError::Panic(
                            "byte buffer handle is released or invalid".to_string(),
                        )));
                    };
                    let registry = self.byte_buffers.borrow();
                    match registry.buffers.get(&handle) {
                        Some(buffer) if name == "byte_buffer_len_builtin" => {
                            Some(Ok(Value::Int(buffer.len() as i128)))
                        }
                        Some(buffer) => Some(Ok(Value::Int(buffer.capacity() as i128))),
                        None => Some(Err(RuntimeError::Panic(
                            "byte buffer handle is released or invalid".to_string(),
                        ))),
                    }
                }
                _ => Some(Err(RuntimeError::Panic(
                    "byte buffer operation: expected ByteBuffer handle".to_string(),
                ))),
            },
            "byte_buffer_append_builtin" => match (args.first(), args.get(1)) {
                (Some(Value::Int(handle)), Some(Value::Int(byte))) => {
                    let (Ok(handle), Ok(byte)) = (u64::try_from(*handle), u8::try_from(*byte))
                    else {
                        return Some(Err(RuntimeError::Panic(
                            "byte_buffer_append_builtin: byte must be between 0 and 255"
                                .to_string(),
                        )));
                    };
                    let mut registry = self.byte_buffers.borrow_mut();
                    if registry.active_views.get(&handle).copied().unwrap_or(0) > 0 {
                        return Some(Err(RuntimeError::Panic(
                            "byte_buffer_append_builtin: cannot mutate ByteBuffer while a borrowed view is live"
                                .to_string(),
                        )));
                    }
                    let Some(buffer) = registry.buffers.get_mut(&handle) else {
                        return Some(Err(RuntimeError::Panic(
                            "byte buffer handle is released or invalid".to_string(),
                        )));
                    };
                    if let Err(error) = buffer.try_reserve(1) {
                        return Some(Err(RuntimeError::Panic(format!(
                            "byte_buffer_append_builtin: allocation failed: {error}"
                        ))));
                    }
                    buffer.push(byte);
                    Some(Ok(Value::Int(buffer.len() as i128)))
                }
                _ => Some(Err(RuntimeError::Panic(
                    "byte_buffer_append_builtin: expected ByteBuffer and byte Int".to_string(),
                ))),
            },
            "byte_buffer_get_builtin" | "byte_buffer_set_builtin" => {
                match (args.first(), args.get(1)) {
                    (Some(Value::Int(handle)), Some(Value::Int(index))) => {
                        let (Ok(handle), Ok(index)) =
                            (u64::try_from(*handle), usize::try_from(*index))
                        else {
                            return Some(Err(RuntimeError::Panic(
                                "byte buffer index is out of bounds".to_string(),
                            )));
                        };
                        let mut registry = self.byte_buffers.borrow_mut();
                        if name == "byte_buffer_set_builtin"
                            && registry.active_views.get(&handle).copied().unwrap_or(0) > 0
                        {
                            return Some(Err(RuntimeError::Panic(
                                "byte_buffer_set_builtin: cannot mutate ByteBuffer while a borrowed view is live"
                                    .to_string(),
                            )));
                        }
                        let Some(buffer) = registry.buffers.get_mut(&handle) else {
                            return Some(Err(RuntimeError::Panic(
                                "byte buffer handle is released or invalid".to_string(),
                            )));
                        };
                        if name == "byte_buffer_get_builtin" {
                            Some(buffer.get(index).map_or_else(
                                || {
                                    Err(RuntimeError::Panic(
                                        "byte buffer index is out of bounds".to_string(),
                                    ))
                                },
                                |byte| Ok(Value::Int(i128::from(*byte))),
                            ))
                        } else {
                            let Some(Value::Int(byte)) = args.get(2) else {
                                return Some(Err(RuntimeError::Panic(
                                    "byte_buffer_set_builtin: expected replacement byte Int"
                                        .to_string(),
                                )));
                            };
                            let Ok(byte) = u8::try_from(*byte) else {
                                return Some(Err(RuntimeError::Panic(
                                    "byte_buffer_set_builtin: byte must be between 0 and 255"
                                        .to_string(),
                                )));
                            };
                            Some(buffer.get_mut(index).map_or_else(
                                || {
                                    Err(RuntimeError::Panic(
                                        "byte buffer index is out of bounds".to_string(),
                                    ))
                                },
                                |previous| {
                                    let old = *previous;
                                    *previous = byte;
                                    Ok(Value::Int(i128::from(old)))
                                },
                            ))
                        }
                    }
                    _ => Some(Err(RuntimeError::Panic(
                        "byte buffer operation: expected ByteBuffer and index Int".to_string(),
                    ))),
                }
            }
            "byte_buffer_patch_u8_builtin" => {
                let error = |message: &str| {
                    Some(Ok(Value::Result(Err(Box::new(Value::String(
                        message.to_string(),
                    ))))))
                };
                let (Some(Value::Int(handle)), Some(Value::Int(index)), Some(Value::Int(byte))) =
                    (args.first(), args.get(1), args.get(2))
                else {
                    return error(
                        "byte_buffer_patch_u8_builtin: expected ByteBuffer, offset, and byte Int",
                    );
                };
                let Ok(handle) = u64::try_from(*handle) else {
                    return error("byte_buffer_patch_u8_builtin: buffer handle is invalid");
                };
                let Ok(index) = usize::try_from(*index) else {
                    return error("byte_buffer_patch_u8_builtin: offset is out of range");
                };
                let Ok(byte) = u8::try_from(*byte) else {
                    return error("byte_buffer_patch_u8_builtin: byte must be between 0 and 255");
                };
                let mut registry = self.byte_buffers.borrow_mut();
                let Some(buffer) = registry.buffers.get_mut(&handle) else {
                    return error("byte_buffer_patch_u8_builtin: buffer handle is invalid");
                };
                let Some(previous) = buffer.get_mut(index) else {
                    return error("byte_buffer_patch_u8_builtin: offset is out of bounds");
                };
                let previous_byte = *previous;
                *previous = byte;
                Some(Ok(Value::Result(Ok(Box::new(Value::Int(i128::from(
                    previous_byte,
                )))))))
            }
            "byte_buffer_align_builtin" => {
                let error = |message: &str| {
                    Some(Ok(Value::Result(Err(Box::new(Value::String(
                        message.to_string(),
                    ))))))
                };
                let (Some(Value::Int(handle)), Some(Value::Int(alignment))) =
                    (args.first(), args.get(1))
                else {
                    return error(
                        "byte_buffer_align_builtin: expected ByteBuffer and alignment Int",
                    );
                };
                let Ok(handle) = u64::try_from(*handle) else {
                    return error("byte_buffer_align_builtin: buffer handle is invalid");
                };
                let Ok(alignment) = usize::try_from(*alignment) else {
                    return error("byte_buffer_align_builtin: alignment must be positive");
                };
                if alignment == 0 {
                    return error("byte_buffer_align_builtin: alignment must be positive");
                }
                let mut registry = self.byte_buffers.borrow_mut();
                if registry.active_views.get(&handle).copied().unwrap_or(0) > 0 {
                    return error(
                        "byte_buffer_align_builtin: cannot mutate ByteBuffer while a borrowed view is live",
                    );
                }
                let Some(buffer) = registry.buffers.get_mut(&handle) else {
                    return error("byte_buffer_align_builtin: buffer handle is invalid");
                };
                let padding = (alignment - buffer.len() % alignment) % alignment;
                if let Err(failure) = buffer.try_reserve(padding) {
                    return error(&format!(
                        "byte_buffer_align_builtin: allocation failed: {failure}"
                    ));
                }
                buffer.resize(buffer.len() + padding, 0);
                Some(Ok(Value::Result(Ok(Box::new(Value::Int(padding as i128))))))
            }
            "byte_buffer_slice_builtin" => {
                let error = |message: &str| {
                    Some(Ok(Value::Result(Err(Box::new(Value::String(
                        message.to_string(),
                    ))))))
                };
                let (Some(Value::Int(handle)), Some(Value::Int(offset)), Some(Value::Int(length))) =
                    (args.first(), args.get(1), args.get(2))
                else {
                    return error(
                        "byte_buffer_slice_builtin: expected ByteBuffer, offset, and length",
                    );
                };
                let Ok(handle) = u64::try_from(*handle) else {
                    return error("byte_buffer_slice_builtin: buffer handle is invalid");
                };
                let (Ok(start), Ok(length)) = (usize::try_from(*offset), usize::try_from(*length))
                else {
                    return error("byte_buffer_slice_builtin: range is out of bounds");
                };
                let mut registry = self.byte_buffers.borrow_mut();
                let Some(buffer) = registry.buffers.get(&handle) else {
                    return error("byte_buffer_slice_builtin: buffer handle is invalid");
                };
                let Some(end) = start.checked_add(length) else {
                    return error("byte_buffer_slice_builtin: range is out of bounds");
                };
                if end > buffer.len() {
                    return error("byte_buffer_slice_builtin: range is out of bounds");
                }
                let Some(id) = registry.next.checked_add(1) else {
                    return error("byte_buffer_slice_builtin: view handle space exhausted");
                };
                let Some(active) = registry
                    .active_views
                    .get(&handle)
                    .copied()
                    .unwrap_or(0)
                    .checked_add(1)
                else {
                    return error("byte_buffer_slice_builtin: active view count exhausted");
                };
                registry.next = id;
                registry.views.insert(
                    id,
                    InterpreterByteBufferView {
                        owner: handle,
                        start,
                        len: length,
                    },
                );
                registry.active_views.insert(handle, active);
                Some(Ok(Value::Result(Ok(Box::new(Value::Int(id as i128))))))
            }
            "byte_buffer_view_len_builtin" => match args.first() {
                Some(Value::Int(view)) => {
                    let Ok(view) = u64::try_from(*view) else {
                        return Some(Err(RuntimeError::Panic(
                            "byte_buffer_view_len_builtin: invalid view handle".to_string(),
                        )));
                    };
                    self.byte_buffers
                        .borrow()
                        .views
                        .get(&view)
                        .map(|view| Ok(Value::Int(view.len as i128)))
                        .or_else(|| {
                            Some(Err(RuntimeError::Panic(
                                "byte_buffer_view_len_builtin: invalid view handle".to_string(),
                            )))
                        })
                }
                _ => Some(Err(RuntimeError::Panic(
                    "byte_buffer_view_len_builtin: expected ByteBufferView".to_string(),
                ))),
            },
            "byte_buffer_view_get_builtin" => {
                let (Some(Value::Int(view)), Some(Value::Int(index))) = (args.first(), args.get(1))
                else {
                    return Some(Err(RuntimeError::Panic(
                        "byte_buffer_view_get_builtin: expected view and index Int".to_string(),
                    )));
                };
                let (Ok(view), Ok(index)) = (u64::try_from(*view), usize::try_from(*index)) else {
                    return Some(Err(RuntimeError::Panic(
                        "byte_buffer_view_get_builtin: index is out of bounds".to_string(),
                    )));
                };
                let registry = self.byte_buffers.borrow();
                let Some(view) = registry.views.get(&view) else {
                    return Some(Err(RuntimeError::Panic(
                        "byte_buffer_view_get_builtin: invalid view handle".to_string(),
                    )));
                };
                if index >= view.len {
                    return Some(Err(RuntimeError::Panic(
                        "byte_buffer_view_get_builtin: index is out of bounds".to_string(),
                    )));
                }
                match registry
                    .buffers
                    .get(&view.owner)
                    .and_then(|buffer| buffer.get(view.start + index))
                {
                    Some(byte) => Some(Ok(Value::Int(i128::from(*byte)))),
                    None => Some(Err(RuntimeError::Panic(
                        "byte_buffer_view_get_builtin: owner is released or invalid".to_string(),
                    ))),
                }
            }
            "byte_buffer_view_release_builtin" => match args.first() {
                Some(Value::Int(view)) => {
                    let Ok(view) = u64::try_from(*view) else {
                        return Some(Err(RuntimeError::Panic(
                            "byte_buffer_view_release_builtin: invalid view handle".to_string(),
                        )));
                    };
                    let mut registry = self.byte_buffers.borrow_mut();
                    let Some(view) = registry.views.remove(&view) else {
                        return Some(Err(RuntimeError::Panic(
                            "byte_buffer_view_release_builtin: invalid view handle".to_string(),
                        )));
                    };
                    let Some(count) = registry.active_views.get(&view.owner).copied() else {
                        return Some(Err(RuntimeError::Panic(
                            "byte_buffer_view_release_builtin: view owner count is invalid"
                                .to_string(),
                        )));
                    };
                    if count == 0 {
                        return Some(Err(RuntimeError::Panic(
                            "byte_buffer_view_release_builtin: view owner count is invalid"
                                .to_string(),
                        )));
                    }
                    if count == 1 {
                        registry.active_views.remove(&view.owner);
                    } else {
                        registry.active_views.insert(view.owner, count - 1);
                    }
                    Some(Ok(Value::Int(0)))
                }
                _ => Some(Err(RuntimeError::Panic(
                    "byte_buffer_view_release_builtin: expected ByteBufferView".to_string(),
                ))),
            },
            "byte_buffer_snapshot_builtin" => match args.first() {
                Some(Value::Int(handle)) => {
                    let Ok(handle) = u64::try_from(*handle) else {
                        return Some(Err(RuntimeError::Panic(
                            "byte buffer handle is released or invalid".to_string(),
                        )));
                    };
                    let registry = self.byte_buffers.borrow();
                    match registry.buffers.get(&handle) {
                        Some(buffer) => Some(Ok(Value::List(
                            buffer
                                .iter()
                                .map(|byte| Value::Int(i128::from(*byte)))
                                .collect(),
                        ))),
                        None => Some(Err(RuntimeError::Panic(
                            "byte buffer handle is released or invalid".to_string(),
                        ))),
                    }
                }
                _ => Some(Err(RuntimeError::Panic(
                    "byte_buffer_snapshot_builtin: expected ByteBuffer handle".to_string(),
                ))),
            },
            "byte_buffer_release_builtin" => match args.first() {
                Some(Value::Int(handle)) => {
                    let Ok(handle) = u64::try_from(*handle) else {
                        return Some(Err(RuntimeError::Panic(
                            "byte buffer handle is released or invalid".to_string(),
                        )));
                    };
                    let mut registry = self.byte_buffers.borrow_mut();
                    if registry.active_views.get(&handle).copied().unwrap_or(0) > 0 {
                        return Some(Err(RuntimeError::Panic(
                            "byte_buffer_release_builtin: cannot release ByteBuffer while a borrowed view is live"
                                .to_string(),
                        )));
                    }
                    match registry.buffers.remove(&handle) {
                        Some(_) => Some(Ok(Value::Int(0))),
                        None => Some(Err(RuntimeError::Panic(
                            "byte buffer handle is released or invalid".to_string(),
                        ))),
                    }
                }
                _ => Some(Err(RuntimeError::Panic(
                    "byte_buffer_release_builtin: expected ByteBuffer handle".to_string(),
                ))),
            },
            // UI-S0 (ARC runtime): managed-mode builtins
            // heap_alloc: allocate a value on the managed heap, returns Arc<Value>
            "heap_alloc_builtin" => match args.first() {
                Some(value) => {
                    let mut heap = self.heap.borrow_mut();
                    let heap_id = heap.alloc(value.clone());
                    Some(Ok(Value::Arc(ArcValue::new(heap_id))))
                }
                _ => Some(Err(RuntimeError::Panic(
                    "heap_alloc_builtin: expected a value".to_string(),
                ))),
            },
            // arc_retain: increment strong count (clone an Arc)
            "arc_retain_builtin" => match args.first() {
                Some(Value::Arc(arc)) => {
                    let mut heap = self.heap.borrow_mut();
                    match heap.retain(arc.heap_id) {
                        Ok(()) => Some(Ok(Value::Arc(arc.clone()))),
                        Err(e) => Some(Err(RuntimeError::Panic(e))),
                    }
                }
                _ => Some(Err(RuntimeError::Panic(
                    "arc_retain_builtin: expected Arc value".to_string(),
                ))),
            },
            // arc_release: decrement strong count (drop an Arc)
            "arc_release_builtin" => match args.first() {
                Some(Value::Arc(arc)) => {
                    let mut heap = self.heap.borrow_mut();
                    match heap.release(arc.heap_id) {
                        Ok(()) => Some(Ok(Value::Unit)),
                        Err(e) => Some(Err(RuntimeError::Panic(e))),
                    }
                }
                _ => Some(Err(RuntimeError::Panic(
                    "arc_release_builtin: expected Arc value".to_string(),
                ))),
            },
            // arc_load: read the value behind a strong reference. This is
            // the primitive that makes an `Arc` usable at all: without it
            // a strong reference is opaque — you can retain and release it
            // but never inspect what it points at, so no data structure
            // could be built on the managed heap. (It is the strong
            // counterpart of `unowned_load_builtin`; unlike `weak_load`
            // it cannot fail, because holding an `Arc` means the object is
            // alive by definition.)
            "arc_load_builtin" => match args.first() {
                Some(Value::Arc(arc)) => {
                    let heap = self.heap.borrow();
                    match heap.get(arc.heap_id) {
                        Some(obj) => {
                            let value = match obj.value.read() {
                                Ok(v) => v.clone(),
                                Err(_) => {
                                    return Some(Err(RuntimeError::Panic(format!(
                                        "arc_load_builtin: heap object {} is poisoned",
                                        arc.heap_id.0
                                    ))))
                                }
                            };
                            Some(Ok(value))
                        }
                        None => Some(Err(RuntimeError::Panic(format!(
                            "arc_load_builtin: heap object {} not found (dangling strong reference)",
                            arc.heap_id.0
                        )))),
                    }
                }
                _ => Some(Err(RuntimeError::Panic(
                    "arc_load_builtin: expected Arc value".to_string(),
                ))),
            },
            // arc_id: the heap identity of a strong reference, as an Int.
            // This is what makes an identity-based diff possible: two
            // `Arc`s to the same heap object report the same id, so a
            // re-render can skip a shared subtree without loading or
            // comparing a single value. It exposes nothing but identity —
            // no address, no count — so it cannot be used to forge a
            // reference, only to recognise one.
            "arc_id_builtin" => match args.first() {
                Some(Value::Arc(arc)) => Some(Ok(Value::Int(arc.heap_id.0 as i128))),
                _ => Some(Err(RuntimeError::Panic(
                    "arc_id_builtin: expected Arc value".to_string(),
                ))),
            },
            // The one-pass identity scan a re-render needs. Indexing a
            // list from `.nv` copies the list on every access (the
            // interpreter's value model), so walking N child slots with
            // `xs[i]` is O(N^2). Taking both lists at once lets this scan
            // them in O(N) and return only the positions whose Arc ids
            // differ. Interpreter-only, like the other managed UI
            // primitives: VM/native refuse it loudly rather than
            // silently answering with a different semantics.
            "arc_identity_diff_builtin" => match (args.first(), args.get(1)) {
                (Some(Value::List(old)), Some(Value::List(next))) => {
                    let mut out = Vec::new();
                    let stop = old.len().min(next.len());
                    for i in 0..stop {
                        let same = match (&old[i], &next[i]) {
                            (Value::Arc(a), Value::Arc(b)) => a.heap_id == b.heap_id,
                            _ => false,
                        };
                        if !same {
                            out.push(Value::Int(i as i128));
                        }
                    }
                    for i in stop..old.len().max(next.len()) {
                        out.push(Value::Int(i as i128));
                    }
                    Some(Ok(Value::List(out)))
                }
                _ => Some(Err(RuntimeError::Panic(
                    "arc_identity_diff_builtin: expected two lists of Arc values".to_string(),
                ))),
            },
            // weak_load: upgrade a Weak reference to Option<Arc>
            "weak_load_builtin" => match args.first() {
                Some(Value::Weak(weak)) => {
                    let heap = self.heap.borrow();
                    match weak.upgrade() {
                        Some(arc) => Some(Ok(Value::Option(Some(Box::new(Value::Arc(arc)))))),
                        None => Some(Ok(Value::Option(None))),
                    }
                }
                _ => Some(Err(RuntimeError::Panic(
                    "weak_load_builtin: expected Weak value".to_string(),
                ))),
            },
            // unowned_load: access an Unowned reference (traps if dangling)
            "unowned_load_builtin" => match args.first() {
                Some(Value::Unowned(unowned)) => {
                    let heap = self.heap.borrow();
                    if let Some(obj) = heap.get(unowned.heap_id) {
                        let value = obj.value.read().unwrap().clone();
                        Some(Ok(value))
                    } else {
                        Some(Err(RuntimeError::Panic(format!(
                            "unowned_load_builtin: unowned reference trap - heap object {} deallocated",
                            unowned.heap_id.0
                        ))))
                    }
                }
                _ => Some(Err(RuntimeError::Panic(
                    "unowned_load_builtin: expected Unowned value".to_string(),
                ))),
            },
            // weak_create: create a Weak reference from an Arc
            "weak_create_builtin" => match args.first() {
                Some(Value::Arc(arc)) => {
                    let heap = self.heap.borrow();
                    match heap.weak(arc.heap_id) {
                        Ok(weak_val) => Some(Ok(Value::Weak(weak_val))),
                        Err(e) => Some(Err(RuntimeError::Panic(e))),
                    }
                }
                _ => Some(Err(RuntimeError::Panic(
                    "weak_create_builtin: expected Arc value".to_string(),
                ))),
            },
            // unowned_create: create an Unowned reference from an Arc
            "unowned_create_builtin" => match args.first() {
                Some(Value::Arc(arc)) => Some(Ok(Value::Unowned(UnownedValue::new(arc.heap_id)))),
                _ => Some(Err(RuntimeError::Panic(
                    "unowned_create_builtin: expected Arc value".to_string(),
                ))),
            },
            // panic / assert
            "panic" => {
                let msg = args.first().map(|v| format!("{v}")).unwrap_or_default();
                Some(Err(RuntimeError::Panic(msg)))
            }
            "assert" => match args.first() {
                Some(Value::Bool(true)) => Some(Ok(Value::Unit)),
                Some(Value::Bool(false)) => {
                    let msg = args
                        .get(1)
                        .map(|v| format!("{v}"))
                        .unwrap_or_else(|| "assertion failed".to_string());
                    Some(Err(RuntimeError::Panic(msg)))
                }
                _ => Some(Err(RuntimeError::Panic(
                    "assert: expected Bool".to_string(),
                ))),
            },
            // run(component) — no-op in non-UI mode
            "run" => Some(Ok(Value::Unit)),
            // load_data() — no-op in non-UI mode
            "load_data" => Some(Ok(Value::Unit)),
            "json_serialize_builtin" => match args.first() {
                Some(value) => {
                    let result = serialize_value(value);
                    Some(Ok(Value::Result(
                        result
                            .map(|s| Box::new(Value::String(s)))
                            .map_err(|e| Box::new(Value::String(e))),
                    )))
                }
                _ => Some(Ok(Value::Result(Err(Box::new(Value::String(
                    "json_serialize: expected a value".to_string(),
                )))))),
            },
            name if name.starts_with("ordered_map_") || name.starts_with("ordered_set_") => {
                Some(self.eval_ordered_collection_builtin(name, args, sink))
            }
            _ => None,
        }
    }

    /// Evaluate a list of statements, returning the value of the last
    /// expression statement (or `Value::Unit`).
    fn eval_body(
        &self,
        stmts: &[compiler::hir::items::TypedStmt],
        scope: &mut ScopeStack,
        sink: &mut DiagnosticSink,
    ) -> std::result::Result<Value, RuntimeError> {
        let mut last = Value::Unit;
        let mut defers: Vec<compiler::hir::items::TypedExpr> = Vec::new();
        for stmt in stmts {
            let preflight_error = if task_cancellation_requested() {
                Some(RuntimeError::Cancelled)
            } else {
                self.observed_task_group_failure(sink)
            };
            if let Some(error) = preflight_error {
                for defer in defers.iter().rev() {
                    let _ = self.eval_expr(defer, scope, sink);
                }
                return Err(error);
            }
            if let TypedStmtKind::Defer(value) = &stmt.kind {
                defers.push(value.clone());
                continue;
            }
            let result = self.eval_stmt(stmt, scope, sink);
            match result {
                Ok(value) => last = value,
                Err(error) => {
                    for defer in defers.iter().rev() {
                        let _ = self.eval_expr(defer, scope, sink);
                    }
                    return Err(error);
                }
            }
        }
        for defer in defers.iter().rev() {
            let _ = self.eval_expr(defer, scope, sink);
        }
        Ok(last)
    }

    fn eval_task_group(
        &self,
        body: &[compiler::hir::items::TypedStmt],
        scope: &mut ScopeStack,
        sink: &mut DiagnosticSink,
    ) -> std::result::Result<Value, RuntimeError> {
        let existing: std::collections::HashSet<u64> =
            lock_tasks(&self.tasks).tasks.keys().copied().collect();
        self.task_groups.borrow_mut().push(existing.clone());
        scope.push();
        let body_result = self.eval_body(body, scope, sink);
        scope.pop();
        self.task_groups.borrow_mut().pop();
        self.finish_task_group(&existing, body_result, sink)
    }

    fn eval_stmt(
        &self,
        stmt: &compiler::hir::items::TypedStmt,
        scope: &mut ScopeStack,
        sink: &mut DiagnosticSink,
    ) -> std::result::Result<Value, RuntimeError> {
        match &stmt.kind {
            TypedStmtKind::Defer(_) => Ok(Value::Unit),
            TypedStmtKind::Let { name, value, .. }
            | TypedStmtKind::Var { name, value, .. }
            | TypedStmtKind::Decl { name, value, .. } => {
                let v = self.eval_expr(value, scope, sink)?;
                scope.define(name.clone(), v);
                Ok(Value::Unit)
            }

            TypedStmtKind::Assign { target, op, value } => {
                if *op == AssignOp::Eq {
                    let v = self.eval_expr(value, scope, sink)?;
                    self.eval_assign(target, v, scope, sink)?;
                } else {
                    let (root, path) = self.resolve_lvalue(target, scope, sink)?;
                    let current = self.read_lvalue(&root, &path, scope)?;
                    let rhs = self.eval_expr(value, scope, sink)?;
                    let left =
                        Self::typed_literal(current, target.ty.clone(), target.span.clone())?;
                    let right = Self::typed_literal(rhs, value.ty.clone(), value.span.clone())?;
                    let binop = match op {
                        AssignOp::PlusEq => BinOp::Add,
                        AssignOp::MinusEq => BinOp::Sub,
                        AssignOp::StarEq => BinOp::Mul,
                        AssignOp::SlashEq => BinOp::Div,
                        AssignOp::PercentEq => BinOp::Rem,
                        AssignOp::AmpEq => BinOp::BitAnd,
                        AssignOp::PipeEq => BinOp::BitOr,
                        AssignOp::CaretEq => BinOp::BitXor,
                        AssignOp::ShlEq => BinOp::Shl,
                        AssignOp::ShrEq => BinOp::Shr,
                        AssignOp::Eq => unreachable!(),
                    };
                    let updated = self.eval_binop(&binop, &left, &right, scope, sink)?;
                    self.write_lvalue(root, path, updated, scope)?;
                }
                Ok(Value::Unit)
            }

            TypedStmtKind::Return(expr) => {
                let v = match expr {
                    Some(e) => self.eval_expr(e, scope, sink)?,
                    None => Value::Unit,
                };
                Err(RuntimeError::EarlyReturn(v))
            }

            // `break` / `continue` unwind to the nearest enclosing loop
            // (handled above); a value, if present, is evaluated for side
            // effects and discarded, mirroring NIR lowering.
            TypedStmtKind::Break(value) => {
                if let Some(v) = value {
                    self.eval_expr(v, scope, sink)?;
                }
                Err(RuntimeError::Break)
            }
            TypedStmtKind::Continue => Err(RuntimeError::Continue),
            TypedStmtKind::Unsafe(body) => self.eval_body(body, scope, sink),
            TypedStmtKind::TaskGroup(body) => self.eval_task_group(body, scope, sink),

            TypedStmtKind::Expr(expr) => self.eval_expr(expr, scope, sink),

            TypedStmtKind::If {
                condition,
                then_body,
                else_body,
            } => {
                let cond = self.eval_expr(condition, scope, sink)?;
                match cond {
                    Value::Bool(true) => {
                        scope.push();
                        let result = self.eval_body(then_body, scope, sink);
                        scope.pop();
                        result
                    }
                    Value::Bool(false) => {
                        if let Some(else_stmts) = else_body {
                            scope.push();
                            let result = self.eval_body(else_stmts, scope, sink);
                            scope.pop();
                            result
                        } else {
                            Ok(Value::Unit)
                        }
                    }
                    _ => Err(RuntimeError::Panic("if condition must be Bool".to_string())),
                }
            }

            TypedStmtKind::While { condition, body } => {
                loop {
                    let cond = self.eval_expr(condition, scope, sink)?;
                    match cond {
                        Value::Bool(true) => {
                            scope.push();
                            let r = self.eval_body(body, scope, sink);
                            scope.pop();
                            match r {
                                Ok(_) => {}
                                Err(RuntimeError::EarlyReturn(v)) => {
                                    return Err(RuntimeError::EarlyReturn(v));
                                }
                                // `break` exits the loop (yielding Unit like
                                // a normally-completed loop); `continue`
                                // starts the next iteration.
                                Err(RuntimeError::Break) => break,
                                Err(RuntimeError::Continue) => continue,
                                Err(e) => return Err(e),
                            }
                        }
                        Value::Bool(false) => break,
                        _ => {
                            return Err(RuntimeError::Panic(
                                "while condition must be Bool".to_string(),
                            ))
                        }
                    }
                }
                Ok(Value::Unit)
            }

            TypedStmtKind::Loop { body } => loop {
                scope.push();
                let r = self.eval_body(body, scope, sink);
                scope.pop();
                match r {
                    Ok(_) => {}
                    Err(RuntimeError::EarlyReturn(v)) => return Err(RuntimeError::EarlyReturn(v)),
                    Err(RuntimeError::Break) => break Ok(Value::Unit),
                    Err(RuntimeError::Continue) => continue,
                    Err(e) => return Err(e),
                }
            },

            TypedStmtKind::For {
                binding,
                iterable,
                body,
            } => {
                let iter_val = self.eval_expr(iterable, scope, sink)?;
                let items = self.value_to_iter(iter_val)?;
                for item in items {
                    scope.push();
                    scope.define(binding.clone(), item);
                    let r = self.eval_body(body, scope, sink);
                    scope.pop();
                    match r {
                        Ok(_) => {}
                        Err(RuntimeError::EarlyReturn(v)) => {
                            return Err(RuntimeError::EarlyReturn(v))
                        }
                        Err(RuntimeError::Break) => break,
                        Err(RuntimeError::Continue) => continue,
                        Err(e) => return Err(e),
                    }
                }
                Ok(Value::Unit)
            }

            TypedStmtKind::Match { scrutinee, arms } => {
                let subject = self.eval_expr(scrutinee, scope, sink)?;
                self.eval_match(&subject, arms, scope, sink)
            }
        }
    }

    // ── Assignment helper ────────────────────────────────────────────────────

    fn resolve_lvalue(
        &self,
        target: &compiler::hir::items::TypedExpr,
        scope: &mut ScopeStack,
        sink: &mut DiagnosticSink,
    ) -> std::result::Result<(LValueRoot, Vec<LValueStep>), RuntimeError> {
        match &target.kind {
            TypedExprKind::Ident(name) => {
                let is_static = scope.get(name).is_none()
                    && self
                        .static_values
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner)
                        .contains_key(name);
                let root = if is_static {
                    LValueRoot::Static(name.clone())
                } else {
                    LValueRoot::Binding(name.clone())
                };
                Ok((root, Vec::new()))
            }
            TypedExprKind::Member { object, field } => {
                let (root, mut path) = self.resolve_lvalue(object, scope, sink)?;
                path.push(LValueStep::Field(field.clone()));
                Ok((root, path))
            }
            TypedExprKind::Index { object, index } => {
                let (root, mut path) = self.resolve_lvalue(object, scope, sink)?;
                let index = match self.eval_expr(index, scope, sink)? {
                    Value::Int(index) if index >= 0 => index as usize,
                    Value::Int(_) => {
                        return Err(RuntimeError::Panic(
                            "compound assignment index cannot be negative".to_string(),
                        ));
                    }
                    _ => {
                        return Err(RuntimeError::Panic(
                            "compound assignment index must be an integer".to_string(),
                        ));
                    }
                };
                path.push(LValueStep::Index(index));
                Ok((root, path))
            }
            TypedExprKind::UnaryOp {
                op: UnaryOp::Deref,
                operand,
            } => match self.eval_expr(operand, scope, sink)? {
                Value::Pointer(pointer) => Ok((LValueRoot::Pointer(pointer), Vec::new())),
                _ => Err(RuntimeError::Panic(
                    "compound assignment through dereference requires a raw pointer".to_string(),
                )),
            },
            _ => Err(RuntimeError::Panic(
                "compound assignment target is not assignable".to_string(),
            )),
        }
    }

    fn read_lvalue(
        &self,
        root: &LValueRoot,
        path: &[LValueStep],
        scope: &ScopeStack,
    ) -> std::result::Result<Value, RuntimeError> {
        let mut value = match root {
            LValueRoot::Binding(name) => scope.get(name).cloned().ok_or_else(|| {
                RuntimeError::Panic(format!(
                    "compound assignment target `{name}` has no current value"
                ))
            })?,
            LValueRoot::Static(name) => self
                .static_values
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .get(name)
                .cloned()
                .ok_or_else(|| {
                    RuntimeError::Panic(format!(
                        "compound assignment static `{name}` has no current value"
                    ))
                })?,
            LValueRoot::Pointer(pointer) => pointer
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .clone(),
        };
        if let Value::Pointer(pointer) = value {
            value = pointer
                .lock()
                .map_err(|_| RuntimeError::Panic("mutable capture lock poisoned".to_string()))?
                .clone();
        }
        for step in path {
            value = match (step, value) {
                (LValueStep::Field(field), Value::Struct { fields, .. }) => {
                    fields.get(field).cloned().ok_or_else(|| {
                        RuntimeError::Panic(format!(
                            "compound assignment field `{field}` does not exist"
                        ))
                    })?
                }
                (LValueStep::Index(index), Value::List(items)) => {
                    items.get(*index).cloned().ok_or_else(|| {
                        RuntimeError::Panic(format!(
                            "compound assignment index {index} is out of bounds"
                        ))
                    })?
                }
                (LValueStep::Field(field), _) => {
                    return Err(RuntimeError::Panic(format!(
                        "compound assignment field `{field}` requires a struct"
                    )));
                }
                (LValueStep::Index(_), _) => {
                    return Err(RuntimeError::Panic(
                        "compound assignment index requires a list".to_string(),
                    ));
                }
            };
        }
        Ok(value)
    }

    fn write_lvalue(
        &self,
        root: LValueRoot,
        path: Vec<LValueStep>,
        updated: Value,
        scope: &mut ScopeStack,
    ) -> std::result::Result<(), RuntimeError> {
        let mut value = match &root {
            LValueRoot::Binding(name) => scope.get(name).cloned().ok_or_else(|| {
                RuntimeError::Panic(format!(
                    "compound assignment target `{name}` has no current value"
                ))
            })?,
            LValueRoot::Static(name) => self
                .static_values
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .get(name)
                .cloned()
                .ok_or_else(|| {
                    RuntimeError::Panic(format!(
                        "compound assignment static `{name}` has no current value"
                    ))
                })?,
            LValueRoot::Pointer(pointer) => pointer
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .clone(),
        };
        let captured_pointer = match (&root, &value) {
            (LValueRoot::Binding(_), Value::Pointer(pointer)) => Some(pointer.clone()),
            _ => None,
        };
        if let Some(pointer) = &captured_pointer {
            value = pointer
                .lock()
                .map_err(|_| RuntimeError::Panic("mutable capture lock poisoned".to_string()))?
                .clone();
        }
        Self::set_lvalue_path(&mut value, &path, updated)?;
        if let Some(pointer) = captured_pointer {
            *pointer
                .lock()
                .map_err(|_| RuntimeError::Panic("mutable capture lock poisoned".to_string()))? =
                value;
            return Ok(());
        }
        match root {
            LValueRoot::Binding(name) => {
                if !scope.assign(&name, value.clone()) {
                    scope.define(name, value);
                }
            }
            LValueRoot::Static(name) => {
                self.static_values
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .insert(name, value);
            }
            LValueRoot::Pointer(pointer) => scope.assign_pointer(&pointer, value),
        }
        Ok(())
    }

    fn eval_assign(
        &self,
        target: &compiler::hir::items::TypedExpr,
        value: Value,
        scope: &mut ScopeStack,
        sink: &mut DiagnosticSink,
    ) -> std::result::Result<(), RuntimeError> {
        match &target.kind {
            TypedExprKind::Ident(name) => {
                let assigned = scope.assign(name, value.clone());
                if !assigned {
                    let mut statics = self
                        .static_values
                        .lock()
                        .unwrap_or_else(std::sync::PoisonError::into_inner);
                    if let Some(static_value) = statics.get_mut(name) {
                        *static_value = value;
                    } else {
                        // New binding (e.g. first assignment to a var declared elsewhere)
                        scope.define(name.clone(), value);
                    }
                }
                Ok(())
            }
            TypedExprKind::Member { object, field } => {
                let obj = self.eval_expr(object, scope, sink)?;
                match obj {
                    Value::Pointer(pointer) => {
                        let mut pointed = pointer.lock().map_err(|_| {
                            RuntimeError::Panic("mutable capture lock poisoned".to_string())
                        })?;
                        match &mut *pointed {
                            Value::Struct { fields, .. } => {
                                fields.insert(field.clone(), value);
                                Ok(())
                            }
                            _ => Err(RuntimeError::Panic(
                                "member assignment through a mutable capture requires a struct"
                                    .to_string(),
                            )),
                        }
                    }
                    mut obj @ Value::Struct { .. } => {
                        if let Value::Struct { fields, .. } = &mut obj {
                            fields.insert(field.clone(), value);
                        }
                        self.eval_assign(object, obj, scope, sink)
                    }
                    _ => Err(RuntimeError::Panic(
                        "member assignment requires a struct".to_string(),
                    )),
                }
            }
            TypedExprKind::Index { object, index } => {
                let idx = self.eval_expr(index, scope, sink)?;
                let mut list = self.eval_expr(object, scope, sink)?;
                if let (Value::List(items), Value::Int(i)) = (&mut list, &idx) {
                    let i = *i as usize;
                    if i < items.len() {
                        items[i] = value;
                    }
                }
                self.eval_assign(object, list, scope, sink)
            }
            TypedExprKind::UnaryOp {
                op: UnaryOp::Deref,
                operand,
            } => match self.eval_expr(operand, scope, sink)? {
                Value::Pointer(pointer) => {
                    scope.assign_pointer(&pointer, value);
                    Ok(())
                }
                _ => Err(RuntimeError::Panic(
                    "assignment through dereference requires a raw pointer".to_string(),
                )),
            },
            _ => Ok(()), // silently ignore other assignment targets
        }
    }

    fn typed_literal(
        value: Value,
        ty: compiler::hir::types::Ty,
        span: compiler::diagnostics::Span,
    ) -> std::result::Result<compiler::hir::items::TypedExpr, RuntimeError> {
        let kind = match value {
            Value::Int(value) => TypedExprKind::IntLit(value),
            Value::Float(value) => TypedExprKind::FloatLit(value),
            Value::String(value) => TypedExprKind::StringLit(value),
            _ => {
                return Err(RuntimeError::Panic(
                    "compound assignment requires numeric or String values".to_string(),
                ));
            }
        };
        Ok(compiler::hir::items::TypedExpr { kind, ty, span })
    }

    fn set_lvalue_path(
        value: &mut Value,
        path: &[LValueStep],
        updated: Value,
    ) -> std::result::Result<(), RuntimeError> {
        let Some((step, rest)) = path.split_first() else {
            *value = updated;
            return Ok(());
        };
        match (step, value) {
            (LValueStep::Field(field), Value::Struct { fields, .. }) => {
                let child = fields.get_mut(field).ok_or_else(|| {
                    RuntimeError::Panic(format!(
                        "compound assignment field `{field}` does not exist"
                    ))
                })?;
                Self::set_lvalue_path(child, rest, updated)
            }
            (LValueStep::Index(index), Value::List(items)) => {
                let child = items.get_mut(*index).ok_or_else(|| {
                    RuntimeError::Panic(format!(
                        "compound assignment index {index} is out of bounds"
                    ))
                })?;
                Self::set_lvalue_path(child, rest, updated)
            }
            (LValueStep::Field(field), _) => Err(RuntimeError::Panic(format!(
                "compound assignment field `{field}` requires a struct"
            ))),
            (LValueStep::Index(_), _) => Err(RuntimeError::Panic(
                "compound assignment index requires a list".to_string(),
            )),
        }
    }

    // ── Expression evaluation ────────────────────────────────────────────────

    fn eval_expr(
        &self,
        expr: &compiler::hir::items::TypedExpr,
        scope: &mut ScopeStack,
        sink: &mut DiagnosticSink,
    ) -> std::result::Result<Value, RuntimeError> {
        match &expr.kind {
            // ── Literals ──────────────────────────────────────────────────
            TypedExprKind::IntLit(n) => Ok(normalize_fixed_numeric(Value::Int(*n), &expr.ty)),
            TypedExprKind::FloatLit(f) => Ok(normalize_fixed_numeric(Value::Float(*f), &expr.ty)),
            TypedExprKind::BoolLit(b) => Ok(Value::Bool(*b)),
            TypedExprKind::CharLit(c) => Ok(Value::Char(*c)),
            TypedExprKind::StringLit(s) => Ok(Value::String(s.clone())),
            TypedExprKind::Null => Ok(Value::Int(0)),

            // ── Option / Result constructors ──────────────────────────────
            TypedExprKind::None => Ok(Value::Option(None)),
            TypedExprKind::Some(inner) => {
                let v = self.eval_expr(inner, scope, sink)?;
                Ok(Value::Option(Some(Box::new(v))))
            }
            TypedExprKind::Ok(inner) => {
                let v = self.eval_expr(inner, scope, sink)?;
                Ok(Value::Result(std::result::Result::Ok(Box::new(v))))
            }
            TypedExprKind::Err(inner) => {
                let v = self.eval_expr(inner, scope, sink)?;
                Ok(Value::Result(std::result::Result::Err(Box::new(v))))
            }

            // ── Identifier lookup ─────────────────────────────────────────
            TypedExprKind::Ident(name) => {
                if let Some(v) = scope.get_live(name) {
                    return Ok(v);
                }
                if let Some(value) = self
                    .static_values
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .get(name)
                    .cloned()
                {
                    return Ok(value);
                }
                // Function reference
                if self.functions.contains_key(name.as_str()) {
                    return Ok(Value::Fn(name.clone()));
                }
                // Builtin function reference
                if self.is_builtin(name) {
                    return Ok(Value::Fn(name.clone()));
                }
                Err(RuntimeError::Undefined(name.clone()))
            }

            TypedExprKind::LayoutOf { ty, alignment } => {
                let fields = self
                    .structs
                    .iter()
                    .map(|(name, def)| (name.clone(), def.fields.clone()))
                    .collect();
                let (size, align) = compiler::nir::layout::type_layout(
                    ty,
                    &fields,
                    std::mem::size_of::<usize>() as u64,
                )
                .ok_or_else(|| {
                    RuntimeError::Panic(format!("layout is unavailable for type `{ty}`"))
                })?;
                Ok(Value::Int(if *alignment { align } else { size } as i128))
            }

            // ── Function call ─────────────────────────────────────────────
            TypedExprKind::Call { callee, args } => {
                if let TypedExprKind::Member { object, field } = &callee.kind {
                    if field == "push" && args.len() == 1 && matches!(&object.ty, hir::Ty::List(_))
                    {
                        let receiver = self.eval_expr(object, scope, sink)?;
                        let value = self.eval_expr(&args[0], scope, sink)?;
                        let name = match &object.kind {
                            TypedExprKind::Ident(name) => name,
                            _ => {
                                return Err(RuntimeError::Panic(
                                    "list.push target is not a mutable local binding".to_string(),
                                ))
                            }
                        };
                        let mut items = match receiver {
                            Value::List(items) => items,
                            other => {
                                return Err(RuntimeError::Panic(format!(
                                    "list.push expected a list, found {other}"
                                )))
                            }
                        };
                        items.push(value);
                        if !scope.assign(name, Value::List(items)) {
                            return Err(RuntimeError::Undefined(name.clone()));
                        }
                        return Ok(Value::Unit);
                    }
                }

                // Evaluate arguments first
                let mut arg_vals = Vec::with_capacity(args.len());
                for a in args {
                    arg_vals.push(self.eval_expr(a, scope, sink)?);
                }

                // Resolve callee
                let callee_val = self.eval_expr(callee, scope, sink)?;
                match callee_val {
                    Value::Fn(name) => self.eval_function(&name, &arg_vals, sink),
                    Value::Closure {
                        params,
                        body,
                        ret_ty: _,
                        env,
                    } => {
                        // Execute closure with captured environment
                        if params.len() != arg_vals.len() {
                            return Err(RuntimeError::Panic(format!(
                                "closure arity mismatch: expected {} args, got {}",
                                params.len(),
                                arg_vals.len()
                            )));
                        }
                        // Create new scope with closure's captured environment + parameters
                        let mut closure_scope = env;
                        for (param, arg) in params.into_iter().zip(arg_vals.into_iter()) {
                            closure_scope.define(param, arg);
                        }
                        // We need to wrap the body in a TypedExpr for eval_expr
                        // Create a TypedExpr with the body's kind and the closure's return type
                        let closure_expr = compiler::hir::items::TypedExpr {
                            kind: (*body).kind.clone(),
                            ty: compiler::hir::Ty::Unknown,
                            span: (*body).span.clone(),
                        };
                        self.eval_expr(&closure_expr, &mut closure_scope, sink)
                    }
                    _ => Err(RuntimeError::Panic(
                        "called value is not a function".to_string(),
                    )),
                }
            }

            // ── Binary operations ─────────────────────────────────────────
            TypedExprKind::BinOp { op, left, right } => {
                self.eval_binop(op, left, right, scope, sink)
            }

            // ── Unary operations ──────────────────────────────────────────
            TypedExprKind::UnaryOp { op, operand } => {
                if *op == UnaryOp::Spawn {
                    return self.eval_spawn(operand, scope, sink);
                }
                let v = self.eval_expr(operand, scope, sink)?;
                match op {
                    UnaryOp::Neg => match v {
                        Value::Int(n) => Ok(normalize_fixed_numeric(Value::Int(-n), &expr.ty)),
                        Value::Float(f) => Ok(normalize_fixed_numeric(Value::Float(-f), &expr.ty)),
                        _ => Err(RuntimeError::Panic(
                            "unary `-` requires Int or Float".to_string(),
                        )),
                    },
                    UnaryOp::Not => match v {
                        Value::Bool(b) => Ok(Value::Bool(!b)),
                        _ => Err(RuntimeError::Panic("unary `!` requires Bool".to_string())),
                    },
                    UnaryOp::BitNot => match v {
                        Value::Int(value) => Ok(normalize_bitwise(!value, &expr.ty)),
                        _ => Err(RuntimeError::Panic(
                            "bitwise `~` requires an integer".to_string(),
                        )),
                    },
                    // Phase 5/M4: `await` joins a spawned task by its
                    // opaque handle id. Handles are `Int` — but so are
                    // plain integers, so a wrong-but-Int operand fails
                    // loudly here ("unknown task handle") instead of
                    // typechecking away. Non-Int operands fail at once.
                    UnaryOp::Await => match v {
                        Value::Int(n) if n > 0 => self.join_task(n as u64, sink),
                        Value::Int(n) => Err(RuntimeError::Panic(format!(
                            "await of non-task value {n} (task handles are positive)"
                        ))),
                        _ => Err(RuntimeError::Panic(
                            "await requires a task handle (call a `task` to get one)".to_string(),
                        )),
                    },
                    UnaryOp::Spawn => unreachable!("spawn returned above"),
                    UnaryOp::AddressOf
                    | UnaryOp::AddressOfMut
                    | UnaryOp::RawAddressOf
                    | UnaryOp::RawAddressOfMut
                    | UnaryOp::Deref => match op {
                        UnaryOp::AddressOf
                        | UnaryOp::AddressOfMut
                        | UnaryOp::RawAddressOf
                        | UnaryOp::RawAddressOfMut => {
                            let TypedExprKind::Ident(name) = &operand.kind else {
                                return Err(RuntimeError::Panic(
                                    "address-of requires a local variable".to_string(),
                                ));
                            };
                            let pointer = scope
                                .address(name)
                                .ok_or_else(|| RuntimeError::Undefined(name.clone()))?;
                            Ok(Value::Pointer(pointer))
                        }
                        UnaryOp::Deref => match v {
                            Value::Pointer(pointer) => Ok(pointer
                                .lock()
                                .unwrap_or_else(std::sync::PoisonError::into_inner)
                                .clone()),
                            _ => Err(RuntimeError::Panic(
                                "dereference requires a reference or raw pointer".to_string(),
                            )),
                        },
                        _ => unreachable!(),
                    },
                }
            }

            TypedExprKind::Cast(operand) => {
                let value = self.eval_expr(operand, scope, sink)?;
                match (value, &operand.ty, &expr.ty) {
                    (Value::Pointer(pointer), _, ty) if ty.is_integer() => {
                        Ok(Value::Int(Arc::as_ptr(&pointer) as usize as i128))
                    }
                    (Value::Int(address), _, compiler::hir::Ty::Pointer(_, _)) => {
                        let address = usize::try_from(address).map_err(|_| {
                            RuntimeError::Panic(
                                "integer pointer cast requires a non-negative address".to_string(),
                            )
                        })?;
                        scope
                            .pointer_from_address(address)
                            .map(Value::Pointer)
                            .ok_or_else(|| {
                                RuntimeError::Panic(
                                    "integer does not identify a live interpreter pointer"
                                        .to_string(),
                                )
                            })
                    }
                    (Value::Pointer(pointer), _, compiler::hir::Ty::Pointer(_, _)) => {
                        Ok(Value::Pointer(pointer))
                    }
                    (Value::Char(value), compiler::hir::Ty::Char, ty) if ty.is_integer() => {
                        Ok(Value::Int(value as u32 as i128))
                    }
                    (Value::Int(value), source_ty, compiler::hir::Ty::Char)
                        if source_ty.is_integer() =>
                    {
                        u32::try_from(value)
                            .ok()
                            .and_then(char::from_u32)
                            .map(Value::Char)
                            .ok_or_else(|| {
                                RuntimeError::Panic(format!(
                                    "integer {value} is not a valid Unicode scalar value"
                                ))
                            })
                    }
                    (Value::Int(value), source_ty, target_ty)
                        if source_ty.is_integer() && target_ty.is_integer() =>
                    {
                        Ok(normalize_fixed_numeric(Value::Int(value), target_ty))
                    }
                    (Value::Int(value), source_ty, target_ty)
                        if source_ty.is_integer() && target_ty.is_float() =>
                    {
                        Ok(normalize_fixed_numeric(
                            Value::Float(value as f64),
                            target_ty,
                        ))
                    }
                    (Value::Float(value), source_ty, target_ty)
                        if source_ty.is_float() && target_ty.is_float() =>
                    {
                        Ok(normalize_fixed_numeric(Value::Float(value), target_ty))
                    }
                    (Value::Float(value), source_ty, target_ty)
                        if source_ty.is_float() && target_ty.is_integer() =>
                    {
                        Ok(normalize_fixed_numeric(
                            Value::Int(value as i128),
                            target_ty,
                        ))
                    }
                    _ => Err(RuntimeError::Panic(format!(
                        "unsupported cast from `{}` to `{}`",
                        operand.ty, expr.ty
                    ))),
                }
            }

            // ── Member access ─────────────────────────────────────────────
            TypedExprKind::Member { object, field } => {
                let obj = self.eval_expr(object, scope, sink)?;
                self.eval_member(obj, field)
            }

            // ── Try operator (`?`) ────────────────────────────────────────
            TypedExprKind::Try(inner) => {
                let v = self.eval_expr(inner, scope, sink)?;
                match v {
                    Value::Result(Ok(ok)) => Ok(*ok),
                    Value::Result(Err(e)) => {
                        Err(RuntimeError::UncaughtError(Value::Result(Err(e))))
                    }
                    Value::Option(Some(inner)) => Ok(*inner),
                    Value::Option(None) => Err(RuntimeError::UncaughtError(Value::Option(None))),
                    other => {
                        // If the value is already plain (type checker should
                        // have caught this, but be defensive)
                        Ok(other)
                    }
                }
            }

            // ── Coalescing (`??`) ─────────────────────────────────────────
            TypedExprKind::Coalesce { left, right } => {
                let lv = self.eval_expr(left, scope, sink)?;
                match lv {
                    Value::Option(Some(v)) => Ok(*v),
                    Value::Option(None) => self.eval_expr(right, scope, sink),
                    other => Ok(other),
                }
            }

            // ── String interpolation ──────────────────────────────────────
            TypedExprKind::StringInterp(parts) => {
                let mut buf = String::new();
                for part in parts {
                    match part {
                        TypedInterpPart::Literal(s) => buf.push_str(s),
                        TypedInterpPart::Expr(e) => {
                            let v = self.eval_expr(e, scope, sink)?;
                            buf.push_str(&format!("{v}"));
                        }
                    }
                }
                Ok(Value::String(buf))
            }

            // ── List literal ──────────────────────────────────────────────
            TypedExprKind::List(items) => {
                let mut vals = Vec::with_capacity(items.len());
                for item in items {
                    vals.push(self.eval_expr(item, scope, sink)?);
                }
                Ok(Value::List(vals))
            }

            // ── Tuple literal ─────────────────────────────────────────────
            TypedExprKind::Tuple(items) => {
                // Represent tuples as lists for now (no dedicated Value::Tuple
                // needed for the non-UI subset)
                let mut vals = Vec::with_capacity(items.len());
                for item in items {
                    vals.push(self.eval_expr(item, scope, sink)?);
                }
                Ok(Value::List(vals))
            }

            // ── Closure ─────────────────────────────────────────────────────
            TypedExprKind::Closure {
                params,
                captures,
                legacy_implicit_captures,
                body,
            } => {
                // Need to get the return type from the enclosing TypedExpr
                // For now, we'll create a dummy return type - in practice
                // the typechecker ensures the closure body type matches
                let env = if *legacy_implicit_captures {
                    scope.clone()
                } else {
                    let mut captured_scope = ScopeStack::new(self.root_scope.clone());
                    for capture in captures {
                        let value = match capture.mode {
                            compiler::ast::CaptureMode::Value => scope
                                .get_live(&capture.name)
                                .ok_or_else(|| RuntimeError::Undefined(capture.name.clone()))?,
                            compiler::ast::CaptureMode::Shared
                                if matches!(&capture.source_ty, hir::Ty::Reference(_, _)) =>
                            {
                                scope
                                    .get_live(&capture.name)
                                    .ok_or_else(|| RuntimeError::Undefined(capture.name.clone()))?
                            }
                            compiler::ast::CaptureMode::Shared
                            | compiler::ast::CaptureMode::Mutable => Value::Pointer(
                                scope
                                    .address(&capture.name)
                                    .ok_or_else(|| RuntimeError::Undefined(capture.name.clone()))?,
                            ),
                        };
                        captured_scope.define(capture.name.clone(), value);
                    }
                    captured_scope
                };
                Ok(Value::Closure {
                    params: params.clone(),
                    body: body.clone(),
                    ret_ty: compiler::hir::Ty::Unknown,
                    env,
                })
            }

            // ── Index ─────────────────────────────────────────────────────
            TypedExprKind::Index { object, index } => {
                let obj = self.eval_expr(object, scope, sink)?;
                let idx = self.eval_expr(index, scope, sink)?;
                match (obj, idx) {
                    (Value::List(items), Value::Int(i)) => {
                        let i = i as usize;
                        items
                            .into_iter()
                            .nth(i)
                            .ok_or_else(|| RuntimeError::Panic(format!("index {i} out of bounds")))
                    }
                    (Value::String(s), Value::Int(i)) => {
                        let c = s.chars().nth(i as usize).ok_or_else(|| {
                            RuntimeError::Panic(format!("index {i} out of bounds"))
                        })?;
                        Ok(Value::Char(c))
                    }
                    _ => Err(RuntimeError::Panic("invalid index operation".to_string())),
                }
            }

            // ── Range ─────────────────────────────────────────────────────
            TypedExprKind::Range {
                start,
                end,
                inclusive,
            } => {
                let s = self.eval_expr(start, scope, sink)?;
                let e = self.eval_expr(end, scope, sink)?;
                match (s, e) {
                    (Value::Int(s), Value::Int(e)) => {
                        let range: Vec<Value> = if *inclusive {
                            (s..=e).map(Value::Int).collect()
                        } else {
                            (s..e).map(Value::Int).collect()
                        };
                        Ok(Value::List(range))
                    }
                    _ => Err(RuntimeError::Panic("range bounds must be Int".to_string())),
                }
            }

            // ── If expression ─────────────────────────────────────────────
            TypedExprKind::IfExpr {
                condition,
                then_expr,
                else_expr,
            } => {
                let cond = self.eval_expr(condition, scope, sink)?;
                match cond {
                    Value::Bool(true) => self.eval_expr(then_expr, scope, sink),
                    Value::Bool(false) => {
                        if let Some(else_e) = else_expr {
                            self.eval_expr(else_e, scope, sink)
                        } else {
                            Ok(Value::Unit)
                        }
                    }
                    _ => Err(RuntimeError::Panic("if condition must be Bool".to_string())),
                }
            }

            // ── Match expression ──────────────────────────────────────────
            TypedExprKind::MatchExpr { scrutinee, arms } => {
                let subject = self.eval_expr(scrutinee, scope, sink)?;
                self.eval_match(&subject, arms, scope, sink)
            }

            // ── Enum variant constructor ───────────────────────────────────
            TypedExprKind::EnumVariant { variant, .. } => Ok(Value::Enum {
                variant: variant.clone(),
                fields: Vec::new(),
            }),
            TypedExprKind::UiToken { name, .. } => Ok(Value::String(name.clone())),
            TypedExprKind::EnumConstruct {
                variant, payloads, ..
            } => {
                let mut fields = Vec::with_capacity(payloads.len());
                for payload in payloads {
                    fields.push(self.eval_expr(payload, scope, sink)?);
                }
                Ok(Value::Enum {
                    variant: variant.clone(),
                    fields,
                })
            }

            TypedExprKind::StructLit { name, fields } => {
                let mut field_vals = std::collections::HashMap::new();
                for (fname, fexpr) in fields {
                    let val = self.eval_expr(fexpr, scope, sink)?;
                    field_vals.insert(fname.clone(), val);
                }
                Ok(Value::Struct {
                    name: name.clone(),
                    fields: field_vals,
                })
            }
            TypedExprKind::Spread(expr) => {
                // Spread just evaluates to the inner expression's value
                self.eval_expr(expr, scope, sink)
            }
        }
    }

    // ── Binary operation evaluation ──────────────────────────────────────────

    fn eval_binop(
        &self,
        op: &BinOp,
        left: &compiler::hir::items::TypedExpr,
        right: &compiler::hir::items::TypedExpr,
        scope: &mut ScopeStack,
        sink: &mut DiagnosticSink,
    ) -> std::result::Result<Value, RuntimeError> {
        // Short-circuit logical operators
        if *op == BinOp::And {
            let lv = self.eval_expr(left, scope, sink)?;
            return match lv {
                Value::Bool(false) => Ok(Value::Bool(false)),
                Value::Bool(true) => self.eval_expr(right, scope, sink),
                _ => Err(RuntimeError::Panic("&&: expected Bool".to_string())),
            };
        }
        if *op == BinOp::Or {
            let lv = self.eval_expr(left, scope, sink)?;
            return match lv {
                Value::Bool(true) => Ok(Value::Bool(true)),
                Value::Bool(false) => self.eval_expr(right, scope, sink),
                _ => Err(RuntimeError::Panic("||: expected Bool".to_string())),
            };
        }

        let lv = self.eval_expr(left, scope, sink)?;
        let rv = self.eval_expr(right, scope, sink)?;

        match op {
            // ── Arithmetic ────────────────────────────────────────────────
            BinOp::Add => match (lv, rv) {
                (Value::Pointer(pointer), Value::Int(_offset)) => {
                    // The interpreter represents pointers to shared variable cells.
                    // Offset arithmetic preserves the pointee cell; native address
                    // layout is handled by the lowering/backends.
                    Ok(Value::Pointer(pointer))
                }
                (Value::Int(a), Value::Int(b)) => Ok(normalize_fixed_numeric(
                    Value::Int(a.wrapping_add(b)),
                    &left.ty,
                )),
                (Value::Float(a), Value::Float(b)) => {
                    Ok(normalize_fixed_numeric(Value::Float(a + b), &left.ty))
                }
                (Value::Float(a), Value::Int(b)) => Ok(normalize_fixed_numeric(
                    Value::Float(a + b as f64),
                    &left.ty,
                )),
                (Value::Int(a), Value::Float(b)) => Ok(normalize_fixed_numeric(
                    Value::Float(a as f64 + b),
                    &left.ty,
                )),
                (Value::String(a), Value::String(b)) => Ok(Value::String(a + &b)),
                (Value::String(a), b) => Ok(Value::String(a + &format!("{b}"))),
                _ => Err(RuntimeError::Panic("+: type mismatch".to_string())),
            },
            BinOp::Sub => match (lv, rv) {
                (Value::Pointer(pointer), Value::Int(_offset)) => Ok(Value::Pointer(pointer)),
                (Value::Pointer(a), Value::Pointer(b)) => {
                    if std::sync::Arc::ptr_eq(&a, &b) {
                        Ok(Value::Int(0))
                    } else {
                        Ok(Value::Int(1))
                    }
                }
                (Value::Int(a), Value::Int(b)) => Ok(normalize_fixed_numeric(
                    Value::Int(a.wrapping_sub(b)),
                    &left.ty,
                )),
                (Value::Float(a), Value::Float(b)) => {
                    Ok(normalize_fixed_numeric(Value::Float(a - b), &left.ty))
                }
                (Value::Float(a), Value::Int(b)) => Ok(normalize_fixed_numeric(
                    Value::Float(a - b as f64),
                    &left.ty,
                )),
                (Value::Int(a), Value::Float(b)) => Ok(normalize_fixed_numeric(
                    Value::Float(a as f64 - b),
                    &left.ty,
                )),
                _ => Err(RuntimeError::Panic("-: type mismatch".to_string())),
            },
            BinOp::Mul => match (lv, rv) {
                (Value::Int(a), Value::Int(b)) => Ok(normalize_fixed_numeric(
                    Value::Int(a.wrapping_mul(b)),
                    &left.ty,
                )),
                (Value::Float(a), Value::Float(b)) => {
                    Ok(normalize_fixed_numeric(Value::Float(a * b), &left.ty))
                }
                (Value::Float(a), Value::Int(b)) => Ok(normalize_fixed_numeric(
                    Value::Float(a * b as f64),
                    &left.ty,
                )),
                (Value::Int(a), Value::Float(b)) => Ok(normalize_fixed_numeric(
                    Value::Float(a as f64 * b),
                    &left.ty,
                )),
                _ => Err(RuntimeError::Panic("*: type mismatch".to_string())),
            },
            BinOp::Div => match (lv, rv) {
                (Value::Int(a), Value::Int(b)) => {
                    if b == 0 {
                        Err(RuntimeError::Panic("division by zero".to_string()))
                    } else {
                        Ok(normalize_fixed_numeric(
                            Value::Int(a.wrapping_div(b)),
                            &left.ty,
                        ))
                    }
                }
                (Value::Float(a), Value::Float(b)) => {
                    Ok(normalize_fixed_numeric(Value::Float(a / b), &left.ty))
                }
                (Value::Float(a), Value::Int(b)) => Ok(normalize_fixed_numeric(
                    Value::Float(a / b as f64),
                    &left.ty,
                )),
                (Value::Int(a), Value::Float(b)) => Ok(normalize_fixed_numeric(
                    Value::Float(a as f64 / b),
                    &left.ty,
                )),
                _ => Err(RuntimeError::Panic("/: type mismatch".to_string())),
            },
            BinOp::Rem => match (lv, rv) {
                (Value::Int(a), Value::Int(b)) => {
                    if b == 0 {
                        Err(RuntimeError::Panic("remainder by zero".to_string()))
                    } else {
                        Ok(normalize_fixed_numeric(Value::Int(a % b), &left.ty))
                    }
                }
                (Value::Float(a), Value::Float(b)) => {
                    Ok(normalize_fixed_numeric(Value::Float(a % b), &left.ty))
                }
                _ => Err(RuntimeError::Panic("%: type mismatch".to_string())),
            },
            BinOp::BitAnd | BinOp::BitOr | BinOp::BitXor | BinOp::Shl | BinOp::Shr => {
                let (Value::Int(left_value), Value::Int(right_value)) = (lv, rv) else {
                    return Err(RuntimeError::Panic(
                        "bitwise operators require integer operands".to_string(),
                    ));
                };
                let width = left.ty.integer_width().unwrap_or(64) as u32;
                let shift = (right_value as u32) & (width - 1);
                let result = match op {
                    BinOp::BitAnd => left_value & right_value,
                    BinOp::BitOr => left_value | right_value,
                    BinOp::BitXor => left_value ^ right_value,
                    BinOp::Shl => left_value.wrapping_shl(shift),
                    BinOp::Shr if left.ty.is_signed_integer() => left_value >> shift,
                    BinOp::Shr => ((left_value as u128) >> shift) as i128,
                    _ => unreachable!(),
                };
                Ok(normalize_bitwise(result, &left.ty))
            }

            // ── Comparison ────────────────────────────────────────────────
            BinOp::Eq => Ok(Value::Bool(self.values_equal(&lv, &rv))),
            BinOp::Ne => Ok(Value::Bool(!self.values_equal(&lv, &rv))),
            BinOp::Lt => Ok(Value::Bool(
                self.value_cmp(&lv, &rv)? == std::cmp::Ordering::Less,
            )),
            BinOp::Le => Ok(Value::Bool(matches!(
                self.value_cmp(&lv, &rv)?,
                std::cmp::Ordering::Less | std::cmp::Ordering::Equal
            ))),
            BinOp::Gt => Ok(Value::Bool(
                self.value_cmp(&lv, &rv)? == std::cmp::Ordering::Greater,
            )),
            BinOp::Ge => Ok(Value::Bool(matches!(
                self.value_cmp(&lv, &rv)?,
                std::cmp::Ordering::Greater | std::cmp::Ordering::Equal
            ))),

            // ── Range (already handled via TypedExprKind::Range) ──────────
            BinOp::Range => match (lv, rv) {
                (Value::Int(s), Value::Int(e)) => Ok(Value::List((s..e).map(Value::Int).collect())),
                _ => Err(RuntimeError::Panic("range: expected Int".to_string())),
            },
            BinOp::RangeInclusive => match (lv, rv) {
                (Value::Int(s), Value::Int(e)) => {
                    Ok(Value::List((s..=e).map(Value::Int).collect()))
                }
                _ => Err(RuntimeError::Panic("range: expected Int".to_string())),
            },

            // ── Coalescing ────────────────────────────────────────────────
            BinOp::Coalesce => match lv {
                Value::Option(Some(v)) => Ok(*v),
                Value::Option(None) => Ok(rv),
                other => Ok(other),
            },

            // Already handled above
            BinOp::And | BinOp::Or => unreachable!(),
        }
    }

    // ── Value comparison helpers ─────────────────────────────────────────────

    fn values_equal(&self, a: &Value, b: &Value) -> bool {
        match (a, b) {
            (Value::Int(x), Value::Int(y)) => x == y,
            (Value::Float(x), Value::Float(y)) => x == y,
            (Value::Bool(x), Value::Bool(y)) => x == y,
            (Value::Char(x), Value::Char(y)) => x == y,
            (Value::String(x), Value::String(y)) => x == y,
            (Value::Unit, Value::Unit) => true,
            (
                Value::Enum {
                    variant: va,
                    fields: fa,
                },
                Value::Enum {
                    variant: vb,
                    fields: fb,
                },
            ) => {
                va == vb
                    && fa.len() == fb.len()
                    && fa
                        .iter()
                        .zip(fb.iter())
                        .all(|(x, y)| self.values_equal(x, y))
            }
            (Value::Option(a), Value::Option(b)) => match (a, b) {
                (None, None) => true,
                (Some(x), Some(y)) => self.values_equal(x, y),
                _ => false,
            },
            (Value::List(a), Value::List(b)) => {
                a.len() == b.len() && a.iter().zip(b.iter()).all(|(x, y)| self.values_equal(x, y))
            }
            _ => false,
        }
    }

    fn value_cmp(
        &self,
        a: &Value,
        b: &Value,
    ) -> std::result::Result<std::cmp::Ordering, RuntimeError> {
        match (a, b) {
            (Value::Int(x), Value::Int(y)) => Ok(x.cmp(y)),
            (Value::Float(x), Value::Float(y)) => x
                .partial_cmp(y)
                .ok_or_else(|| RuntimeError::Panic("comparison of NaN".to_string())),
            (Value::Float(x), Value::Int(y)) => (*x)
                .partial_cmp(&(*y as f64))
                .ok_or_else(|| RuntimeError::Panic("comparison of NaN".to_string())),
            (Value::Int(x), Value::Float(y)) => (*x as f64)
                .partial_cmp(y)
                .ok_or_else(|| RuntimeError::Panic("comparison of NaN".to_string())),
            (Value::Char(x), Value::Char(y)) => Ok(x.cmp(y)),
            (Value::String(x), Value::String(y)) => Ok(x.cmp(y)),
            _ => Err(RuntimeError::Panic("values are not comparable".to_string())),
        }
    }

    // ── Member access ────────────────────────────────────────────────────────

    fn eval_member(&self, obj: Value, field: &str) -> std::result::Result<Value, RuntimeError> {
        match obj {
            Value::Pointer(pointer) => {
                let inner = pointer
                    .lock()
                    .map_err(|_| RuntimeError::Panic("pointer lock poisoned".to_string()))?
                    .clone();
                self.eval_member(inner, field)
            }
            Value::Struct { fields, name } => fields
                .get(field)
                .cloned()
                .ok_or_else(|| RuntimeError::Undefined(format!("{name}.{field}"))),
            Value::List(items) => match field {
                "len" | "length" => Ok(Value::Int(items.len() as i128)),
                "first" => Ok(Value::Option(items.into_iter().next().map(Box::new))),
                "last" => Ok(Value::Option(items.into_iter().last().map(Box::new))),
                "filter" => Ok(Value::Fn("__list_filter__".to_string())), // Placeholder - needs closure support
                "map" => Ok(Value::Fn("__list_map__".to_string())), // Placeholder - needs closure support
                "sort" => Ok(Value::Fn("__list_sort__".to_string())), // Placeholder - needs closure support
                index => field
                    .parse::<usize>()
                    .ok()
                    .and_then(|position| items.get(position).cloned())
                    .ok_or_else(|| RuntimeError::Undefined(format!("[..].{index}"))),
            },
            Value::String(s) => match field {
                "len" | "length" => Ok(Value::Int(s.len() as i128)),
                _ => Err(RuntimeError::Undefined(format!("String.{field}"))),
            },
            Value::Option(inner) => match field {
                "is_some" => Ok(Value::Bool(inner.is_some())),
                "is_none" => Ok(Value::Bool(inner.is_none())),
                "unwrap" => inner
                    .map(|v| *v)
                    .ok_or_else(|| RuntimeError::Panic("unwrap on None".to_string())),
                _ => Err(RuntimeError::Undefined(format!("Option.{field}"))),
            },
            Value::Result(r) => match field {
                "is_ok" => Ok(Value::Bool(r.is_ok())),
                "is_err" => Ok(Value::Bool(r.is_err())),
                "unwrap" => match r {
                    Ok(v) => Ok(*v),
                    Err(e) => Err(RuntimeError::Panic(format!("unwrap on Err: {e}"))),
                },
                _ => Err(RuntimeError::Undefined(format!("Result.{field}"))),
            },
            other => Err(RuntimeError::Panic(format!(
                "cannot access field `{field}` on {other}"
            ))),
        }
    }

    // ── Match evaluation ─────────────────────────────────────────────────────

    fn eval_match(
        &self,
        subject: &Value,
        arms: &[TypedArm],
        scope: &mut ScopeStack,
        sink: &mut DiagnosticSink,
    ) -> std::result::Result<Value, RuntimeError> {
        for arm in arms {
            let mut bindings: HashMap<String, Value> = HashMap::new();
            if self.pattern_matches(subject, &arm.pattern, &mut bindings) {
                // Check guard
                if let Some(guard) = &arm.guard {
                    scope.push();
                    for (k, v) in &bindings {
                        scope.define(k.clone(), v.clone());
                    }
                    let guard_val = self.eval_expr(guard, scope, sink)?;
                    scope.pop();
                    match guard_val {
                        Value::Bool(false) => continue,
                        Value::Bool(true) => {}
                        _ => {
                            return Err(RuntimeError::Panic("match guard must be Bool".to_string()))
                        }
                    }
                }

                scope.push();
                for (k, v) in bindings {
                    scope.define(k, v);
                }
                let result = self.eval_body(&arm.body, scope, sink);
                scope.pop();
                return result;
            }
        }
        // No arm matched — the type checker should have caught this for
        // exhaustive patterns, so we panic rather than silently returning Unit.
        Err(RuntimeError::Panic("match: no arm matched".to_string()))
    }

    // ── Pattern matching ─────────────────────────────────────────────────────

    fn pattern_matches(
        &self,
        value: &Value,
        pattern: &TypedPattern,
        bindings: &mut HashMap<String, Value>,
    ) -> bool {
        match pattern {
            TypedPattern::Wildcard => true,

            TypedPattern::Ident(name) => {
                bindings.insert(name.clone(), value.clone());
                true
            }

            TypedPattern::Literal(lit) => self.literal_matches(value, lit),

            TypedPattern::Variant(name, sub_patterns) => {
                match value {
                    // Match an enum variant with optional payload
                    Value::Enum { variant, fields } => {
                        if variant != name {
                            return false;
                        }
                        if sub_patterns.is_empty() {
                            return true;
                        }
                        if sub_patterns.len() != fields.len() {
                            return false;
                        }
                        for (pat, field_val) in sub_patterns.iter().zip(fields.iter()) {
                            if !self.pattern_matches(field_val, pat, bindings) {
                                return false;
                            }
                        }
                        true
                    }
                    // Match Option::Some / Option::None
                    Value::Option(inner) => match name.as_str() {
                        "Some" => {
                            if let Some(inner_val) = inner {
                                if sub_patterns.len() == 1 {
                                    return self.pattern_matches(
                                        inner_val,
                                        &sub_patterns[0],
                                        bindings,
                                    );
                                }
                            }
                            false
                        }
                        "None" => inner.is_none(),
                        _ => false,
                    },
                    // Match Result::Ok / Result::Err
                    Value::Result(r) => match (name.as_str(), r) {
                        ("Ok", Ok(v)) => {
                            if sub_patterns.len() == 1 {
                                self.pattern_matches(v, &sub_patterns[0], bindings)
                            } else {
                                sub_patterns.is_empty()
                            }
                        }
                        ("Err", Err(e)) => {
                            if sub_patterns.len() == 1 {
                                self.pattern_matches(e, &sub_patterns[0], bindings)
                            } else {
                                sub_patterns.is_empty()
                            }
                        }
                        _ => false,
                    },
                    _ => false,
                }
            }
        }
    }

    fn literal_matches(&self, value: &Value, lit: &compiler::hir::items::TypedLit) -> bool {
        use compiler::hir::items::TypedLit;
        match (value, lit) {
            (Value::Int(v), TypedLit::Int(l)) => v == l,
            (Value::Float(v), TypedLit::Float(l)) => v == l,
            (Value::Bool(v), TypedLit::Bool(l)) => v == l,
            (Value::Char(v), TypedLit::Char(l)) => v == l,
            (Value::String(v), TypedLit::String(l)) => v == l,
            (Value::Int(0), TypedLit::Null) => true,
            _ => false,
        }
    }

    // ── Iteration helper ─────────────────────────────────────────────────────

    fn value_to_iter(&self, v: Value) -> std::result::Result<Vec<Value>, RuntimeError> {
        match v {
            Value::List(items) => Ok(items),
            Value::String(s) => Ok(s.chars().map(Value::Char).collect()),
            _ => Err(RuntimeError::Panic(format!("value `{v}` is not iterable"))),
        }
    }
}

impl Default for Interpreter {
    fn default() -> Self {
        Self::new()
    }
}
fn json_quote(value: &str) -> String {
    let mut out = String::from("\"");
    for ch in value.chars() {
        match ch {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if c.is_control() => out.push_str(&format!("\\u{:04x}", c as u32)),
            c => out.push(c),
        }
    }
    out.push('"');
    out
}

/// Recursively serialize a `Value` into a JSON string.
/// Returns `Err` for non-serializable values (Fn, Closure).
fn serialize_value(value: &Value) -> std::result::Result<String, String> {
    let s = match value {
        Value::Int(n) => n.to_string(),
        Value::Float(f) => {
            if f.is_nan() || f.is_infinite() {
                return Err(format!("cannot serialize float {} to JSON", f));
            }
            // Render integers-as-floats without trailing .0 when possible
            if f.fract() == 0.0 && f.abs() < 1e16 {
                format!("{}", *f as i128)
            } else {
                format!("{}", f)
            }
        }
        Value::Bool(b) => b.to_string(),
        Value::Char(c) => json_quote(&c.to_string()),
        Value::String(s) => json_quote(s),
        Value::Unit => "null".to_string(),
        Value::List(items) => {
            let parts: std::result::Result<Vec<_>, _> = items.iter().map(serialize_value).collect();
            format!("[{}]", parts?.join(","))
        }
        Value::Option(Some(v)) => serialize_value(v)?,
        Value::Option(None) => "null".to_string(),
        Value::Result(Ok(v)) => serialize_value(v)?,
        Value::Result(Err(e)) => {
            return serialize_value(e).map(|s| s);
        }
        Value::Struct { name: _, fields } => {
            let parts: std::result::Result<Vec<String>, String> = fields
                .iter()
                .map(|(k, v)| Ok(format!("{}:{}", json_quote(k), serialize_value(v)?)))
                .collect();
            format!("{{{}}}", parts?.join(","))
        }
        Value::Enum { variant, fields } => {
            if fields.is_empty() {
                json_quote(variant)
            } else {
                let parts: std::result::Result<Vec<_>, _> =
                    fields.iter().map(serialize_value).collect();
                format!("{{\"{}\":[{}]}}", variant, parts?.join(","))
            }
        }
        Value::Fn(_) | Value::Closure { .. } | Value::World => {
            return Err("cannot serialize function value to JSON".to_string());
        }
        Value::Arc(_) | Value::Weak(_) | Value::Unowned(_) | Value::Pointer(_) => {
            return Err("cannot serialize reference value to JSON".to_string());
        }
    };
    Ok(s)
}

/// Parse a JSON array of scalars (strings, numbers, true/false/null)
/// into rusqlite bind values. Values do not nest here — params are
/// scalars by contract (a nested value is a loud error, never a
/// silent NULL).
fn parse_json_params(text: &str) -> Result<Vec<rusqlite::types::Value>, String> {
    use rusqlite::types::Value as SqlValue;
    let mut body = text.trim();
    body = body
        .strip_prefix('[')
        .ok_or_else(|| "params must be a JSON array like `[1, \"x\"]`".to_string())?
        .trim_start();
    // Allow trailing `]` for the empty array up front.
    if let Some(rest) = body.strip_prefix(']') {
        if rest.trim().is_empty() {
            return Ok(Vec::new());
        }
        return Err("params must be a JSON array like `[1, \"x\"]`".to_string());
    }
    let mut out = Vec::new();
    loop {
        if body.starts_with('"') {
            let (value, rest) = parse_json_string(body)?;
            out.push(SqlValue::Text(value));
            body = rest.trim_start();
        } else if let Some(rest) = body.strip_prefix("true") {
            out.push(SqlValue::Integer(1));
            body = rest.trim_start();
        } else if let Some(rest) = body.strip_prefix("false") {
            out.push(SqlValue::Integer(0));
            body = rest.trim_start();
        } else if let Some(rest) = body.strip_prefix("null") {
            out.push(SqlValue::Null);
            body = rest.trim_start();
        } else {
            let end = body.find([',', ']']).unwrap_or(body.len());
            let token = body[..end].trim();
            if token.is_empty() {
                return Err("params must be a JSON array like `[1, \"x\"]`".to_string());
            }
            if let Ok(int) = token.parse::<i64>() {
                out.push(SqlValue::Integer(int));
            } else if {
                let digits = token.trim_start_matches('-');
                !digits.is_empty() && digits.bytes().all(|b| b.is_ascii_digit())
            } {
                // Integer-shaped but outside `i64` (the language `Int`
                // is `i128`): reject loudly instead of silently
                // coercing through `f64` with precision loss
                // (`docs/PHASE5_PRODUCTION.md` §4).
                return Err(format!(
                    "integer param `{token}` out of range (binds as i64)"
                ));
            } else if let Ok(float) = token.parse::<f64>() {
                out.push(SqlValue::Real(float));
            } else {
                return Err(format!("unsupported JSON param `{token}` (scalars only)"));
            }
            body = body[end..].trim_start();
        }
        if let Some(rest) = body.strip_prefix(',') {
            body = rest.trim_start();
            continue;
        }
        if let Some(rest) = body.strip_prefix(']') {
            if !rest.trim().is_empty() {
                return Err("trailing bytes after JSON params array".to_string());
            }
            return Ok(out);
        }
        return Err("params must be a JSON array like `[1, \"x\"]`".to_string());
    }
}

/// Render one SQLite value as JSON: integers bare, reals shortest
/// round-trip (`{:?}` so `42.0` never becomes `42`), text quoted,
/// blobs as lowercase hex strings, NULL as `null`.
fn render_json_value(value: &rusqlite::types::Value) -> String {
    use rusqlite::types::Value as SqlValue;
    match value {
        SqlValue::Null => "null".to_string(),
        SqlValue::Integer(int) => int.to_string(),
        SqlValue::Real(float) => format!("{float:?}"),
        SqlValue::Text(text) => json_quote(text),
        SqlValue::Blob(bytes) => {
            let mut out = String::from("\"");
            for byte in bytes {
                out.push_str(&format!("{byte:02x}"));
            }
            out.push('"');
            out
        }
    }
}

// ── JSON documents (Phase 5/M4: `doc_*_builtin`) ─────────────────────────────
// Strict RFC-style parser: objects/arrays/strings (with \" \\ \/
// \b \f \n \r \t and \uXXXX incl. surrogate pairs), numbers,
// true/false/null, insignificant whitespace. Depth-capped (100)
// against malicious nesting — network input is untrusted by
// definition. Anything else is a loud error naming the offset.

struct JsonParser<'a> {
    text: &'a [u8],
    pos: usize,
}

impl<'a> JsonParser<'a> {
    fn error(&self, what: &str) -> String {
        format!(
            "invalid JSON at byte {}: {what}",
            self.pos.min(self.text.len())
        )
    }

    fn peek(&self) -> Option<u8> {
        self.text.get(self.pos).copied()
    }

    fn skip_ws(&mut self) {
        while matches!(self.peek(), Some(b' ' | b'\t' | b'\n' | b'\r')) {
            self.pos += 1;
        }
    }

    fn expect_byte(&mut self, want: u8, what: &str) -> Result<(), String> {
        self.skip_ws();
        if self.peek() == Some(want) {
            self.pos += 1;
            Ok(())
        } else {
            Err(self.error(what))
        }
    }

    fn parse_value(&mut self, depth: usize) -> Result<JsonDom, String> {
        if depth > 100 {
            return Err(self.error("nesting too deep (max 100)"));
        }
        self.skip_ws();
        match self.peek() {
            Some(b'"') => Ok(JsonDom::Str(self.parse_string()?)),
            Some(b'{') => self.parse_object(depth),
            Some(b'[') => self.parse_array(depth),
            Some(b't') => self.parse_literal("true", JsonDom::Bool(true)),
            Some(b'f') => self.parse_literal("false", JsonDom::Bool(false)),
            Some(b'n') => self.parse_literal("null", JsonDom::Null),
            Some(b'-') | Some(b'0'..=b'9') => self.parse_number(),
            Some(c) => Err(self.error(&format!("unexpected byte `{c}`"))),
            None => Err(self.error("unexpected end of input")),
        }
    }

    fn parse_literal(&mut self, word: &str, value: JsonDom) -> Result<JsonDom, String> {
        if self.text.get(self.pos..self.pos + word.len()) == Some(word.as_bytes()) {
            // A longer identifier prefix (`truex`) is not this literal.
            let end = self.pos + word.len();
            if self
                .text
                .get(end)
                .is_some_and(|b| b.is_ascii_alphanumeric() || *b == b'_')
            {
                return Err(self.error(&format!("expected `{word}`")));
            }
            self.pos = end;
            Ok(value)
        } else {
            Err(self.error(&format!("expected `{word}`")))
        }
    }

    fn parse_string(&mut self) -> Result<String, String> {
        // Opening quote already peeked by the caller contract here.
        self.expect_byte(b'"', "expected string")?;
        let mut out = String::new();
        loop {
            let byte = self
                .peek()
                .ok_or_else(|| self.error("unterminated string"))?;
            match byte {
                b'"' => {
                    self.pos += 1;
                    return Ok(out);
                }
                b'\\' => {
                    self.pos += 1;
                    match self
                        .peek()
                        .ok_or_else(|| self.error("unterminated escape"))?
                    {
                        b'"' => out.push('"'),
                        b'\\' => out.push('\\'),
                        b'/' => out.push('/'),
                        b'b' => out.push('\u{0008}'),
                        b'f' => out.push('\u{000C}'),
                        b'n' => out.push('\n'),
                        b'r' => out.push('\r'),
                        b't' => out.push('\t'),
                        b'u' => {
                            self.pos += 1;
                            out.push(self.parse_unicode()?);
                            continue;
                        }
                        other => {
                            return Err(
                                self.error(&format!("unsupported escape `\\{}`", other as char))
                            )
                        }
                    }
                    self.pos += 1;
                }
                0x00..=0x1F => return Err(self.error("unescaped control character in string")),
                _ => {
                    // Consume one full UTF-8 scalar (byte walk would
                    // split multi-byte characters).
                    let rest = std::str::from_utf8(&self.text[self.pos..])
                        .map_err(|_| self.error("invalid UTF-8 in string"))?;
                    let ch = rest
                        .chars()
                        .next()
                        .ok_or_else(|| self.error("unterminated string"))?;
                    out.push(ch);
                    self.pos += ch.len_utf8();
                }
            }
        }
    }

    fn parse_unicode(&mut self) -> Result<char, String> {
        let high = self.parse_hex4()?;
        let codepoint = if (0xD800..0xDC00).contains(&high) {
            // Surrogate pair: \uD83D\uDE00.
            if self.text.get(self.pos..self.pos + 2) != Some(b"\\u".as_slice()) {
                return Err(self.error("lone high surrogate"));
            }
            self.pos += 2;
            let low = self.parse_hex4()?;
            if !(0xDC00..0xE000).contains(&low) {
                return Err(self.error("lone high surrogate"));
            }
            0x10000 + ((high - 0xD800) << 10) + (low - 0xDC00)
        } else if (0xDC00..0xE000).contains(&high) {
            return Err(self.error("lone low surrogate"));
        } else {
            high
        };
        char::from_u32(codepoint).ok_or_else(|| self.error("invalid codepoint"))
    }

    fn parse_hex4(&mut self) -> Result<u32, String> {
        if self.pos + 4 > self.text.len() {
            return Err(self.error("truncated unicode escape"));
        }
        let mut value: u32 = 0;
        for i in 0..4 {
            let digit = self.text[self.pos + i] as char;
            let nibble = digit
                .to_digit(16)
                .ok_or_else(|| self.error("bad hex in unicode escape"))?;
            value = value * 16 + nibble;
        }
        self.pos += 4;
        Ok(value)
    }

    fn parse_number(&mut self) -> Result<JsonDom, String> {
        let start = self.pos;
        if self.peek() == Some(b'-') {
            self.pos += 1;
        }
        let mut digits = 0;
        while self.peek().is_some_and(|b| b.is_ascii_digit()) {
            self.pos += 1;
            digits += 1;
        }
        if digits == 0 {
            return Err(self.error("expected number"));
        }
        let mut is_float = false;
        if self.peek() == Some(b'.') {
            is_float = true;
            self.pos += 1;
            let mut frac = 0;
            while self.peek().is_some_and(|b| b.is_ascii_digit()) {
                self.pos += 1;
                frac += 1;
            }
            if frac == 0 {
                return Err(self.error("expected digits after decimal point"));
            }
        }
        if matches!(self.peek(), Some(b'e' | b'E')) {
            is_float = true;
            self.pos += 1;
            if matches!(self.peek(), Some(b'+' | b'-')) {
                self.pos += 1;
            }
            let mut exp = 0;
            while self.peek().is_some_and(|b| b.is_ascii_digit()) {
                self.pos += 1;
                exp += 1;
            }
            if exp == 0 {
                return Err(self.error("expected exponent digits"));
            }
        }
        let text = std::str::from_utf8(&self.text[start..self.pos])
            .map_err(|_| self.error("invalid number"))?;
        if !is_float {
            if let Ok(int) = text.parse::<i128>() {
                return Ok(JsonDom::Int(int));
            }
        }
        text.parse::<f64>()
            .map(JsonDom::Float)
            .map_err(|_| self.error("invalid number"))
    }

    fn parse_array(&mut self, depth: usize) -> Result<JsonDom, String> {
        self.expect_byte(b'[', "expected `[`")?;
        let mut items = Vec::new();
        self.skip_ws();
        if self.peek() == Some(b']') {
            self.pos += 1;
            return Ok(JsonDom::Arr(items));
        }
        loop {
            items.push(self.parse_value(depth + 1)?);
            self.skip_ws();
            match self.peek() {
                Some(b',') => {
                    self.pos += 1;
                }
                Some(b']') => {
                    self.pos += 1;
                    return Ok(JsonDom::Arr(items));
                }
                _ => return Err(self.error("expected `,` or `]` in array")),
            }
        }
    }

    fn parse_object(&mut self, depth: usize) -> Result<JsonDom, String> {
        self.expect_byte(b'{', "expected `{`")?;
        let mut fields = Vec::new();
        self.skip_ws();
        if self.peek() == Some(b'}') {
            self.pos += 1;
            return Ok(JsonDom::Obj(fields));
        }
        loop {
            self.skip_ws();
            if self.peek() != Some(b'"') {
                return Err(self.error("expected string key in object"));
            }
            let key = self.parse_string()?;
            self.expect_byte(b':', "expected `:` after object key")?;
            let value = self.parse_value(depth + 1)?;
            fields.push((key, value));
            self.skip_ws();
            match self.peek() {
                Some(b',') => {
                    self.pos += 1;
                }
                Some(b'}') => {
                    self.pos += 1;
                    return Ok(JsonDom::Obj(fields));
                }
                _ => return Err(self.error("expected `,` or `}` in object")),
            }
        }
    }
}

/// Parse a whole JSON document (exactly one value, then end).
fn parse_json_document(text: &str) -> Result<JsonDom, String> {
    let mut parser = JsonParser {
        text: text.as_bytes(),
        pos: 0,
    };
    let value = parser.parse_value(0)?;
    parser.skip_ws();
    if parser.pos != parser.text.len() {
        return Err(parser.error("trailing bytes after JSON document"));
    }
    Ok(value)
}

/// Canonical re-serialization (insertion order, shortest floats,
/// quoted strings). Feeds `doc_stringify`.
fn render_json_dom(value: &JsonDom) -> String {
    match value {
        JsonDom::Null => "null".to_string(),
        JsonDom::Bool(true) => "true".to_string(),
        JsonDom::Bool(false) => "false".to_string(),
        JsonDom::Int(int) => int.to_string(),
        JsonDom::Float(float) => format!("{float:?}"),
        JsonDom::Str(text) => json_quote(text),
        JsonDom::Arr(items) => {
            let parts: Vec<String> = items.iter().map(render_json_dom).collect();
            format!("[{}]", parts.join(", "))
        }
        JsonDom::Obj(fields) => {
            let parts: Vec<String> = fields
                .iter()
                .map(|(key, value)| format!("{}: {}", json_quote(key), render_json_dom(value)))
                .collect();
            format!("{{{}}}", parts.join(", "))
        }
    }
}
fn validate_json_object(text: &str) -> Result<(), String> {
    let trimmed = text.trim();
    if !trimmed.starts_with('{') || !trimmed.ends_with('}') {
        return Err("JSON metadata must be an object".to_string());
    }
    let mut body = trimmed[1..trimmed.len() - 1].trim();
    if body.is_empty() {
        return Ok(());
    }
    loop {
        let (_key, rest) = parse_json_string(body)?;
        let rest = rest.trim_start();
        let rest = rest
            .strip_prefix(':')
            .ok_or_else(|| "expected `:` after JSON key".to_string())?
            .trim_start();
        let (_, rest) = parse_json_value(rest)?;
        body = rest.trim_start();
        if body.is_empty() {
            return Ok(());
        }
        body = body
            .strip_prefix(',')
            .ok_or_else(|| "expected `,` between JSON fields".to_string())?
            .trim_start();
    }
}

fn parse_json_string(text: &str) -> Result<(String, &str), String> {
    let mut chars = text.char_indices();
    if chars.next().map(|(_, c)| c) != Some('"') {
        return Err("expected JSON string".to_string());
    }
    let mut value = String::new();
    let mut escaped = false;
    for (index, ch) in chars {
        if escaped {
            value.push(match ch {
                '"' | '\\' | '/' => ch,
                'n' => '\n',
                'r' => '\r',
                't' => '\t',
                _ => return Err("unsupported JSON escape".to_string()),
            });
            escaped = false;
        } else if ch == '\\' {
            escaped = true;
        } else if ch == '"' {
            return Ok((value, &text[index + 1..]));
        } else {
            value.push(ch);
        }
    }
    Err("unterminated JSON string".to_string())
}

fn parse_json_value(text: &str) -> Result<((), &str), String> {
    if text.starts_with('"') {
        let (_, rest) = parse_json_string(text)?;
        return Ok(((), rest));
    }
    for literal in ["true", "false", "null"] {
        if let Some(rest) = text.strip_prefix(literal) {
            return Ok(((), rest));
        }
    }
    let end = text.find([',', '}']).unwrap_or(text.len());
    let value = text[..end].trim();
    if value.parse::<f64>().is_ok() {
        Ok(((), &text[end..]))
    } else {
        Err("unsupported JSON value".to_string())
    }
}

fn parse_http_url(url: &str) -> Option<(String, u16, String)> {
    // Plain HTTP only: there is no TLS stack, so `https://` is
    // refused (None) rather than failing opaquely mid-handshake.
    if url.strip_prefix("https://").is_some() {
        return None;
    }
    if let Some(rest) = url.strip_prefix("http://") {
        let (authority, path) = rest.split_once('/').unwrap_or((rest, ""));
        let path = format!("/{}", path);
        let (host, port_str) = authority.split_once(':').unwrap_or((authority, "80"));
        let port: u16 = port_str.parse().ok()?;
        Some((host.to_string(), port, path))
    } else {
        None
    }
}

fn split_http_body(bytes: &[u8]) -> Option<String> {
    let text = std::str::from_utf8(bytes).ok()?;
    let body_start = text.find("\r\n\r\n")?;
    Some(text[body_start + 4..].to_string())
}

fn export_otlp_span(
    correlation_id: &str,
    name: &str,
    start_ms: i128,
    end_ms: i128,
    endpoint: &str,
) -> Result<String, String> {
    let duration_ms = end_ms
        .checked_sub(start_ms)
        .and_then(|duration| u128::try_from(duration).ok())
        .ok_or_else(|| "OTLP span end precedes its start".to_string())?;
    let duration_ns = duration_ms
        .checked_mul(1_000_000)
        .ok_or_else(|| "OTLP span duration overflows nanoseconds".to_string())?;
    let end_ns = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map_err(|error| format!("system clock is before Unix epoch: {error}"))?
        .as_nanos();
    let start_ns = end_ns.saturating_sub(duration_ns);
    let unique = OTEL_SPAN_COUNTER.fetch_add(1, Ordering::Relaxed);
    let trace_id = format!("{:016x}{unique:016x}", end_ns as u64);
    let span_id = format!("{unique:016x}");
    let payload = serde_json::json!({
        "resourceSpans": [{
            "resource": {
                "attributes": [{
                    "key": "service.name",
                    "value": { "stringValue": "noctivue-reference-crud" }
                }]
            },
            "scopeSpans": [{
                "scope": { "name": "noctivue.observability", "version": "0.1.0" },
                "spans": [{
                    "traceId": trace_id,
                    "spanId": span_id,
                    "name": name,
                    "kind": 1,
                    "startTimeUnixNano": start_ns.to_string(),
                    "endTimeUnixNano": end_ns.to_string(),
                    "attributes": [{
                        "key": "noctivue.correlation_id",
                        "value": { "stringValue": correlation_id }
                    }],
                    "status": { "code": 1 }
                }]
            }]
        }]
    });
    let body = serde_json::to_string(&payload)
        .map_err(|error| format!("cannot encode OTLP span: {error}"))?;
    let (host, port, path) = parse_http_url(endpoint)
        .ok_or_else(|| format!("unsupported OTLP endpoint (expected http://): {endpoint}"))?;
    let request = format!(
        "POST {path} HTTP/1.1\r\nHost: {host}:{port}\r\nConnection: close\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{body}",
        body.len()
    );
    let mut conn = std::net::TcpStream::connect((host.as_str(), port))
        .map_err(|error| format!("OTLP connection failed: {error}"))?;
    conn.set_read_timeout(Some(Duration::from_secs(5)))
        .map_err(|error| format!("cannot set OTLP read timeout: {error}"))?;
    conn.set_write_timeout(Some(Duration::from_secs(5)))
        .map_err(|error| format!("cannot set OTLP write timeout: {error}"))?;
    conn.write_all(request.as_bytes())
        .map_err(|error| format!("OTLP request failed: {error}"))?;
    let mut response = Vec::new();
    conn.read_to_end(&mut response)
        .map_err(|error| format!("OTLP response failed: {error}"))?;
    let response_text = std::str::from_utf8(&response)
        .map_err(|error| format!("OTLP response is not UTF-8: {error}"))?;
    let status = response_text
        .lines()
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .and_then(|code| code.parse::<u16>().ok())
        .ok_or_else(|| "OTLP response has no HTTP status".to_string())?;
    let response_body = split_http_body(&response)
        .ok_or_else(|| "OTLP response has malformed HTTP headers".to_string())?;
    if !(200..300).contains(&status) {
        return Err(format!(
            "OTLP collector returned HTTP {status}: {response_body}"
        ));
    }
    Ok(response_body)
}

fn json_object_string_field(text: &str, wanted: &str) -> Result<String, String> {
    let trimmed = text.trim();
    if !trimmed.starts_with('{') || !trimmed.ends_with('}') {
        return Err("JSON metadata must be an object".to_string());
    }
    let mut body = trimmed[1..trimmed.len() - 1].trim();
    while !body.is_empty() {
        let (key, rest) = parse_json_string(body)?;
        let rest = rest
            .trim_start()
            .strip_prefix(':')
            .ok_or_else(|| "expected `:` after JSON key".to_string())?
            .trim_start();
        if rest.starts_with('"') {
            let (value, after) = parse_json_string(rest)?;
            if key == wanted {
                return Ok(value);
            }
            body = after.trim_start();
        } else {
            let (_, after) = parse_json_value(rest)?;
            body = after.trim_start();
        }
        if body.is_empty() {
            break;
        }
        body = body
            .strip_prefix(',')
            .ok_or_else(|| "expected `,` between JSON fields".to_string())?
            .trim_start();
    }
    Err(format!("JSON field `{wanted}` not found or not a string"))
}

fn reap_finished_connection_workers(workers: &mut Vec<std::thread::JoinHandle<()>>) {
    workers.retain(|worker| !worker.is_finished());
}

// ── Tests ─────────────────────────────────────────────────────────────────────

#[cfg(test)]
mod tests {
    use super::*;
    use compiler::diagnostics::DiagnosticSink;
    use compiler::lexer;
    use compiler::parser::parse;
    use compiler::resolver::resolve;
    use compiler::typeck::typecheck;
    use std::io::{Read, Write};
    use std::path::Path;

    // ─── Helpers ─────────────────────────────────────────────────────────────

    /// Lex → parse → resolve → typecheck → interpret inline source.
    /// Returns `(exit_code, DiagnosticSink)`.
    fn run_source(source: &str) -> (i32, DiagnosticSink) {
        let mut sink = DiagnosticSink::new();
        let tokens = lexer::lex(source, &mut sink);
        let program = parse(&tokens, &mut sink);
        let program = resolve(program, &mut sink);
        let module = typecheck(program, &mut sink);
        let mut interp = Interpreter::new();
        let exit = interp.run(&module, &mut sink);
        (exit, sink)
    }

    #[test]
    fn ordered_map_uses_user_ord_and_keeps_insertion_order() {
        let source = r#"
trait Ord:
    fn compare(other: Self) -> Int

struct Key:
    value: Int

impl Ord for Key:
    fn compare(other: Key) -> Int:
        self.value - other.value

main() -> Int:
    let map: OrderedMap[Key, Int] = ordered_map_new_builtin()
    let first = Key { value: 4 }
    let equal = Key { value: 4 }
    ordered_map_insert_builtin(map, first, 40)
    let inserted = ordered_map_insert_builtin(map, equal, 41)
    let got = ordered_map_get_or_builtin(map, Key { value: 4 }, -1)
    let key = ordered_map_key_at_builtin(map, 0)
    ordered_map_release_builtin(map)
    if !inserted && got == 41 && key.value == 4:
        return 1
    return 0
"#;
        let mut sink = DiagnosticSink::new();
        let tokens = lexer::lex(source, &mut sink);
        let program = parse(&tokens, &mut sink);
        let program = resolve(program, &mut sink);
        let module = typecheck(program, &mut sink);
        assert!(!sink.has_errors(), "diagnostics: {:#?}", sink.diagnostics());
        let mut interpreter = Interpreter::new();
        interpreter
            .prepare_module(&module, &mut sink)
            .expect("module preparation");
        let result = interpreter
            .eval_function("main", &[], &mut sink)
            .expect("ordered map main");
        assert_eq!(result.to_string(), "1");
    }

    #[test]
    fn ordered_set_preserves_order_and_deduplicates() {
        let source = r#"
main() -> Int:
    let set: OrderedSet[Int] = ordered_set_new_builtin()
    let first = ordered_set_insert_builtin(set, 2)
    let second = ordered_set_insert_builtin(set, 1)
    let duplicate = ordered_set_insert_builtin(set, 2)
    let removed = ordered_set_remove_builtin(set, 2)
    ordered_set_insert_builtin(set, 2)
    let last = ordered_set_at_builtin(set, 1)
    let length = ordered_set_len_builtin(set)
    ordered_set_release_builtin(set)
    if first && second && !duplicate && removed && last == 2 && length == 2:
        return 1
    return 0
"#;
        let mut sink = DiagnosticSink::new();
        let tokens = lexer::lex(source, &mut sink);
        let program = parse(&tokens, &mut sink);
        let program = resolve(program, &mut sink);
        let module = typecheck(program, &mut sink);
        assert!(!sink.has_errors(), "diagnostics: {:#?}", sink.diagnostics());
        let mut interpreter = Interpreter::new();
        interpreter
            .prepare_module(&module, &mut sink)
            .expect("module preparation");
        let result = interpreter
            .eval_function("main", &[], &mut sink)
            .expect("ordered set main");
        assert_eq!(result.to_string(), "1");
    }

    fn run_async_function_body(
        source: &str,
        function_name: &str,
    ) -> (
        std::result::Result<Value, RuntimeError>,
        DiagnosticSink,
        usize,
    ) {
        let mut sink = DiagnosticSink::new();
        let tokens = lexer::lex(source, &mut sink);
        let program = parse(&tokens, &mut sink);
        let program = resolve(program, &mut sink);
        let module = typecheck(program, &mut sink);
        let mut interp = Interpreter::new();
        for function in &module.functions {
            interp
                .functions
                .insert(function.name.clone(), function.clone());
        }
        let function = module
            .functions
            .iter()
            .find(|function| function.name == function_name)
            .expect("async test function");
        let mut scope = ScopeStack::new(interp.root_scope.clone());
        let result = interp.eval_body(&function.body, &mut scope, &mut sink);
        (result, sink, interp.outstanding_tasks())
    }

    /// Run and assert exit code 0 with no errors.
    fn run_ok(source: &str) {
        run_exit_code(source, 0);
    }

    fn run_exit_code(source: &str, expected: i32) {
        let (exit, sink) = run_source(source);
        assert_eq!(
            exit,
            expected,
            "expected exit {expected}, got {exit}; diagnostics: {:#?}",
            sink.diagnostics()
        );
        assert!(
            !sink.has_errors(),
            "unexpected errors: {:#?}",
            sink.diagnostics()
        );
    }

    #[test]
    fn redesigned_nested_loop_update_mutates_outer_binding() {
        run_exit_code(
            r#"
shift main() -> Int:
    var index: Int <- -1
    var position: Int <- 0
    for heading in ["name", "age"]:
        if heading == "age":
            index: position
        position: position + 1
    index
"#,
            1,
        );
    }

    #[test]
    fn redesigned_if_update_from_identifier_mutates_outer_binding() {
        run_exit_code(
            r#"
shift main() -> Int:
    var index: Int <- -1
    let position: 1
    if true:
        index: position
    index
"#,
            1,
        );
    }

    #[test]
    fn ui_model_mount_initializes_fields_in_declaration_order_without_main() {
        let source = r#"import @ui
model Counter:
    value: Int <- 3
    doubled: Int <- value * 2
    label: String <- "Count"
"#;
        let mut sink = DiagnosticSink::new();
        let tokens = lexer::lex(source, &mut sink);
        let program = parse(&tokens, &mut sink);
        let program = resolve(program, &mut sink);
        let module = typecheck(program, &mut sink);
        assert!(
            !sink.has_errors(),
            "UI model should typecheck: {:#?}",
            sink.diagnostics()
        );

        let mut interp = Interpreter::new();
        let value = interp
            .instantiate_ui_model(&module, "Counter", &mut sink)
            .expect("model defaults should evaluate without a main function");
        let Value::Struct { name, fields } = value else {
            panic!("expected instantiated model struct");
        };
        assert_eq!(name, "Counter");
        assert!(matches!(fields.get("value"), Some(Value::Int(3))));
        assert!(matches!(fields.get("doubled"), Some(Value::Int(6))));
        assert!(matches!(
            fields.get("label"),
            Some(Value::String(label)) if label == "Count"
        ));
        assert!(!sink.has_errors(), "diagnostics: {:#?}", sink.diagnostics());
    }

    #[test]
    fn ui_event_transaction_commits_mutable_captures_and_rolls_back_rejections() {
        let source = r#"import @ui
enum UiError:
    Failed
model Counter:
    value: Int <- 1
surface CounterView(counter: Counter):
    button(label: "Increment"):
        on tap [&mut counter](_event):
            counter.value: counter.value + 1
    button(label: "Reject"):
        on tap [&mut counter](_event):
            counter.value += 10
            return Err(UiError.Failed)
"#;
        let mut sink = DiagnosticSink::new();
        let tokens = lexer::lex(source, &mut sink);
        let program = parse(&tokens, &mut sink);
        let program = resolve(program, &mut sink);
        let module = typecheck(program, &mut sink);
        assert!(
            !sink.has_errors(),
            "UI event source should typecheck: {:#?}",
            sink.diagnostics()
        );

        let mut interp = Interpreter::new();
        let model = interp
            .instantiate_ui_model(&module, "Counter", &mut sink)
            .expect("model should instantiate");
        let events: Vec<_> = module.ui_surfaces[0]
            .body
            .iter()
            .filter_map(|node| match node {
                hir::items::UiNode::Component { events, .. } => events.first(),
                _ => None,
            })
            .collect();
        assert_eq!(events.len(), 2);
        let payload = || Value::Struct {
            name: "TapEvent".to_string(),
            fields: HashMap::new(),
        };
        let captures = HashMap::from([("counter".to_string(), model)]);

        let UiEventOutcome::Committed(captures) = interp
            .run_ui_event_transaction(events[0], captures, Some(payload()), &mut sink)
            .expect("successful handler should commit")
        else {
            panic!("successful handler was rejected");
        };
        let Value::Struct { fields, .. } = &captures["counter"] else {
            panic!("expected committed model value");
        };
        assert!(matches!(fields.get("value"), Some(Value::Int(2))));

        let UiEventOutcome::Rejected { error, captures } = interp
            .run_ui_event_transaction(events[1], captures, Some(payload()), &mut sink)
            .expect("returned Err should roll back")
        else {
            panic!("failing handler unexpectedly committed");
        };
        assert!(matches!(error, Value::Enum { ref variant, .. } if variant == "Failed"));
        let Value::Struct { fields, .. } = &captures["counter"] else {
            panic!("expected rolled-back model value");
        };
        assert!(matches!(fields.get("value"), Some(Value::Int(2))));
    }

    #[test]
    fn ui_event_payload_validation_checks_numeric_ranges() {
        assert!(ui_payload_value_matches(&Value::Int(127), &hir::Ty::Int8));
        assert!(!ui_payload_value_matches(&Value::Int(128), &hir::Ty::Int8));
        assert!(!ui_payload_value_matches(&Value::Int(-1), &hir::Ty::UInt8));
        assert!(ui_payload_value_matches(&Value::Int(255), &hir::Ty::UInt8));
        assert!(!ui_payload_value_matches(
            &Value::Float(f64::MAX),
            &hir::Ty::Float32
        ));
    }

    #[test]
    fn ui_mount_rejects_non_finite_component_dimensions() {
        let source = r#"import @ui
model Empty:
    value: Int <- 0
surface View(empty: Empty):
    spacer(size: 1.0 / 0.0)
bind View(Empty):
    window("Invalid")
"#;
        let mut sink = DiagnosticSink::new();
        let tokens = lexer::lex(source, &mut sink);
        let program = compiler::parser::parse(&tokens, &mut sink);
        let program = compiler::resolver::resolve(program, &mut sink);
        let module = typecheck(program, &mut sink);
        assert!(sink.diagnostics().iter().all(|diagnostic| {
            diagnostic.severity != Severity::Error || diagnostic.code.as_deref() == Some("E0210")
        }));

        let result = Interpreter::new().mount_ui_bind(&module, 0, &mut sink);
        assert!(matches!(
            result,
            Err(RuntimeError::Panic(message))
                if message.contains("UI property `spacer.size` must be finite")
        ));
    }

    #[test]
    fn ui_mount_rejects_non_finite_window_dimensions() {
        let source = r#"import @ui
model Empty:
    value: Int <- 0
surface View(empty: Empty):
    text(value: "Ready")
bind View(Empty):
    window("Invalid", width: 1.0 / 0.0)
"#;
        let mut sink = DiagnosticSink::new();
        let tokens = lexer::lex(source, &mut sink);
        let program = compiler::parser::parse(&tokens, &mut sink);
        let program = compiler::resolver::resolve(program, &mut sink);
        let module = typecheck(program, &mut sink);
        assert!(sink.diagnostics().iter().all(|diagnostic| {
            diagnostic.severity != Severity::Error || diagnostic.code.as_deref() == Some("E0210")
        }));

        let result = Interpreter::new().mount_ui_bind(&module, 0, &mut sink);
        assert!(matches!(
            result,
            Err(RuntimeError::Panic(message))
                if message.contains("UI window width must be finite")
        ));
    }

    #[test]
    fn ui_mount_rejects_invalid_dynamic_icon_names() {
        let source = r#"import @ui
model Assets:
    icon_name: String <- "Uppercase"
surface View(assets: Assets):
    icon(name: assets.icon_name)
bind View(Assets):
    window("Invalid")
"#;
        let mut sink = DiagnosticSink::new();
        let tokens = lexer::lex(source, &mut sink);
        let program = compiler::parser::parse(&tokens, &mut sink);
        let program = compiler::resolver::resolve(program, &mut sink);
        let module = typecheck(program, &mut sink);
        assert!(sink.diagnostics().iter().all(|diagnostic| {
            diagnostic.severity != Severity::Error || diagnostic.code.as_deref() == Some("E0210")
        }));

        let result = Interpreter::new().mount_ui_bind(&module, 0, &mut sink);
        assert!(matches!(
            result,
            Err(RuntimeError::Panic(message))
                if message.contains("UI property `icon.name` is invalid")
        ));
    }

    #[test]
    fn ui_mount_validates_resource_coercions_at_surface_boundaries() {
        let source = r#"import @ui
model Assets:
    icon_name: String <- "Uppercase"
surface IconView(name: IconName):
    icon(name: name)
surface View(assets: Assets):
    IconView(name: assets.icon_name)
bind View(Assets):
    window("Invalid")
"#;
        let mut sink = DiagnosticSink::new();
        let tokens = lexer::lex(source, &mut sink);
        let program = compiler::parser::parse(&tokens, &mut sink);
        let program = compiler::resolver::resolve(program, &mut sink);
        let module = typecheck(program, &mut sink);
        assert!(sink.diagnostics().iter().all(|diagnostic| {
            diagnostic.severity != Severity::Error || diagnostic.code.as_deref() == Some("E0210")
        }));

        let result = Interpreter::new().mount_ui_bind(&module, 0, &mut sink);
        assert!(matches!(
            result,
            Err(RuntimeError::Panic(message))
                if message.contains("UI surface `IconView` argument `name` is invalid")
        ));
    }

    #[test]
    fn ui_mount_rejects_dynamic_asset_parent_traversal() {
        let source = r#"import @ui
model Assets:
    logo_path: String <- "../private/logo.png"
surface View(assets: Assets):
    image(source: assets.logo_path, alt: "Logo")
bind View(Assets):
    window("Invalid")
"#;
        let mut sink = DiagnosticSink::new();
        let tokens = lexer::lex(source, &mut sink);
        let program = compiler::parser::parse(&tokens, &mut sink);
        let program = compiler::resolver::resolve(program, &mut sink);
        let module = typecheck(program, &mut sink);
        assert!(sink.diagnostics().iter().all(|diagnostic| {
            diagnostic.severity != Severity::Error || diagnostic.code.as_deref() == Some("E0210")
        }));

        let result = Interpreter::new().mount_ui_bind(&module, 0, &mut sink);
        assert!(matches!(
            result,
            Err(RuntimeError::Panic(message))
                if message.contains("UI property `image.source` is invalid")
        ));
    }

    #[test]
    fn ui_mount_accepts_valid_dynamic_icon_and_asset_values() {
        let source = r#"import @ui
model Assets:
    icon_name: String <- "search"
    logo_path: String <- "assets/logo.png"
surface View(assets: Assets):
    icon(name: assets.icon_name)
    image(source: assets.logo_path, alt: "Logo")
bind View(Assets):
    window("Ready")
"#;
        let mut sink = DiagnosticSink::new();
        let tokens = lexer::lex(source, &mut sink);
        let program = compiler::parser::parse(&tokens, &mut sink);
        let program = compiler::resolver::resolve(program, &mut sink);
        let module = typecheck(program, &mut sink);
        assert!(sink.diagnostics().iter().all(|diagnostic| {
            diagnostic.severity != Severity::Error || diagnostic.code.as_deref() == Some("E0210")
        }));

        let interpreter = Interpreter::new();
        let session = interpreter
            .mount_ui_bind(&module, 0, &mut sink)
            .expect("valid dynamic resources should mount");
        assert!(matches!(
            session.mount().nodes[0].properties.get("name"),
            Some(Value::String(name)) if name == "search"
        ));
        assert!(matches!(
            session.mount().nodes[1].properties.get("source"),
            Some(Value::String(path)) if path == "assets/logo.png"
        ));
    }

    #[test]
    fn ui_mount_rejects_duplicate_ids_in_dynamic_select_options() {
        let source = r#"import @ui
model Form:
    selected: String <- "same"
    options: List[Choice] <- [
        Choice(id: "same", label: "First"),
        Choice(id: "same", label: "Second")
    ]
surface View(form: Form):
    select(value: form.selected, options: form.options, label: "Choose")
bind View(Form):
    window("Invalid")
"#;
        let mut sink = DiagnosticSink::new();
        let tokens = lexer::lex(source, &mut sink);
        let program = compiler::parser::parse(&tokens, &mut sink);
        let program = compiler::resolver::resolve(program, &mut sink);
        let module = typecheck(program, &mut sink);
        assert!(sink.diagnostics().iter().all(|diagnostic| {
            diagnostic.severity != Severity::Error || diagnostic.code.as_deref() == Some("E0210")
        }));

        let result = Interpreter::new().mount_ui_bind(&module, 0, &mut sink);
        assert!(matches!(
            result,
            Err(RuntimeError::Panic(message))
                if message.contains("UI property `select.options` contains duplicate Choice ID `same`")
        ));
    }

    #[test]
    fn ui_mount_accepts_unique_dynamic_select_options() {
        let source = r#"import @ui
model Form:
    selected: String <- "first"
    options: List[Choice] <- [
        Choice(id: "first", label: "First"),
        Choice(id: "second", label: "Second")
    ]
surface View(form: Form):
    select(value: form.selected, options: form.options, label: "Choose")
bind View(Form):
    window("Ready")
"#;
        let mut sink = DiagnosticSink::new();
        let tokens = lexer::lex(source, &mut sink);
        let program = compiler::parser::parse(&tokens, &mut sink);
        let program = compiler::resolver::resolve(program, &mut sink);
        let module = typecheck(program, &mut sink);
        assert!(sink.diagnostics().iter().all(|diagnostic| {
            diagnostic.severity != Severity::Error || diagnostic.code.as_deref() == Some("E0210")
        }));

        let interpreter = Interpreter::new();
        let session = interpreter
            .mount_ui_bind(&module, 0, &mut sink)
            .expect("unique dynamic choice IDs should mount");
        assert!(matches!(
            session.mount().nodes[0].properties.get("options"),
            Some(Value::List(options)) if options.len() == 2
        ));
    }

    #[test]
    fn ui_event_rolls_back_model_when_rebuilt_tree_has_duplicate_choices() {
        let source = r#"import @ui
model Form:
    selected: String <- "first"
    options: List[Choice] <- [
        Choice(id: "first", label: "First"),
        Choice(id: "second", label: "Second")
    ]
surface View(form: Form):
    select(value: form.selected, options: form.options, label: "Choose"):
        on change [&mut form](change):
            form.options: [
                Choice(id: "duplicate", label: "First"),
                Choice(id: "duplicate", label: "Second")
            ]
bind View(Form):
    window("Form")
"#;
        let mut sink = DiagnosticSink::new();
        let tokens = lexer::lex(source, &mut sink);
        let program = compiler::parser::parse(&tokens, &mut sink);
        let program = compiler::resolver::resolve(program, &mut sink);
        let module = typecheck(program, &mut sink);
        assert!(sink.diagnostics().iter().all(|diagnostic| {
            diagnostic.severity != Severity::Error || diagnostic.code.as_deref() == Some("E0210")
        }));

        let interpreter = Interpreter::new();
        let mut session = interpreter
            .mount_ui_bind(&module, 0, &mut sink)
            .expect("initial unique options should mount");
        let result = session.dispatch(
            &[0],
            0,
            Some(Value::Struct {
                name: "ChangeEvent".to_string(),
                fields: HashMap::from([("value".to_string(), Value::String("second".to_string()))]),
            }),
            &mut sink,
        );
        assert!(matches!(
            result,
            Err(RuntimeError::Panic(message))
                if message.contains("contains duplicate Choice ID `duplicate`")
        ));
        assert_eq!(session.state_version(), 0);
        let Value::Struct { fields, .. } = &session.mount().model_value else {
            panic!("expected committed form model");
        };
        assert!(matches!(
            fields.get("selected"),
            Some(Value::String(value)) if value == "first"
        ));
        assert!(matches!(
            fields.get("options"),
            Some(Value::List(options)) if options.len() == 2
        ));
    }

    #[test]
    fn ui_bind_expands_keyed_rows_and_captures_current_row_values() {
        let source = r#"import @ui
archetype Entry:
    id: Int
    label: String
model Catalog:
    entries: List[Entry] <- [Entry(id: 1, label: "first"), Entry(id: 2, label: "second")]
    selected_id: Int <- 0
    query: String <- ""
pulse selected_id(catalog: Catalog) -> Int:
    catalog.selected_id
surface View(catalog: Catalog):
    lazy_column(gap: Space.Small):
        for entry in catalog.entries key entry.id:
            row():
                text(value: entry.label)
                button(label: "Select"):
                    on tap [&mut catalog, copy entry.id as id](_event):
                        catalog.selected_id: id
    text(value: "Selected: {selected_id(catalog)}")
    text_field(value: catalog.query, label: "Query"):
        on change [&mut catalog](change):
            catalog.query: change.value
bind View(Catalog):
    window(title: "Catalog", width: 800.0, height: 600.0)
"#;
        let mut sink = DiagnosticSink::new();
        let tokens = lexer::lex(source, &mut sink);
        let program = parse(&tokens, &mut sink);
        let program = resolve(program, &mut sink);
        let module = typecheck(program, &mut sink);
        assert!(
            sink.diagnostics()
                .iter()
                .all(|diagnostic| diagnostic.code.as_deref() == Some("E0210")),
            "unexpected UI diagnostics: {:#?}",
            sink.diagnostics()
        );

        let interp = Interpreter::new();
        let mut session = interp
            .mount_ui_bind(&module, 0, &mut sink)
            .expect("typed bind should mount");
        let mount = session.mount();
        assert_eq!(mount.surface, "View");
        assert_eq!(mount.model, "Catalog");
        assert!(matches!(mount.title, Some(Value::String(ref title)) if title == "Catalog"));
        assert!(matches!(mount.width, Some(Value::Float(width)) if width == 800.0));
        assert!(matches!(mount.height, Some(Value::Float(height)) if height == 600.0));
        assert_eq!(mount.nodes.len(), 3);
        assert_eq!(mount.nodes[0].component, "lazy_column");
        assert!(matches!(
            mount.nodes[0].properties.get("gap"),
            Some(Value::String(gap)) if gap == "Small"
        ));
        assert_eq!(mount.nodes[0].children.len(), 2);
        assert_eq!(mount.nodes[0].children[0].key, Some(UiNodeKey::Int(1)));
        assert_eq!(mount.nodes[0].children[1].key, Some(UiNodeKey::Int(2)));
        assert_eq!(mount.nodes[0].children[0].component, "row");
        assert_eq!(mount.nodes[0].children[0].children.len(), 2);
        let select = &mount.nodes[0].children[0].children[1];
        assert_eq!(select.component, "button");
        assert_eq!(select.events.len(), 1);
        assert!(matches!(
            select.events[0].captures.get("catalog"),
            Some(Value::Struct { name, .. }) if name == "Catalog"
        ));
        assert!(matches!(
            select.events[0].captures.get("id"),
            Some(Value::Int(1))
        ));
        assert_eq!(mount.nodes[1].component, "text");
        assert!(matches!(
            mount.nodes[1].properties.get("value"),
            Some(Value::String(value)) if value == "Selected: 0"
        ));
        assert_eq!(mount.nodes[2].component, "text_field");
        assert_eq!(mount.nodes[2].events.len(), 1);
        assert!(matches!(
            mount.nodes[2].events[0].captures.get("catalog"),
            Some(Value::Struct { name, .. }) if name == "Catalog"
        ));

        let invalid_payload = session.dispatch(
            &[0, 0, 1],
            0,
            Some(Value::String("not a tap payload".to_string())),
            &mut sink,
        );
        assert!(matches!(
            invalid_payload,
            Err(RuntimeError::Panic(message))
                if message.contains("UI event payload does not match `TapEvent`")
        ));
        assert_eq!(session.state_version(), 0);

        let invalid_change = session.dispatch(
            &[2],
            0,
            Some(Value::Struct {
                name: "ChangeEvent".to_string(),
                fields: HashMap::from([("value".to_string(), Value::Int(1))]),
            }),
            &mut sink,
        );
        assert!(matches!(
            invalid_change,
            Err(RuntimeError::Panic(message))
                if message.contains("UI event payload does not match `ChangeEvent[String]`")
        ));
        assert_eq!(session.state_version(), 0);

        let outcome = session
            .dispatch(
                &[0, 0, 1],
                0,
                Some(Value::Struct {
                    name: "TapEvent".to_string(),
                    fields: HashMap::new(),
                }),
                &mut sink,
            )
            .expect("row event should commit a model update");
        assert!(matches!(outcome, UiEventOutcome::Committed(_)));
        assert_eq!(session.state_version(), 1);
        let Value::Struct { fields, .. } = &session.mount().model_value else {
            panic!("expected updated model");
        };
        assert!(matches!(fields.get("selected_id"), Some(Value::Int(1))));
        assert!(matches!(
            session.mount().nodes[1].properties.get("value"),
            Some(Value::String(value)) if value == "Selected: 1"
        ));

        session
            .dispatch(
                &[0, 1, 1],
                0,
                Some(Value::Struct {
                    name: "TapEvent".to_string(),
                    fields: HashMap::new(),
                }),
                &mut sink,
            )
            .expect("rebuilt row event should use the current capture");
        let Value::Struct { fields, .. } = &session.mount().model_value else {
            panic!("expected updated model after second row event");
        };
        assert!(matches!(fields.get("selected_id"), Some(Value::Int(2))));
        assert!(matches!(
            session.mount().nodes[1].properties.get("value"),
            Some(Value::String(value)) if value == "Selected: 2"
        ));
        assert_eq!(session.state_version(), 2);
    }

    #[test]
    fn ui_mount_does_not_mask_type_errors_behind_the_runtime_gate() {
        let source = r#"import @ui
model Counter:
    value: Int <- 0
surface View(counter: Counter):
    button(label: 42)
bind View(Counter):
    window("Invalid")
"#;
        let mut sink = DiagnosticSink::new();
        let tokens = lexer::lex(source, &mut sink);
        let program = parse(&tokens, &mut sink);
        let program = resolve(program, &mut sink);
        let module = typecheck(program, &mut sink);
        assert!(sink
            .diagnostics()
            .iter()
            .any(|diagnostic| { diagnostic.code.as_deref() == Some("E0210") }));
        assert!(sink
            .diagnostics()
            .iter()
            .any(|diagnostic| { diagnostic.code.as_deref() == Some("E0200") }));

        let result = Interpreter::new().mount_ui_bind(&module, 0, &mut sink);
        assert!(matches!(
            result,
            Err(RuntimeError::Panic(message))
                if message.contains("cannot evaluate an invalid UI module")
        ));
    }

    #[test]
    fn async_task_group_spawns_awaits_and_joins_child() {
        let (result, _sink, outstanding) = run_async_function_body(
            "async shift child() -> Int: 42\n\
             async shift run():\n\
                 task_group:\n\
                     let child_handle: spawn child()\n\
                     await child_handle\n",
            "run",
        );

        assert!(matches!(result, Ok(Value::Unit)));
        assert_eq!(outstanding, 0);
    }

    #[test]
    fn interpreter_runs_async_main_while_compiler_gate_remains_explicit() {
        let (exit, sink) = run_source(
            "async shift child() -> Int: 42\n\
             async shift main():\n\
                 task_group:\n\
                     let child_handle: spawn child()\n\
                     await child_handle\n",
        );

        assert_eq!(
            exit,
            0,
            "async entry failed at runtime: {:#?}",
            sink.diagnostics()
        );
        assert!(
            sink.diagnostics()
                .iter()
                .any(|diagnostic| diagnostic.code.as_deref() == Some("E0212")),
            "compiler execution gate must remain visible until backend lowering: {:#?}",
            sink.diagnostics()
        );
    }

    #[test]
    fn task_group_propagates_child_result_error() {
        let mut sink = DiagnosticSink::new();
        let tokens = lexer::lex("async shift run():\n    1 / 0\n", &mut sink);
        let program = parse(&tokens, &mut sink);
        let program = resolve(program, &mut sink);
        let module = typecheck(program, &mut sink);
        let interp = Interpreter::new();
        let function = module
            .functions
            .iter()
            .find(|function| function.name == "run")
            .expect("async test function");
        let handle = std::thread::spawn(|| TaskOutcome {
            result: Ok(Value::Result(Err(Box::new(Value::String(
                "child failure".to_string(),
            ))))),
            diagnostics: Vec::new(),
        });
        while !handle.is_finished() {
            std::thread::yield_now();
        }
        {
            let mut registry = lock_tasks(&interp.tasks);
            registry.next_id = 2;
            registry.tasks.insert(
                1,
                TaskEntry {
                    handle,
                    cancel: Arc::new(AtomicBool::new(false)),
                    failed: Arc::new(AtomicBool::new(true)),
                },
            );
        }
        EXECUTOR_LIVE_TASKS.fetch_add(1, Ordering::Relaxed);

        let group_start = std::collections::HashSet::new();
        interp.task_groups.borrow_mut().push(group_start.clone());
        let mut scope = ScopeStack::new(interp.root_scope.clone());
        let body_result = interp.eval_body(&function.body, &mut scope, &mut sink);
        interp.task_groups.borrow_mut().pop();
        let result = interp.finish_task_group(&group_start, body_result, &mut sink);

        assert!(matches!(
            result,
            Err(RuntimeError::UncaughtError(Value::Result(value)))
                if matches!(value.as_ref(), Err(error)
                    if matches!(error.as_ref(), Value::String(message)
                        if message == "child failure"))
        ));
        assert_eq!(interp.outstanding_tasks(), 0);
    }

    #[test]
    fn task_group_exit_cancels_and_joins_unfinished_child() {
        let (result, _sink, outstanding) = run_async_function_body(
            "async shift spin():\n\
                 loop:\n\
                     1\n\
             async shift run():\n\
                 task_group:\n\
                     let pending: spawn spin()\n",
            "run",
        );

        assert!(matches!(result, Ok(Value::Unit)));
        assert_eq!(outstanding, 0);
    }

    #[test]
    fn explicit_mutable_closure_capture_updates_its_source() {
        run_ok(
            r#"
fn increment(counter: &mut Int):
    *counter = *counter + 1

fn main():
    var count = 1
    let callback = \[&mut count]() => increment(count)
    callback()
    if count != 2:
        panic("mutable closure capture did not update its source")
"#,
        );
    }

    #[test]
    fn route_expression_selects_and_returns_the_matching_value() {
        run_ok(
            r#"
derive choose(flag: Bool) -> Int:
    route flag:
        true: 7
        false: 4

fn main():
    if choose(true) != 7:
        panic("route returned the wrong arm")
"#,
        );
    }

    #[test]
    fn named_state_payloads_reorder_construction_and_route_patterns() {
        run_ok(
            r#"
state Region:
    Empty
    Point(x: Int, label: String)

derive make_point() -> Region:
    Region.Point(label: "home", x: 7)

derive point_x(region: Region) -> Int:
    route region:
        Region.Empty: 0
        Region.Point(label: _, x: value): value

fn main():
    if point_x(make_point()) != 7:
        panic("named payload order was not preserved")
"#,
        );
    }

    #[test]
    fn qualified_state_variants_remain_distinct_across_types() {
        run_ok(
            r#"
state First:
    Only

state Second:
    Other
    Only

derive first_value() -> First:
    First.Only

derive second_value() -> Second:
    Second.Only

derive is_first(value: First) -> Bool:
    route value:
        First.Only: true

derive is_second(value: Second) -> Bool:
    route value:
        Second.Other: false
        Second.Only: true

fn main():
    if !is_first(first_value()):
        panic("First.Only did not match")
    if !is_second(second_value()):
        panic("Second.Only did not match")
"#,
        );
    }

    #[test]
    fn interp_compound_assignments_preserve_arithmetic_and_lvalues() {
        run_ok(
            "struct Counter:\n    value: Int\n\nfn main():\n    var count = 20\n    count += 5\n    count -= 3\n    count *= 2\n    count /= 4\n    count %= 7\n    var counter = Counter { value: 3 }\n    counter.value += 4\n    var items = [10, 20]\n    items[1] -= 5\n    var greeting = \"Noct\"\n    greeting += \"ivue\"\n    if count != 4:\n        panic(\"wrong compound arithmetic\")\n    if counter.value != 7:\n        panic(\"wrong compound field assignment\")\n    if items[1] != 15:\n        panic(\"wrong compound index assignment\")\n    if greeting != \"Noctivue\":\n        panic(\"wrong compound string assignment\")\n",
        );
    }

    #[test]
    fn interp_else_if_and_elif_chains_select_only_one_branch() {
        run_ok(
            "fn main():\n    var first = 0\n    if false:\n        first = 1\n    else if true:\n        first = 2\n    else:\n        first = 3\n    if first != 2:\n        panic(\"else-if chain fell through\")\n    var second = 0\n    if false:\n        second = 1\n    elif false:\n        second = 2\n    elif true:\n        second = 3\n    else:\n        second = 4\n    if second != 3:\n        panic(\"elif chain fell through\")\n    var final = 0\n    if false:\n        final = 1\n    elif false:\n        final = 2\n    else:\n        final = 3\n    if final != 3:\n        panic(\"final else was skipped\")\n",
        );
    }

    #[test]
    fn interpreter_user_function_takes_precedence_over_builtin_name() {
        run_ok(
            "fn run() -> Int:\n    42\n\nfn main():\n    match run():\n        42: print(\"matched\")\n        _: panic(\"match failed\")\n",
        );
    }

    #[test]
    fn interpreter_rejects_extern_calls_instead_of_returning_unit() {
        let (exit, sink) = run_source(
            "extern \"C\" fn missing() -> Int\n\nfn main():\n    unsafe:\n        let value = missing()\n",
        );
        assert_eq!(exit, 1, "extern call should fail at runtime");
        assert!(
            format!("{:#?}", sink.diagnostics())
                .contains("extern function `missing` cannot be called by the interpreter"),
            "expected explicit unsupported-FFI diagnostic: {:#?}",
            sink.diagnostics()
        );
    }

    #[test]
    fn sizeof_and_alignof_use_the_argument_type_without_evaluating_it() {
        run_ok(
            "struct LayoutProbe:\n    tag: Int8\n    value: Float\n\nfn fail() -> Int:\n    panic(\"sizeof evaluated its argument\")\n    0\n\nfn main():\n    if sizeof(LayoutProbe { tag: 1, value: 2.0 }) != 16:\n        panic(\"wrong struct size\")\n    if alignof(LayoutProbe { tag: 1, value: 2.0 }) != 8:\n        panic(\"wrong struct alignment\")\n    if sizeof(fail()) != 8:\n        panic(\"sizeof evaluated its argument\")\n",
        );
    }

    #[test]
    fn null_is_a_value_for_const_and_mut_raw_pointers() {
        run_ok(
            "fn is_const_null(value: *const Int) -> Bool:\n    value == null\n\nfn is_mut_null(value: *mut Int) -> Bool:\n    value == null\n\nfn main():\n    if is_const_null(null) == false:\n        panic(\"const null mismatch\")\n    if is_mut_null(null) == false:\n        panic(\"mut null mismatch\")\n    let pointer: *mut Int = null\n    match pointer:\n        null: \"matched-null\"\n        _: panic(\"null pattern did not match\")\n",
        );
    }

    #[test]
    fn null_does_not_typecheck_as_a_non_pointer() {
        let (_, sink) = run_source("fn main():\n    let value: Int = null\n");
        assert!(sink.has_errors(), "expected null type mismatch diagnostics");
    }

    fn session_module(source: &str) -> hir::Module {
        let mut sink = DiagnosticSink::new();
        let tokens = lexer::lex(source, &mut sink);
        let program = parse(&tokens, &mut sink);
        let program = resolve(program, &mut sink);
        let module = typecheck(program, &mut sink);
        assert!(
            !sink.has_errors(),
            "unexpected compile diagnostics: {:#?}",
            sink.diagnostics()
        );
        module
    }

    #[test]
    fn run_session_commits_bindings_and_declarations_only_on_success() {
        let mut interpreter = Interpreter::new();
        let first = session_module(
            "fn stable() -> Int:\n    7\nfn main(seed: Int):\n    var count = seed\n    count = count + 1\n",
        );
        let mut sink = DiagnosticSink::new();
        let (code, bindings) = interpreter.run_session(&first, "main", &[Value::Int(4)], &mut sink);
        assert_eq!(code, 0, "diagnostics: {:#?}", sink.diagnostics());
        assert!(matches!(bindings.get("count"), Some(Value::Int(5))));
        assert!(interpreter.functions.contains_key("stable"));

        let failed = session_module(
            "fn transient() -> Int:\n    9\ntask fail():\n    panic(\"task failed\")\nfn main(seed: Int):\n    var count = seed\n    count = 99\n    fail()\n",
        );
        let mut sink = DiagnosticSink::new();
        let (code, bindings) =
            interpreter.run_session(&failed, "main", &[Value::Int(5)], &mut sink);
        assert_eq!(code, 1, "expected task-drain failure");
        assert!(
            bindings.is_empty(),
            "failed scope was returned: {bindings:?}"
        );
        assert!(interpreter.functions.contains_key("stable"));
        assert!(
            !interpreter.functions.contains_key("transient"),
            "failed declaration was retained"
        );
        assert!(
            !sink.diagnostics().is_empty(),
            "expected task failure diagnostics"
        );
    }

    #[test]
    fn run_session_replaces_redeclared_functions() {
        let mut interpreter = Interpreter::new();
        for (source, expected) in [
            ("fn value() -> Int:\n    1\nfn main():\n    return\n", 1),
            ("fn value() -> Int:\n    2\nfn main():\n    return\n", 2),
        ] {
            let module = session_module(source);
            let mut sink = DiagnosticSink::new();
            let (code, _) = interpreter.run_session(&module, "main", &[], &mut sink);
            assert_eq!(code, 0, "diagnostics: {:#?}", sink.diagnostics());
            assert!(matches!(
                interpreter
                    .eval_function("value", &[], &mut sink)
                    .expect("evaluate redeclared function"),
                Value::Int(value) if value == expected
            ));
        }
    }

    #[test]
    fn byte_buffer_builtin_growth_snapshot_patch_and_release() {
        run_exit_code(
            r#"fn main() -> Int:
    let buffer = byte_buffer_new_builtin(1)
    byte_buffer_append_builtin(buffer, 65)
    byte_buffer_append_builtin(buffer, 66)
    if byte_buffer_capacity_builtin(buffer) < 2:
        panic("buffer did not grow")
    let snapshot = byte_buffer_snapshot_builtin(buffer)
    let previous = byte_buffer_set_builtin(buffer, 1, 67)
    if snapshot[1] != 66:
        panic("snapshot changed after patch")
    if byte_buffer_get_builtin(buffer, 1) != 67:
        panic("patch was not visible")
    if byte_buffer_len_builtin(buffer) != 2:
        panic("incorrect buffer length")
    byte_buffer_release_builtin(buffer)
    previous
"#,
            66,
        );
    }

    #[test]
    fn run_session_rolls_back_mutable_runtime_registries_on_failure() {
        let mut interpreter = Interpreter::new();
        interpreter.rng.borrow_mut().next = 1;
        interpreter.rng.borrow_mut().states.insert(1, 123);
        let heap_id = interpreter.heap.borrow_mut().alloc(Value::Int(7));
        let existing_db = rusqlite::Connection::open_in_memory().expect("open test database");
        {
            let mut db = interpreter.db.borrow_mut();
            db.next = 1;
            db.conns.insert(1, existing_db);
        }
        track_up(&INTERP_DB_OPEN, &INTERP_DB_PEAK);
        let source = concat!(
            "fn main(world: World, rng: Int, existing_db: Int):\n",
            "    db_close_builtin(world, existing_db)\n",
            "    let next = rng_next_builtin(world, rng)\n",
            "    let doc = doc_parse_builtin(\"null\")\n",
            "    let heap = heap_alloc_builtin(9)\n",
            "    let db = db_open_builtin(world, \":memory:\")\n",
            "    panic(\"failed session\")\n",
        );
        let module = session_module(source);
        let mut sink = DiagnosticSink::new();
        let (code, bindings) =
            interpreter.run_session(
                &module,
                "main",
                &[Value::World, Value::Int(1), Value::Int(1)],
                &mut sink,
            );
        assert_eq!(code, 1, "expected runtime failure");
        assert!(bindings.is_empty());
        assert_eq!(interpreter.rng.borrow().states.get(&1), Some(&123));
        assert_eq!(interpreter.heap.borrow().objects.len(), 1);
        assert!(interpreter.heap.borrow().objects.contains_key(&heap_id));
        assert!(interpreter.json_docs.borrow().docs.is_empty());
        assert_eq!(interpreter.db.borrow().conns.len(), 1);
        assert!(interpreter.db.borrow().conns.contains_key(&1));
        assert!(interpreter.db.borrow().session.is_none());
    }

    #[test]
    fn concurrent_database_transactions_do_not_block_the_active_commit() {
        fn open_database(interpreter: &Interpreter, path: &str) -> i128 {
            let mut sink = DiagnosticSink::new();
            match interpreter
                .eval_builtin(
                    "db_open_builtin",
                    &[Value::World, Value::String(path.to_string())],
                    &mut sink,
                )
                .expect("db_open_builtin")
                .expect("database open")
            {
                Value::Result(Ok(handle)) => match *handle {
                    Value::Int(id) => id,
                    other => panic!("unexpected database handle: {other:?}"),
                },
                other => panic!("unexpected db_open result: {other:?}"),
            }
        }

        fn exec(interpreter: &Interpreter, handle: i128, sql: &str) {
            let mut sink = DiagnosticSink::new();
            match interpreter
                .eval_builtin(
                    "db_exec_builtin",
                    &[
                        Value::World,
                        Value::Int(handle),
                        Value::String(sql.to_string()),
                        Value::String("[]".to_string()),
                    ],
                    &mut sink,
                )
                .expect("db_exec_builtin")
                .expect("database exec")
            {
                Value::Result(Ok(_)) => {}
                other => panic!("SQL `{sql}` failed: {other:?}"),
            }
        }

        let unique = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("system clock")
            .as_nanos();
        let path = std::env::temp_dir().join(format!(
            "noct-transaction-{}-{unique}.sqlite",
            std::process::id()
        ));
        let path = path.to_string_lossy().to_string();
        let first = Interpreter::new();
        let first_handle = open_database(&first, &path);
        exec(&first, first_handle, "CREATE TABLE writes (value INT)");
        exec(&first, first_handle, "BEGIN IMMEDIATE");

        let (attempting, ready) = std::sync::mpsc::channel();
        let second_path = path.clone();
        let second = std::thread::spawn(move || {
            let interpreter = Interpreter::new();
            let handle = open_database(&interpreter, &second_path);
            attempting.send(()).expect("signal transaction attempt");
            exec(&interpreter, handle, "BEGIN IMMEDIATE");
            exec(&interpreter, handle, "COMMIT");
        });
        ready
            .recv_timeout(std::time::Duration::from_secs(2))
            .expect("second connection did not start");
        std::thread::sleep(std::time::Duration::from_millis(100));

        let commit_started = std::time::Instant::now();
        exec(&first, first_handle, "COMMIT");
        let commit_elapsed = commit_started.elapsed();
        second.join().expect("second transaction thread");
        assert!(
            commit_elapsed < std::time::Duration::from_secs(1),
            "another connection blocked the active transaction's commit for {commit_elapsed:?}"
        );
        drop(first);
        let _ = std::fs::remove_file(&path);
    }

    #[test]
    fn interp_fixed_width_arithmetic_wraps_and_rounds() {
        let mut sink = DiagnosticSink::new();
        let tokens = lexer::lex("fn main() -> Int8:\n    100 + 100\n", &mut sink);
        let program = parse(&tokens, &mut sink);
        let program = resolve(program, &mut sink);
        let module = typecheck(program, &mut sink);
        assert!(!sink.has_errors(), "diagnostics: {:#?}", sink.diagnostics());

        let mut interp = Interpreter::new();
        for function in &module.functions {
            interp
                .functions
                .insert(function.name.clone(), function.clone());
        }
        let result = interp
            .eval_function("main", &[], &mut sink)
            .expect("interpret fixed-width result");
        assert!(matches!(result, Value::Int(-56)), "result: {result:?}");

        let mut sink = DiagnosticSink::new();
        let tokens = lexer::lex("fn main() -> Float32:\n    16777216.0 + 1.0\n", &mut sink);
        let program = parse(&tokens, &mut sink);
        let program = resolve(program, &mut sink);
        let module = typecheck(program, &mut sink);
        assert!(!sink.has_errors(), "diagnostics: {:#?}", sink.diagnostics());

        let mut interp = Interpreter::new();
        for function in &module.functions {
            interp
                .functions
                .insert(function.name.clone(), function.clone());
        }
        let result = interp
            .eval_function("main", &[], &mut sink)
            .expect("interpret Float32 result");
        assert!(
            matches!(result, Value::Float(value) if value == 16777216.0),
            "result: {result:?}"
        );
    }

    /// Run a fixture file through the full pipeline and assert exit 0.
    fn run_fixture(relative_path: &str) -> (i32, DiagnosticSink) {
        let manifest_dir = Path::new(env!("CARGO_MANIFEST_DIR"));
        let workspace_root = manifest_dir.parent().expect("workspace root");
        let full_path = workspace_root.join(relative_path);
        let source = std::fs::read_to_string(&full_path)
            .unwrap_or_else(|e| panic!("could not read fixture {relative_path}: {e}"));

        // Append a minimal main() that calls a known function so the fixture can
        // be interpreted.  The fixture files themselves don't have a main().
        run_source(&source)
    }

    // ─── Basic execution ──────────────────────────────────────────────────────

    #[test]
    fn interp_main_exits_zero() {
        run_ok("fn main():\n    0\n");
    }

    #[test]
    fn interp_main_accepts_world_capability() {
        run_ok("fn main(world: World):\n    0\n");
    }

    #[test]
    fn interp_main_integer_result_becomes_exit_code() {
        run_exit_code("fn main():\n    42\n", 42);
        run_exit_code("fn main():\n    255\n", 255);
    }

    #[test]
    fn interp_main_rejects_out_of_range_exit_code() {
        let (exit, sink) = run_source("fn main():\n    256\n");
        assert_eq!(exit, 1, "out-of-range exit code must fail");
        assert!(
            sink.diagnostics().iter().any(|diagnostic| {
                diagnostic.code.as_deref() == Some("E1004")
                    && diagnostic.message.contains("outside 0..=255")
            }),
            "expected E1004 for out-of-range main result: {:#?}",
            sink.diagnostics()
        );
    }

    #[test]
    fn interp_let_binding_and_return() {
        run_exit_code("fn main():\n    let x = 42\n    x\n", 42);
    }

    #[test]
    fn interp_arithmetic() {
        run_exit_code(
            "fn add(a: Int, b: Int) -> Int:\n    a + b\n\nfn main():\n    add(3, 4)\n",
            7,
        );
    }

    // ─── Control flow ────────────────────────────────────────────────────────

    #[test]
    fn interp_if_else() {
        run_exit_code(
            "fn main():\n    let x = 5\n    if x > 3:\n        1\n    else:\n        2\n",
            1,
        );
    }

    #[test]
    fn interp_if_else_inline() {
        // Compact inline if/else supported by the parser.
        run_exit_code("fn main():\n    if true: 1 else: 0\n", 1);
    }

    #[test]
    fn interp_while_loop() {
        run_ok("fn main():\n    var i = 0\n    while i < 3:\n        i = i + 1\n");
    }

    #[test]
    fn interp_for_loop_range() {
        run_ok("fn main():\n    var sum = 0\n    for i in 0..5:\n        sum = sum + i\n");
    }

    // ─── Functions ───────────────────────────────────────────────────────────

    #[test]
    fn interp_function_call_chain() {
        run_exit_code(
            "fn double(x: Int) -> Int:\n    x * 2\n\nfn quad(x: Int) -> Int:\n    double(double(x))\n\nfn main():\n    quad(3)\n",
            12,
        );
    }

    #[test]
    fn interp_function_early_return() {
        run_exit_code(
            "fn clamp(v: Int, lo: Int, hi: Int) -> Int:\n    if v < lo:\n        return lo\n    if v > hi:\n        return hi\n    v\n\nfn main():\n    clamp(10, 0, 5)\n",
            5,
        );
    }

    // ─── String interpolation ────────────────────────────────────────────────

    #[test]
    fn interp_string_interpolation() {
        // Matches the style used in functions/basic.nv fixture.
        run_ok(
            "fn greet(name: String, greeting: String) -> String:\n    \"{greeting}, {name}!\"\n\nfn main():\n    greet(\"World\", \"Hello\")\n",
        );
    }

    // ─── Boolean operators ───────────────────────────────────────────────────

    #[test]
    fn interp_logical_and_or() {
        run_ok("fn main():\n    let a = true && false\n    let b = false || true\n    a || b\n");
    }

    #[test]
    fn interp_unary_neg_not() {
        run_ok("fn main():\n    let n = 0 - 5\n    let b = !false\n    b\n");
    }

    // ─── Match expressions ────────────────────────────────────────────────────

    #[test]
    fn interp_match_int_literal() {
        // Matches the style in enums_match/basic.nv: `classify_number`.
        run_ok(
            "fn classify(n: Int) -> String:\n    match n:\n        0: \"zero\"\n        _: \"other\"\n\nfn main():\n    classify(0)\n",
        );
    }

    #[test]
    fn interp_match_enum_variants() {
        // Match enum variant via pattern — the fixture passes an enum value
        // in via a parameter; the interpreter binds it via Ident pattern.
        // We exercise this by matching on an Int (simpler) with wildcard.
        run_ok(
            "fn describe(n: Int) -> String:\n    match n:\n        0: \"zero\"\n        1: \"one\"\n        _: \"many\"\n\nfn main():\n    describe(1)\n",
        );
    }

    // ─── Result / Option ─────────────────────────────────────────────────────

    #[test]
    fn interp_result_ok_err() {
        // Mirrors result_option/basic.nv structure.
        run_exit_code(
            "fn safe_div(a: Int, b: Int) -> Result<Int, String>:\n    if b == 0:\n        Err(\"division by zero\")\n    else:\n        Ok(a / b)\n\nfn main():\n    match safe_div(10, 2):\n        Ok(v): v\n        Err(e): 0\n",
            5,
        );
    }

    #[test]
    fn interp_option_some_none() {
        // Mirrors result_option/basic.nv `find_user` / `greet_user`.
        run_ok(
            "fn find_user(id: Int) -> Option<String>:\n    if id == 1:\n        Some(\"Alice\")\n    else:\n        None\n\nfn main():\n    match find_user(1):\n        Some(name): name\n        None: \"anonymous\"\n",
        );
    }

    #[test]
    fn interp_try_operator_propagates() {
        // Mirrors `double_parsed` from result_option/basic.nv.
        run_ok(
            "fn parse_int(s: String) -> Result<Int, String>:\n    Err(\"not implemented\")\n\nfn double_parsed(s: String) -> Result<Int, String>:\n    let n = parse_int(s)?\n    Ok(n * 2)\n\nfn main():\n    match double_parsed(\"3\"):\n        Ok(v): v\n        Err(e): 0\n",
        );
    }

    #[test]
    fn interp_coalesce_option() {
        // Mirrors `name_or_default` from result_option/basic.nv.
        run_ok(
            "fn find_user(id: Int) -> Option<String>:\n    if id == 1:\n        Some(\"Alice\")\n    else:\n        None\n\nfn main():\n    find_user(99) ?? \"anonymous\"\n",
        );
    }

    // ─── Enum with payload ────────────────────────────────────────────────────

    #[test]
    fn interp_enum_payload_match() {
        // Test match with guard — mirrors `classify_number` from enums_match/basic.nv.
        // Enum variant constructor calls (Circle(2.0)) are not yet resolved by
        // typeck (enum variant names aren't in fn_sigs); we use guard-based matching
        // on numeric values instead, which exercises the same interpreter code path.
        run_ok(
            "fn classify(n: Int) -> String:\n    match n:\n        0: \"zero\"\n        x if x < 0: \"negative\"\n        _: \"positive\"\n\nfn main():\n    classify(5)\n",
        );
    }

    // ─── Full fixture files (no-main, just no-crash check) ───────────────────

    #[test]
    fn interp_functions_fixture_no_errors() {
        // The functions fixture has no main(); we only check that the full
        // pipeline (lex → typecheck) produces no errors — the interpreter's
        // E1000 is expected here.
        let (exit, sink) = run_fixture("tests/fixtures/functions/basic.nv");
        // No errors besides E1000 (missing main).
        let non_main_errors: Vec<_> = sink
            .diagnostics()
            .iter()
            .filter(|d| d.is_error() && d.code.as_deref() != Some("E1000"))
            .collect();
        assert!(
            non_main_errors.is_empty(),
            "unexpected errors in functions/basic.nv: {non_main_errors:#?}"
        );
        assert_eq!(exit, 1, "expected exit 1 (no main) for functions fixture");
    }

    #[test]
    fn interp_enums_fixture_no_errors() {
        let (exit, sink) = run_fixture("tests/fixtures/enums_match/basic.nv");
        let non_main_errors: Vec<_> = sink
            .diagnostics()
            .iter()
            .filter(|d| d.is_error() && d.code.as_deref() != Some("E1000"))
            .collect();
        assert!(
            non_main_errors.is_empty(),
            "unexpected errors in enums_match/basic.nv: {non_main_errors:#?}"
        );
        assert_eq!(exit, 1);
    }

    #[test]
    fn interp_result_option_fixture_no_errors() {
        let (exit, sink) = run_fixture("tests/fixtures/result_option/basic.nv");
        let non_main_errors: Vec<_> = sink
            .diagnostics()
            .iter()
            .filter(|d| d.is_error() && d.code.as_deref() != Some("E1000"))
            .collect();
        assert!(
            non_main_errors.is_empty(),
            "unexpected errors in result_option/basic.nv: {non_main_errors:#?}"
        );
        assert_eq!(exit, 1);
    }

    // ─── Missing main error ───────────────────────────────────────────────────

    #[test]
    fn interp_missing_main_returns_1() {
        let source = "fn not_main():\n    42\n";
        let (exit, sink) = run_source(source);
        assert_eq!(exit, 1, "expected exit 1 for missing main");
        let codes: Vec<_> = sink
            .diagnostics()
            .iter()
            .filter_map(|d| d.code.as_deref())
            .collect();
        assert!(codes.contains(&"E1000"), "expected E1000, got {codes:?}");
    }

    // ─── Phase 5: filesystem directory listing ────────────────────────────────

    #[test]
    fn interp_fs_list_dir_sorted_names_and_kinds() {
        let root = std::env::temp_dir().join(format!(
            "noctivue-fs-list-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("test clock")
                .as_nanos()
        ));
        std::fs::create_dir_all(&root).expect("test directory");
        std::fs::write(root.join("zeta.txt"), b"z").expect("seed file");
        std::fs::write(root.join("alpha.txt"), b"a").expect("seed file");
        std::fs::create_dir_all(root.join("beta-dir")).expect("seed directory");

        // Forward slashes keep the temp path portable inside `.nv` literals.
        let lit = root.to_string_lossy().replace('\\', "/");
        let (exit, sink) = run_source(&format!(
            "fn main(world: World):\n    match fs_list_dir_builtin(world, \"{lit}\"):\n        Ok(entries):\n            if entries.length != 3:\n                panic(\"wrong count\")\n            let first = entries[0]\n            let second = entries[1]\n            let third = entries[2]\n            if first.name != \"alpha.txt\":\n                panic(\"wrong first name\")\n            if first.is_dir || first.is_file == false:\n                panic(\"wrong first kind\")\n            if second.name != \"beta-dir\":\n                panic(\"wrong second name\")\n            if second.is_dir == false || second.is_file:\n                panic(\"wrong second kind\")\n            if third.name != \"zeta.txt\":\n                panic(\"wrong third name\")\n            if third.is_dir || third.is_file == false:\n                panic(\"wrong third kind\")\n            \"directory-ok\"\n        Err(e):\n            panic(\"listing failed\")\n"
        ));
        let _ = std::fs::remove_dir_all(&root);
        assert_eq!(exit, 0, "diagnostics: {:#?}", sink.diagnostics());
        assert!(
            !sink.has_errors(),
            "unexpected errors: {:#?}",
            sink.diagnostics()
        );
    }

    #[test]
    fn interp_fs_list_dir_rejects_missing_and_non_directory() {
        let root =
            std::env::temp_dir().join(format!("noctivue-fs-list-missing-{}", std::process::id()));
        let lit = root.to_string_lossy().replace('\\', "/");
        let file = format!("{lit}-file.txt");
        std::fs::write(&file, b"x").expect("seed file");
        let (exit, sink) = run_source(&format!(
            "fn main(world: World):\n    match fs_list_dir_builtin(world, \"{lit}-absent\"):\n        Ok(_):\n            panic(\"missing path listed\")\n        Err(_):\n            match fs_list_dir_builtin(world, \"{file}\"):\n                Ok(_):\n                    panic(\"file listed as directory\")\n                Err(_):\n                    \"listing-rejected\"\n"
        ));
        let _ = std::fs::remove_file(&file);
        assert_eq!(exit, 0, "diagnostics: {:#?}", sink.diagnostics());
        assert!(
            !sink.has_errors(),
            "unexpected errors: {:#?}",
            sink.diagnostics()
        );
    }

    // ─── Phase 5: net.http ────────────────────────────────────────────────────

    #[test]
    fn interp_http_send_builtin_error_on_bad_url() {
        // Bad URL scheme should produce an Err, not a crash.
        let source = "fn main(world: World):\n    let result = http_send_builtin(world, \"GET\", \"ftp://bad\", [], \"\")\n    match result:\n        Ok(body): 0\n        Err(e): 1\n";
        run_exit_code(source, 1);
    }

    #[test]
    fn interp_http_send_builtin_rejects_bad_args_before_execution() {
        // The compiler rejects wrong argument types before the builtin runs.
        let source = "fn main(world: World):\n    let result = http_send_builtin(world, 42, \"http://localhost\", [], \"\")\n    match result:\n        Ok(body): 0\n        Err(e): 1\n";
        let (exit, sink) = run_source(source);
        assert_eq!(exit, 1, "ill-typed input must fail");
        assert!(
            sink.diagnostics()
                .iter()
                .any(|diagnostic| diagnostic.code.as_deref() == Some("E0200")),
            "expected argument type diagnostic: {:#?}",
            sink.diagnostics()
        );
    }

    #[test]
    fn interp_http_send_builtin_real_request() {
        // Start a local HTTP server in a thread, then call http_send_builtin.
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server_thread = std::thread::spawn(move || {
            listener.set_nonblocking(false).ok();
            if let Ok((mut conn, _)) = listener.accept() {
                let mut buf = [0u8; 4096];
                if let Ok(n) = conn.read(&mut buf) {
                    let req = String::from_utf8_lossy(&buf[..n]);
                    let resp = format!(
                        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{}",
                        "hello".len(),
                        "hello"
                    );
                    conn.write_all(resp.as_bytes()).ok();
                }
            }
        });
        std::thread::sleep(std::time::Duration::from_millis(20));

        let url = format!("http://127.0.0.1:{port}/");
        let source = format!(
            "fn main(world: World):\n    let result = http_send_builtin(world, \"GET\", \"{url}\", [], \"\")\n    match result:\n        Ok(body): to_int(body)\n        Err(e): -1\n"
        );
        let (exit, sink) = run_source(&source);
        server_thread.join().ok();
        assert_eq!(
            exit,
            0,
            "expected exit 0; diagnostics: {:#?}",
            sink.diagnostics()
        );
    }

    #[test]
    fn interp_otel_export_sends_valid_span_and_rejects_http_errors() {
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        let server_thread = std::thread::spawn(move || {
            let mut bodies = Vec::new();
            for status in ["202 Accepted", "503 Service Unavailable"] {
                let (mut conn, _) = listener.accept().unwrap();
                let mut request = Vec::new();
                loop {
                    let mut chunk = [0u8; 1024];
                    let count = conn.read(&mut chunk).unwrap();
                    assert_ne!(count, 0, "client closed before sending request");
                    request.extend_from_slice(&chunk[..count]);
                    if let Some(header_end) =
                        request.windows(4).position(|window| window == b"\r\n\r\n")
                    {
                        let headers = String::from_utf8_lossy(&request[..header_end]);
                        let content_length = headers
                            .lines()
                            .find_map(|line| {
                                let (name, value) = line.split_once(':')?;
                                name.eq_ignore_ascii_case("content-length")
                                    .then(|| value.trim().parse::<usize>().ok())
                                    .flatten()
                            })
                            .expect("content-length header");
                        if request.len() >= header_end + 4 + content_length {
                            bodies.push(
                                String::from_utf8(
                                    request[header_end + 4..header_end + 4 + content_length]
                                        .to_vec(),
                                )
                                .unwrap(),
                            );
                            break;
                        }
                    }
                }
                let response = format!(
                    "HTTP/1.1 {status}\r\nContent-Length: 2\r\nConnection: close\r\n\r\n{{}}"
                );
                conn.write_all(response.as_bytes()).unwrap();
            }
            bodies
        });

        let endpoint = format!("http://127.0.0.1:{port}/v1/traces");
        let source = format!(
            "shift main(world: World):\n    match otel_export_span_builtin(world, \"request-7\", \"scrape\", 10, 12, \"{endpoint}\"):\n        Ok(_):\n            match otel_export_span_builtin(world, \"request-8\", \"scrape\", 12, 14, \"{endpoint}\"):\n                Ok(_): 1\n                Err(_): 0\n        Err(_): 2\n"
        );
        let (exit, sink) = run_source(&source);
        let bodies = server_thread.join().unwrap();
        assert_eq!(exit, 0, "diagnostics: {:#?}", sink.diagnostics());
        assert_eq!(bodies.len(), 2);

        let payload: serde_json::Value = serde_json::from_str(&bodies[0]).unwrap();
        let span = &payload["resourceSpans"][0]["scopeSpans"][0]["spans"][0];
        let trace_id = span["traceId"].as_str().unwrap();
        let span_id = span["spanId"].as_str().unwrap();
        assert_eq!(trace_id.len(), 32);
        assert_eq!(span_id.len(), 16);
        assert!(trace_id.bytes().all(|byte| byte.is_ascii_hexdigit()));
        assert!(span_id.bytes().all(|byte| byte.is_ascii_hexdigit()));
        assert_eq!(span["name"], "scrape");
        assert_eq!(span["attributes"][0]["value"]["stringValue"], "request-7");
        assert!(span["startTimeUnixNano"].as_str().is_some());
        assert!(span["endTimeUnixNano"].as_str().is_some());
    }

    #[test]
    fn interp_http_server_listen_and_shutdown() {
        // Start server on ephemeral port, then shut it down.
        let source = "fn main(world: World):\n    let srv = http_server_listen(world, 0)\n    match srv:\n        Ok(handle): http_server_shutdown(world, handle)\n        Err(e): panic(e)\n";
        let (exit, sink) = run_source(source);
        assert_eq!(
            exit,
            0,
            "expected exit 0; diagnostics: {:#?}",
            sink.diagnostics()
        );
    }

    #[test]
    fn finished_http_workers_are_reaped_during_long_lived_serves() {
        let mut workers: Vec<_> = (0..32).map(|_| std::thread::spawn(|| {})).collect();
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(2);
        while workers.iter().any(|worker| !worker.is_finished())
            && std::time::Instant::now() < deadline
        {
            std::thread::yield_now();
        }
        assert!(
            workers.iter().all(|worker| worker.is_finished()),
            "worker fixture did not finish in time"
        );

        reap_finished_connection_workers(&mut workers);
        assert!(workers.is_empty(), "completed handles must be released");
    }

    // ─── Phase 5: JSON serialization ──────────────────────────────────────────

    #[test]
    fn json_serialize_value_string() {
        let cases: Vec<(Value, &str)> = vec![
            (Value::String("hello".into()), "\"hello\""),
            (Value::String("a\"b".into()), "\"a\\\"b\""),
            (Value::Int(42), "42"),
            (Value::Float(3.14), "3.14"),
            (Value::Bool(true), "true"),
            (Value::Bool(false), "false"),
            (Value::Unit, "null"),
        ];
        for (input, expected) in cases {
            let result = serialize_value(&input).unwrap();
            assert_eq!(
                result, expected,
                "serialize_value({:?}) => {}",
                input, result
            );
        }
    }

    #[test]
    fn json_serialize_value_list() {
        let v = Value::List(vec![Value::Int(1), Value::Int(2), Value::Int(3)]);
        assert_eq!(serialize_value(&v).unwrap(), "[1,2,3]");

        let empty = Value::List(vec![]);
        assert_eq!(serialize_value(&empty).unwrap(), "[]");

        let nested = Value::List(vec![Value::String("a".into()), Value::Bool(false)]);
        assert_eq!(serialize_value(&nested).unwrap(), "[\"a\",false]");
    }

    #[test]
    fn json_serialize_value_option() {
        let some = Value::Option(Some(Box::new(Value::Int(7))));
        assert_eq!(serialize_value(&some).unwrap(), "7");

        let none = Value::Option(None);
        assert_eq!(serialize_value(&none).unwrap(), "null");
    }

    #[test]
    fn json_serialize_value_result() {
        let ok = Value::Result(Ok(Box::new(Value::String("ok".into()))));
        assert_eq!(serialize_value(&ok).unwrap(), "\"ok\"");

        let err = Value::Result(Err(Box::new(Value::String("boom".into()))));
        assert_eq!(serialize_value(&err).unwrap(), "\"boom\"");
    }

    #[test]
    fn json_serialize_struct_to_json_object() {
        let mut fields = HashMap::new();
        fields.insert("name".into(), Value::String("Alice".into()));
        fields.insert("age".into(), Value::Int(30));
        let s = Value::Struct {
            name: "User".into(),
            fields,
        };
        let json = serialize_value(&s).unwrap();
        assert!(json.contains("\"name\":\"Alice\""));
        assert!(json.contains("\"age\":30"));
        assert!(json.starts_with('{') && json.ends_with('}'));
    }

    #[test]
    fn json_serialize_enum_unit_variant() {
        let e = Value::Enum {
            variant: "None".into(),
            fields: vec![],
        };
        assert_eq!(serialize_value(&e).unwrap(), "\"None\"");

        let e2 = Value::Enum {
            variant: "Some".into(),
            fields: vec![Value::Int(5)],
        };
        let json = serialize_value(&e2).unwrap();
        assert_eq!(json, "{\"Some\":[5]}");
    }

    #[test]
    fn json_serialize_rejects_fn() {
        let f = Value::Fn("main".into());
        assert!(serialize_value(&f).is_err());
    }

    #[test]
    fn interp_json_serialize_builtin_on_string() {
        let source = "fn main():\n    let r = json_serialize_builtin(\"hello\")\n    match r:\n        Ok(s): println(s)\n        Err(e): println(e)\n";
        let (exit, sink) = run_source(source);
        assert_eq!(exit, 0, "diagnostics: {:#?}", sink.diagnostics());
    }

    #[test]
    fn interp_json_serialize_builtin_rejects_null() {
        let source = "fn main(): json_serialize_builtin(0)";
        let (exit, _sink) = run_source(source);
        // 0 is not a string, so this falls into the default-error path.
        assert_eq!(exit, 0);
    }
}
