use serde_json::{json, Value as JsonValue};
use std::cell::RefCell;
use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::{Mutex, OnceLock};

const NODE_VERSION: &str = "v24.23.0";
const PROTOCOL_VERSION: u64 = 1;
const MAX_PROTOCOL_LINE: usize = 1024 * 1024;
const MAX_STRING_BYTES: usize = 1024 * 1024;
const MAX_ARGUMENTS: usize = 128;
static WORKER: OnceLock<Mutex<Option<NodeWorker>>> = OnceLock::new();

thread_local! {
    static LAST_CALL: RefCell<Option<Result<ForeignResult, String>>> = const { RefCell::new(None) };
}

const WORKER_SOURCE: &str = r#"
'use strict';
const readline = require('node:readline');
const rl = readline.createInterface({ input: process.stdin, crlfDelay: Infinity });
const write = process.stdout.write.bind(process.stdout);
console.log = (...args) => process.stderr.write(args.join(' ') + '\n');
console.warn = console.log;
console.error = console.log;

function fail(message) { throw new Error(message); }
function wellFormed(s) {
  for (let i = 0; i < s.length; i++) {
    const c = s.charCodeAt(i);
    if (c >= 0xD800 && c <= 0xDBFF) {
      if (++i >= s.length) return false;
      const next = s.charCodeAt(i);
      if (next < 0xDC00 || next > 0xDFFF) return false;
    } else if (c >= 0xDC00 && c <= 0xDFFF) {
      return false;
    }
  }
  return true;
}
function decode(arg) {
  if (!arg || typeof arg.type !== 'string') fail('malformed typed argument');
  if (arg.type === 'null') return null;
  if (!Object.hasOwn(arg, 'value')) fail('malformed typed argument');
  const v = arg.value;
  switch (arg.type) {
    case 'string':
      if (typeof v !== 'string' || !wellFormed(v)) fail('expected well-formed string argument');
      return v;
    case 'bool':
      if (typeof v !== 'boolean') fail('expected boolean argument');
      return v;
    case 'i8': case 'i16': case 'i32': case 'u8': case 'u16': case 'u32':
      if (!Number.isInteger(v)) fail('expected integer argument');
      break;
    case 'i64': case 'u64':
      if (!Number.isSafeInteger(v)) fail('64-bit integer is outside the JavaScript safe-integer range');
      break;
    case 'f32': case 'f64':
      if (typeof v !== 'number' || !Number.isFinite(v)) fail('expected finite number argument');
      return v;
    default:
      fail('unsupported typed argument ' + arg.type);
  }
  const bounds = {
    i8: [-128, 127], u8: [0, 255],
    i16: [-32768, 32767], u16: [0, 65535],
    i32: [-2147483648, 2147483647], u32: [0, 4294967295],
    i64: [-9007199254740991, 9007199254740991],
    u64: [0, 9007199254740991]
  }[arg.type];
  if (v < bounds[0] || v > bounds[1]) fail('integer argument is out of range for ' + arg.type);
  return v;
}
function encode(value, expected) {
  if (value === null) return { type: 'null' };
  if (value === undefined) return { type: 'undefined' };
  switch (expected) {
    case 'string':
      if (typeof value !== 'string' || !wellFormed(value)) fail('expected a well-formed string result');
      return { type: 'string', value };
    case 'bool':
      if (typeof value !== 'boolean') fail('expected a boolean result');
      return { type: 'bool', value };
    case 'i8': case 'i16': case 'i32': case 'u8': case 'u16': case 'u32':
    case 'i64': case 'u64':
      return { type: expected, value: decode({ type: expected, value }) };
    case 'f32': case 'f64':
      if (typeof value !== 'number' || !Number.isFinite(value)) fail('expected a finite number result');
      return { type: expected, value };
    case 'unit':
      if (value !== undefined) fail('expected an undefined result for Unit');
      return { type: 'unit' };
    default:
      fail('unsupported result type ' + expected);
  }
}
rl.on('line', (line) => {
  let request;
  try {
    request = JSON.parse(line);
    if (request.protocol !== 1 || !Number.isSafeInteger(request.id)) fail('invalid protocol header');
    if (typeof request.module !== 'string' || typeof request.export !== 'string') fail('invalid module or export');
    if (!Array.isArray(request.args) || request.args.length > 128) fail('invalid argument list');
    const mod = require(request.module);
    const descriptor = Object.getOwnPropertyDescriptor(mod, request.export);
    if (!descriptor || !Object.hasOwn(descriptor, 'value') || typeof descriptor.value !== 'function') {
      fail('missing own function export ' + request.export);
    }
    const args = request.args.map(decode);
    const result = descriptor.value(...args);
    if (result !== null && result !== undefined &&
        (typeof result === 'object' || typeof result === 'function') &&
        typeof result.then === 'function') {
      Promise.resolve(result).catch(() => {});
      fail('Promise results are not supported');
    }
    write(JSON.stringify({ protocol: 1, id: request.id, ok: true, value: encode(result, request.returns) }) + '\n');
  } catch (error) {
    const message = error && typeof error.message === 'string' ? error.message : String(error);
    const stack = error && typeof error.stack === 'string' ? error.stack : '';
    write(JSON.stringify({
      protocol: 1,
      id: request && request.id,
      ok: false,
      error: { message, stack }
    }) + '\n');
  }
});
"#;

#[derive(Clone, Debug, PartialEq)]
pub enum ForeignValue {
    Unit,
    Null,
    Bool(bool),
    I8(i8),
    U8(u8),
    I16(i16),
    U16(u16),
    I32(i32),
    U32(u32),
    I64(i64),
    U64(u64),
    F32(f32),
    F64(f64),
    String(String),
}

#[derive(Clone, Debug, PartialEq)]
pub enum ForeignResult {
    Value(ForeignValue),
    Null,
    Undefined,
}

pub fn invoke(
    module: &str,
    export: &str,
    arguments: &[ForeignValue],
    returns: &str,
) -> Result<ForeignResult, String> {
    if arguments.len() > MAX_ARGUMENTS {
        return Err(format!(
            "foreign-runtime call has {} arguments; maximum is {MAX_ARGUMENTS}",
            arguments.len()
        ));
    }
    if module.is_empty() || export.is_empty() {
        return Err("foreign-runtime module path and export name must not be empty".to_string());
    }

    let args = arguments
        .iter()
        .map(argument_json)
        .collect::<Result<Vec<_>, _>>()?;
    let worker = WORKER.get_or_init(|| Mutex::new(None));
    let mut slot = worker
        .lock()
        .map_err(|_| "foreign-runtime worker lock is poisoned".to_string())?;
    if slot.is_none() {
        *slot = Some(NodeWorker::spawn().map_err(|error| error.to_string())?);
    }
    let result = slot
        .as_mut()
        .expect("worker initialized above")
        .call(module, export, args, returns);
    match result {
        Ok(value) => Ok(value),
        Err(WorkerError::JavaScript(error)) => Err(error),
        Err(WorkerError::Protocol(error)) => {
            *slot = None;
            Err(error)
        }
    }
}

pub fn record_result(result: Result<ForeignResult, String>) -> i32 {
    let status = match &result {
        Ok(ForeignResult::Value(_)) => 0,
        Ok(ForeignResult::Null | ForeignResult::Undefined) => 1,
        Err(_) => -1,
    };
    LAST_CALL.with(|last| *last.borrow_mut() = Some(result));
    status
}

pub fn last_value() -> Result<ForeignValue, String> {
    LAST_CALL.with(|last| match last.borrow().as_ref() {
        Some(Ok(ForeignResult::Value(value))) => Ok(value.clone()),
        Some(Ok(ForeignResult::Null | ForeignResult::Undefined)) => Err(last_error_message(
            "foreign-runtime returned null or undefined",
        )),
        Some(Err(error)) => Err(error.clone()),
        None => Err("foreign-runtime result was requested before a call".to_string()),
    })
}

pub fn last_error() -> String {
    LAST_CALL.with(|last| match last.borrow().as_ref() {
        Some(Err(error)) => error.clone(),
        Some(Ok(ForeignResult::Null | ForeignResult::Undefined)) => {
            "foreign-runtime returned null or undefined for a non-optional result".to_string()
        }
        Some(Ok(ForeignResult::Value(_))) => {
            "foreign-runtime error was requested after a successful call".to_string()
        }
        None => "foreign-runtime error was requested before a call".to_string(),
    })
}

fn last_error_message(message: &str) -> String {
    format!("{message} for a non-optional result")
}

pub fn fail(message: &str) -> ! {
    let header = crate::make_noct_string(message);
    unsafe { crate::noctivue_rt_panic(header, crate::NOCTIVUE_TRAP_EXIT_CODE) }
}

fn argument_json(value: &ForeignValue) -> Result<JsonValue, String> {
    let (kind, value) = match value {
        ForeignValue::Unit => {
            return Err("Unit is not supported as a foreign-runtime argument".to_string())
        }
        ForeignValue::Null => return Ok(json!({ "type": "null" })),
        ForeignValue::Bool(value) => ("bool", json!(value)),
        ForeignValue::I8(value) => ("i8", json!(value)),
        ForeignValue::U8(value) => ("u8", json!(value)),
        ForeignValue::I16(value) => ("i16", json!(value)),
        ForeignValue::U16(value) => ("u16", json!(value)),
        ForeignValue::I32(value) => ("i32", json!(value)),
        ForeignValue::U32(value) => ("u32", json!(value)),
        ForeignValue::I64(value) => {
            if value.unsigned_abs() > 9_007_199_254_740_991 {
                return Err(format!(
                    "foreign-runtime i64 value {value} exceeds JavaScript's safe-integer range ±9007199254740991"
                ));
            }
            ("i64", json!(value))
        }
        ForeignValue::U64(value) => {
            if *value > 9_007_199_254_740_991 {
                return Err(format!(
                    "foreign-runtime u64 value {value} exceeds JavaScript's safe-integer range 0..=9007199254740991"
                ));
            }
            ("u64", json!(value))
        }
        ForeignValue::F32(value) => {
            if !value.is_finite() {
                return Err("foreign-runtime f32 arguments must be finite".to_string());
            }
            ("f32", json!(value))
        }
        ForeignValue::F64(value) => {
            if !value.is_finite() {
                return Err("foreign-runtime f64 arguments must be finite".to_string());
            }
            ("f64", json!(value))
        }
        ForeignValue::String(value) => {
            if value.len() > MAX_STRING_BYTES {
                return Err(format!(
                    "foreign-runtime string argument exceeds {MAX_STRING_BYTES} bytes"
                ));
            }
            ("string", json!(value))
        }
    };
    Ok(json!({ "type": kind, "value": value }))
}

fn parse_result(value: &JsonValue, expected: &str) -> Result<ForeignResult, String> {
    let kind = value
        .get("type")
        .and_then(JsonValue::as_str)
        .ok_or_else(|| "worker response is missing a typed value".to_string())?;
    if kind == "null" {
        return Ok(ForeignResult::Null);
    }
    if kind == "undefined" {
        return Ok(ForeignResult::Undefined);
    }
    if kind == "unit" && expected == "unit" {
        return Ok(ForeignResult::Value(ForeignValue::Unit));
    }
    if kind != expected {
        return Err(format!(
            "worker returned `{kind}` for declared `{expected}` result"
        ));
    }
    let raw = value
        .get("value")
        .ok_or_else(|| "worker typed result is missing `value`".to_string())?;
    let result = match expected {
        "bool" => ForeignValue::Bool(
            raw.as_bool()
                .ok_or_else(|| "worker returned an invalid bool".to_string())?,
        ),
        "i8" => ForeignValue::I8(number(raw, i8::MIN as i64, i8::MAX as i64)? as i8),
        "u8" => ForeignValue::U8(number(raw, 0, u8::MAX as i64)? as u8),
        "i16" => ForeignValue::I16(number(raw, i16::MIN as i64, i16::MAX as i64)? as i16),
        "u16" => ForeignValue::U16(number(raw, 0, u16::MAX as i64)? as u16),
        "i32" => ForeignValue::I32(number(raw, i32::MIN as i64, i32::MAX as i64)? as i32),
        "u32" => ForeignValue::U32(number(raw, 0, u32::MAX as i64)? as u32),
        "i64" => {
            let value = number(raw, -9_007_199_254_740_991, 9_007_199_254_740_991)?;
            ForeignValue::I64(value)
        }
        "u64" => {
            let value = number(raw, 0, 9_007_199_254_740_991)?;
            ForeignValue::U64(value as u64)
        }
        "f32" => {
            let value = raw
                .as_f64()
                .filter(|value| value.is_finite())
                .ok_or_else(|| "worker returned an invalid f32".to_string())?;
            ForeignValue::F32(value as f32)
        }
        "f64" => ForeignValue::F64(
            raw.as_f64()
                .filter(|value| value.is_finite())
                .ok_or_else(|| "worker returned an invalid f64".to_string())?,
        ),
        "string" => {
            let value = raw
                .as_str()
                .ok_or_else(|| "worker returned an invalid string".to_string())?;
            if value.len() > MAX_STRING_BYTES {
                return Err(format!(
                    "foreign-runtime string result exceeds {MAX_STRING_BYTES} bytes"
                ));
            }
            ForeignValue::String(value.to_string())
        }
        "unit" => unreachable!("Unit result was handled before requiring a value"),
        other => return Err(format!("unsupported foreign-runtime result type `{other}`")),
    };
    Ok(ForeignResult::Value(result))
}

fn number(value: &JsonValue, min: i64, max: i64) -> Result<i64, String> {
    let value = value
        .as_i64()
        .ok_or_else(|| "worker returned an invalid integer".to_string())?;
    if !(min..=max).contains(&value) {
        return Err(format!(
            "worker integer result {value} is outside {min}..={max}"
        ));
    }
    Ok(value)
}

fn validate_node_version(version: &str) -> Result<(), String> {
    if version != NODE_VERSION {
        return Err(format!(
            "foreign-runtime requires Node {NODE_VERSION}; found `{version}`"
        ));
    }
    Ok(())
}

struct NodeWorker {
    child: Child,
    input: ChildStdin,
    output: BufReader<ChildStdout>,
    next_id: u64,
}

enum WorkerError {
    JavaScript(String),
    Protocol(String),
}

impl NodeWorker {
    fn spawn() -> Result<Self, String> {
        let executable = std::env::var_os("NOCT_NODE").unwrap_or_else(|| "node".into());
        let version = Command::new(&executable)
            .arg("--version")
            .output()
            .map_err(|error| {
                format!(
                    "cannot start Node runtime `{}`: {error}",
                    executable.to_string_lossy()
                )
            })?;
        if !version.status.success() {
            return Err(format!(
                "Node runtime version check failed with {}: {}",
                version.status,
                String::from_utf8_lossy(&version.stderr).trim()
            ));
        }
        let version = std::str::from_utf8(&version.stdout)
            .map_err(|error| format!("Node version output is not UTF-8: {error}"))?
            .trim();
        validate_node_version(version)?;

        let current_dir = std::env::current_exe()
            .map_err(|error| {
                format!("cannot locate executable for Node module resolution: {error}")
            })?
            .parent()
            .ok_or_else(|| "executable path has no parent directory".to_string())?
            .to_path_buf();
        let mut child = Command::new(&executable)
            .arg("-e")
            .arg(WORKER_SOURCE)
            .current_dir(current_dir)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .map_err(|error| format!("cannot start Node worker: {error}"))?;
        let input = child
            .stdin
            .take()
            .ok_or_else(|| "Node worker stdin was not available".to_string())?;
        let output = child
            .stdout
            .take()
            .ok_or_else(|| "Node worker stdout was not available".to_string())?;
        Ok(Self {
            child,
            input,
            output: BufReader::new(output),
            next_id: 1,
        })
    }

    fn call(
        &mut self,
        module: &str,
        export: &str,
        args: Vec<JsonValue>,
        returns: &str,
    ) -> Result<ForeignResult, WorkerError> {
        let id = self.next_id;
        self.next_id = self.next_id.wrapping_add(1).max(1);
        let request = json!({
            "protocol": PROTOCOL_VERSION,
            "id": id,
            "module": module,
            "export": export,
            "args": args,
            "returns": returns
        });
        serde_json::to_writer(&mut self.input, &request).map_err(|error| {
            WorkerError::Protocol(format!("cannot encode worker request: {error}"))
        })?;
        self.input
            .write_all(b"\n")
            .and_then(|_| self.input.flush())
            .map_err(|error| {
                WorkerError::Protocol(format!("cannot write worker request: {error}"))
            })?;

        let mut line = String::new();
        let read = self.output.read_line(&mut line).map_err(|error| {
            WorkerError::Protocol(format!("cannot read worker response: {error}"))
        })?;
        if read == 0 {
            let status = self.child.try_wait().ok().flatten();
            return Err(WorkerError::Protocol(format!(
                "Node worker closed its protocol stream (status: {status:?})"
            )));
        }
        if line.len() > MAX_PROTOCOL_LINE {
            return Err(WorkerError::Protocol(format!(
                "Node worker response exceeded {MAX_PROTOCOL_LINE} bytes"
            )));
        }
        let response: JsonValue = serde_json::from_str(&line).map_err(|error| {
            WorkerError::Protocol(format!("Node worker returned malformed JSON: {error}"))
        })?;
        if response.get("protocol").and_then(JsonValue::as_u64) != Some(PROTOCOL_VERSION)
            || response.get("id").and_then(JsonValue::as_u64) != Some(id)
        {
            return Err(WorkerError::Protocol(
                "Node worker returned a mismatched protocol version or request id".to_string(),
            ));
        }
        match response.get("ok").and_then(JsonValue::as_bool) {
            Some(true) => {
                let value = response.get("value").ok_or_else(|| {
                    WorkerError::Protocol("Node worker response is missing `value`".to_string())
                })?;
                parse_result(value, returns).map_err(WorkerError::Protocol)
            }
            Some(false) => {
                let error = response.get("error").ok_or_else(|| {
                    WorkerError::Protocol(
                        "Node worker error response is missing `error`".to_string(),
                    )
                })?;
                let message = error
                    .get("message")
                    .and_then(JsonValue::as_str)
                    .unwrap_or("JavaScript call failed");
                let stack = error.get("stack").and_then(JsonValue::as_str).unwrap_or("");
                let detail = if stack.is_empty() {
                    message.to_string()
                } else {
                    format!("{message}\n{stack}")
                };
                Err(WorkerError::JavaScript(format!(
                    "foreign-runtime JavaScript call failed: {detail}"
                )))
            }
            _ => Err(WorkerError::Protocol(
                "Node worker response is missing boolean `ok`".to_string(),
            )),
        }
    }
}

impl Drop for NodeWorker {
    fn drop(&mut self) {
        let _ = self.input.flush();
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn exact_node_version_is_required() {
        assert!(validate_node_version("v24.23.0").is_ok());
        let error = validate_node_version("v25.2.1").unwrap_err();
        assert!(error.contains("requires Node v24.23.0"), "{error}");
    }

    #[test]
    fn integer_and_string_arguments_enforce_boundary_limits() {
        let error = argument_json(&ForeignValue::I64(i64::MAX)).unwrap_err();
        assert!(error.contains("safe-integer range"), "{error}");
        let error = argument_json(&ForeignValue::F64(f64::INFINITY)).unwrap_err();
        assert!(error.contains("must be finite"), "{error}");
        let error =
            argument_json(&ForeignValue::String("x".repeat(MAX_STRING_BYTES + 1))).unwrap_err();
        assert!(error.contains("exceeds"), "{error}");
    }

    #[test]
    fn parses_typed_values_and_distinguishes_null_from_undefined() {
        assert_eq!(
            parse_result(&json!({"type":"string","value":"1.2.3"}), "string").unwrap(),
            ForeignResult::Value(ForeignValue::String("1.2.3".to_string()))
        );
        assert_eq!(
            parse_result(&json!({"type":"null"}), "string").unwrap(),
            ForeignResult::Null
        );
        assert_eq!(
            parse_result(&json!({"type":"undefined"}), "string").unwrap(),
            ForeignResult::Undefined
        );
        assert!(parse_result(&json!({"type":"string","value":2}), "string").is_err());
    }

    #[test]
    fn node_worker_round_trips_semver_fixture_when_required() {
        if std::env::var("NOCT_REQUIRE_NODE_WORKER").as_deref() != Ok("1") {
            return;
        }
        let directory =
            std::env::temp_dir().join(format!("noctivue-node-worker-{}", std::process::id()));
        std::fs::create_dir_all(&directory).unwrap();
        let module = directory.join("fixture.cjs");
        std::fs::write(
            &module,
            "module.exports = {\n\
               compare: (a, b) => a.localeCompare(b),\n\
               valid: (v) => /^\\\\d+\\\\.\\\\d+\\\\.\\\\d+$/.test(v) ? v : null,\n\
               undefinedValue: () => undefined,\n\
               fail: () => { throw new Error('fixture failure'); },\n\
               corruptProtocol: () => { process.stdout.write('not-json\\\\n'); return 'ok'; }\n\
             };\n",
        )
        .unwrap();
        let module = module.to_str().expect("UTF-8 temp path");
        assert_eq!(
            invoke(
                module,
                "compare",
                &[
                    ForeignValue::String("1.0.0".to_string()),
                    ForeignValue::String("2.0.0".to_string())
                ],
                "i32"
            )
            .unwrap(),
            ForeignResult::Value(ForeignValue::I32(-1))
        );
        assert_eq!(
            invoke(
                module,
                "valid",
                &[ForeignValue::String("invalid".to_string())],
                "string"
            )
            .unwrap(),
            ForeignResult::Null
        );
        assert_eq!(
            invoke(module, "undefinedValue", &[], "string").unwrap(),
            ForeignResult::Undefined
        );
        let error = invoke(module, "fail", &[], "string").unwrap_err();
        assert!(error.contains("fixture failure"), "{error}");
        let error = invoke(module, "corruptProtocol", &[], "string").unwrap_err();
        assert!(error.contains("malformed JSON"), "{error}");
        assert_eq!(
            invoke(
                module,
                "compare",
                &[
                    ForeignValue::String("1.0.0".to_string()),
                    ForeignValue::String("2.0.0".to_string())
                ],
                "i32"
            )
            .unwrap(),
            ForeignResult::Value(ForeignValue::I32(-1))
        );
        let _ = std::fs::remove_dir_all(directory);
    }
}
