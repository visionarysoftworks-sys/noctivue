//! HIR type representation — the resolved, normalised view of all types.
//!
//! `Ty` is the canonical type after lowering from `ast::TypeExpr`.  It is used
//! throughout the HIR and type-checker.  Monomorphised generics remain as
//! `Named` until a later lowering pass (out of scope for M0).

/// Execution mode for HIR functions and values.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum Mode {
    /// Native mode: ownership + borrowing, stack allocation, move semantics
    Native,
    /// Managed mode: ARC reference counting, heap allocation, cycle mitigation
    Managed,
}

impl std::fmt::Display for Mode {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Mode::Native => write!(f, "native"),
            Mode::Managed => write!(f, "managed"),
        }
    }
}

/// A resolved type.
#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum Ty {
    // ── Primitives ─────────────────────────────────────────────────────────
    Int,
    Int8,
    Int16,
    Int32,
    UInt,
    UInt8,
    UInt16,
    UInt32,
    Float,
    Float32,
    Bool,
    Char,
    String,
    /// The empty / void type `()`.
    Unit,

    // ── Nominal / generic ──────────────────────────────────────────────────
    /// A named type (struct, enum, alias, or unresolved generic).  Generic
    /// arguments are preserved but not monomorphised in M0.
    Named(std::string::String, Vec<Ty>),
    /// A C ABI raw pointer. The bool is true for `*mut T`, false for `*const T`.
    Pointer(Box<Ty>, bool),
    /// A checked borrow. The bool is true for `&mut T`, false for `&T`.
    Reference(Box<Ty>, bool),

    // ── Standard wrappers ─────────────────────────────────────────────────
    /// `Option<T>` — absence without null.
    Option(Box<Ty>),
    /// `Result<T, E>` — fallible computation.
    Result(Box<Ty>, Box<Ty>),
    /// Opaque handle returned by `spawn`; carries the async function's result
    /// type for `await`.
    TaskHandle(Box<Ty>),

    // ── Compound ──────────────────────────────────────────────────────────
    /// `[T]` — growable list / array.
    List(Box<Ty>),
    /// `[T; N]` — fixed-size array.
    FixedArray(Box<Ty>, usize),
    /// `(A, B, …)` — tuple.
    Tuple(Vec<Ty>),
    /// `(A, B) -> C` — function type.
    Fn(Vec<Ty>, Box<Ty>),

    // ── Pointers ─────────────────────────────────────────────────────────
    // ── Inference sentinels ───────────────────────────────────────────────
    /// Placeholder during inference — type not yet determined.
    Unknown,
    /// Propagation sentinel — a type error was already reported for this
    /// expression, so downstream errors on this value should be suppressed.
    Error,
}

impl Ty {
    pub fn is_signed_integer(&self) -> bool {
        matches!(self, Ty::Int | Ty::Int8 | Ty::Int16 | Ty::Int32)
    }

    pub fn is_unsigned_integer(&self) -> bool {
        matches!(self, Ty::UInt | Ty::UInt8 | Ty::UInt16 | Ty::UInt32)
    }

    pub fn is_integer(&self) -> bool {
        self.is_signed_integer() || self.is_unsigned_integer()
    }

    pub fn is_float(&self) -> bool {
        matches!(self, Ty::Float | Ty::Float32)
    }

    pub fn is_raw_ptr(&self) -> bool {
        matches!(self, Ty::Pointer(_, _))
            || matches!(self, Ty::Named(name, args) if name == "Ptr" && args.len() == 1)
    }

    /// If `self` is a raw pointer type, return its pointee type.
    pub fn pointee(&self) -> Option<&Ty> {
        match self {
            Ty::Pointer(inner, _) => Some(inner),
            Ty::Named(name, args) if name == "Ptr" && args.len() == 1 => args.first(),
            _ => None,
        }
    }

    pub fn integer_width(&self) -> Option<u8> {
        match self {
            Ty::Int | Ty::UInt => Some(64),
            Ty::Int8 | Ty::UInt8 => Some(8),
            Ty::Int16 | Ty::UInt16 => Some(16),
            Ty::Int32 | Ty::UInt32 => Some(32),
            _ => None,
        }
    }

    pub fn float_width(&self) -> Option<u8> {
        match self {
            Ty::Float32 => Some(32),
            Ty::Float => Some(64),
            _ => None,
        }
    }

    /// Returns `true` if this type is `Result<_, _>` or `Option<_>`, meaning
    /// the `?` operator may be applied to it.
    pub fn is_fallible(&self) -> bool {
        matches!(self, Ty::Result(_, _) | Ty::Option(_))
    }

    /// If `self` is `Result<T, E>`, return `T`.  If `Option<T>`, return `T`.
    /// Returns `None` otherwise.
    pub fn unwrap_fallible(&self) -> Option<Ty> {
        match self {
            Ty::Result(ok, _) => Some(*ok.clone()),
            Ty::Option(inner) => Some(*inner.clone()),
            _ => None,
        }
    }

    /// Return `true` when this type is the `Error` sentinel.
    pub fn is_error(&self) -> bool {
        matches!(self, Ty::Error)
    }

    /// Return `true` when this type is `Unknown`.
    pub fn is_unknown(&self) -> bool {
        matches!(self, Ty::Unknown)
    }

    /// Structural equality check that treats `Error` and `Unknown` as
    /// compatible with anything (so we don't cascade-report after the first
    /// error).
    pub fn compatible_with(&self, other: &Ty) -> bool {
        if self.is_error() || other.is_error() {
            return true;
        }
        if self.is_unknown() || other.is_unknown() {
            return true;
        }
        // Recurse into wrapper types so that partial inference (Unknown in a
        // type argument) is accepted rather than triggering a cascade.
        match (self, other) {
            (Ty::Option(a), Ty::Option(b)) => a.compatible_with(b),
            (Ty::Result(a_ok, a_err), Ty::Result(b_ok, b_err)) => {
                a_ok.compatible_with(b_ok) && a_err.compatible_with(b_err)
            }
            (Ty::TaskHandle(a), Ty::TaskHandle(b)) => a.compatible_with(b),
            (Ty::List(a), Ty::List(b)) => a.compatible_with(b),
            (Ty::FixedArray(a, alen), Ty::FixedArray(b, blen)) => {
                alen == blen && a.compatible_with(b)
            }
            (Ty::Pointer(a, a_mut), Ty::Pointer(b, b_mut)) => {
                (a.is_unknown() || b.is_unknown() || a_mut == b_mut) && a.compatible_with(b)
            }
            (Ty::Reference(a, expected_mut), Ty::Reference(b, actual_mut)) => {
                (!expected_mut || *actual_mut) && a.compatible_with(b)
            }
            (Ty::Tuple(a), Ty::Tuple(b)) => {
                a.len() == b.len() && a.iter().zip(b.iter()).all(|(x, y)| x.compatible_with(y))
            }
            (Ty::Fn(ap, ar), Ty::Fn(bp, br)) => {
                ap.len() == bp.len()
                    && ap.iter().zip(bp.iter()).all(|(x, y)| x.compatible_with(y))
                    && ar.compatible_with(br)
            }
            _ => self == other,
        }
    }
}

/// Host effects in this set require an explicit `World` capability as their
/// first source-level argument. The capability is injected only for
/// `main(world: World)`; these names are shared by type checking, interpretation,
/// and NIR lowering so the erased runtime argument stays consistent.
pub fn builtin_requires_world(name: &str) -> bool {
    matches!(
        name,
        "sleep_builtin"
            | "exit_builtin"
            | "args_builtin"
            | "task_cancel_builtin"
            | "fs_read_text"
            | "fs_write_text"
            | "fs_read_bytes"
            | "fs_write_bytes"
            | "fs_exists"
            | "fs_list_dir_builtin"
            | "fs_modified_millis_builtin"
            | "io_write"
            | "io_writeln"
            | "env_get_builtin"
            | "env_set_builtin"
            | "config_get_builtin"
            | "process_run_builtin"
            | "http_send_builtin"
            | "http_server_listen"
            | "http_server_register_route"
            | "http_server_serve_loop"
            | "http_server_shutdown"
            | "dotenv_load_builtin"
            | "log_emit_builtin"
            | "otel_export_span_builtin"
            | "db_open_builtin"
            | "db_exec_builtin"
            | "db_query_builtin"
            | "db_close_builtin"
            | "time_mono_ms_builtin"
            | "time_unix_ms_builtin"
            | "rng_seed_builtin"
            | "rng_next_builtin"
    )
}

pub fn is_world_capability(ty: &Ty) -> bool {
    matches!(ty, Ty::Named(name, args) if name == "World" && args.is_empty())
}

impl std::fmt::Display for Ty {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Ty::Int => write!(f, "Int"),
            Ty::Int8 => write!(f, "Int8"),
            Ty::Int16 => write!(f, "Int16"),
            Ty::Int32 => write!(f, "Int32"),
            Ty::UInt => write!(f, "UInt"),
            Ty::UInt8 => write!(f, "UInt8"),
            Ty::UInt16 => write!(f, "UInt16"),
            Ty::UInt32 => write!(f, "UInt32"),
            Ty::Float => write!(f, "Float"),
            Ty::Float32 => write!(f, "Float32"),
            Ty::Bool => write!(f, "Bool"),
            Ty::Char => write!(f, "Char"),
            Ty::String => write!(f, "String"),
            Ty::Unit => write!(f, "()"),
            Ty::Named(name, args) if args.is_empty() => write!(f, "{name}"),
            Ty::Named(name, args) => {
                write!(f, "{name}[")?;
                for (i, a) in args.iter().enumerate() {
                    if i > 0 {
                        write!(f, ", ")?;
                    }
                    write!(f, "{a}")?;
                }
                write!(f, "]")
            }
            Ty::Pointer(inner, is_mut) => {
                write!(f, "*{} {inner}", if *is_mut { "mut" } else { "const" })
            }
            Ty::Reference(inner, is_mut) => {
                write!(f, "&{}{}", if *is_mut { "mut " } else { "" }, inner)
            }
            Ty::Option(inner) => write!(f, "Option[{inner}]"),
            Ty::Result(ok, err) => write!(f, "Result[{ok}, {err}]"),
            Ty::TaskHandle(result) => write!(f, "TaskHandle[{result}]"),
            Ty::List(inner) => write!(f, "[{inner}]"),
            Ty::FixedArray(inner, len) => write!(f, "[{inner}; {len}]"),
            Ty::Tuple(elems) => {
                write!(f, "(")?;
                for (i, e) in elems.iter().enumerate() {
                    if i > 0 {
                        write!(f, ", ")?;
                    }
                    write!(f, "{e}")?;
                }
                write!(f, ")")
            }
            Ty::Fn(params, ret) => {
                write!(f, "(")?;
                for (i, p) in params.iter().enumerate() {
                    if i > 0 {
                        write!(f, ", ")?;
                    }
                    write!(f, "{p}")?;
                }
                write!(f, ") -> {ret}")
            }
            Ty::Unknown => write!(f, "?"),
            Ty::Error => write!(f, "<error>"),
        }
    }
}
