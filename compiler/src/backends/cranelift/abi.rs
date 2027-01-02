//! Extern-"C" runtime boundary for the Cranelift backend.
//!
//! The backend never emits host I/O, allocation, or trapping itself: every
//! such operation lowers to an ordinary call of one of the symbols below,
//! all defined in `runtime-native` (Phase 3, Step 1 pulls this forward
//! minimally; the full runtime surface is Step 4).
//!
//! ## String model
//!
//! A Noctivue `String` is a single `i64` holding a pointer to a 16-byte
//! heap header `(data: *const u8, len: usize)` — see
//! `runtime-native/src/lib.rs`. Single-pointer (not `(ptr, len)` pairs)
//! is what keeps NIR's `ValueId -> exactly one Cranelift Value` mapping
//! intact through Phis, merges, calls, and returns. Every signature below
//! that mentions "str" means one `I64` header pointer.

/// `noctivue_rt_print(str: I64)`.
pub const NOCTIVUE_RT_PRINT: &str = "noctivue_rt_print";
/// `noctivue_rt_alloc(bytes: I64) -> I64` — zeroed native aggregate storage.
pub const NOCTIVUE_RT_ALLOC: &str = "noctivue_rt_alloc";
/// `noctivue_rt_alloc_bytes(bytes: I64) -> I64` — individually freeable storage.
pub const NOCTIVUE_RT_ALLOC_BYTES: &str = "noctivue_rt_alloc_bytes";
/// `noctivue_rt_closure_new(func_ptr: I64, env_ptr: I64, env_bytes: I64) -> I64`.
pub const NOCTIVUE_RT_CLOSURE_NEW: &str = "noctivue_rt_closure_new";
/// `noctivue_rt_closure_release(handle: I64)`.
pub const NOCTIVUE_RT_CLOSURE_RELEASE: &str = "noctivue_rt_closure_release";
/// `noctivue_rt_closure_retain(handle: I64)`.
pub const NOCTIVUE_RT_CLOSURE_RETAIN: &str = "noctivue_rt_closure_retain";
/// `noctivue_rt_closure_func(handle: I64) -> I64`.
pub const NOCTIVUE_RT_CLOSURE_FUNC: &str = "noctivue_rt_closure_func";
/// `noctivue_rt_closure_env(handle: I64) -> I64`.
pub const NOCTIVUE_RT_CLOSURE_ENV: &str = "noctivue_rt_closure_env";
/// `noctivue_rt_realloc_bytes(ptr: I64, bytes: I64) -> I64`.
pub const NOCTIVUE_RT_REALLOC_BYTES: &str = "noctivue_rt_realloc_bytes";
/// `noctivue_rt_free_bytes(ptr: I64)`.
pub const NOCTIVUE_RT_FREE_BYTES: &str = "noctivue_rt_free_bytes";
/// `noctivue_rt_byte_buffer_op(op, handle, index, value) -> I64`.
pub const NOCTIVUE_RT_BYTE_BUFFER_OP: &str = "noctivue_rt_byte_buffer_op";
/// `noctivue_rt_ordered_map_op(op, handle, key, value, index, comparator, key_kind) -> I64`.
pub const NOCTIVUE_RT_ORDERED_MAP_OP: &str = "noctivue_rt_ordered_map_op";
/// `noctivue_rt_arc_alloc(value: I64) -> I64` — allocate an ARC header
/// carrying one machine-word payload and return its opaque handle.
pub const NOCTIVUE_RT_ARC_ALLOC: &str = "noctivue_rt_arc_alloc";
/// `noctivue_rt_arc_retain(handle: I64)` — add one strong reference.
pub const NOCTIVUE_RT_ARC_RETAIN: &str = "noctivue_rt_arc_retain";
/// `noctivue_rt_arc_load(handle: I64) -> I64` — read a word payload.
pub const NOCTIVUE_RT_ARC_LOAD: &str = "noctivue_rt_arc_load";
/// `noctivue_rt_arc_release(handle: I64)` — release one strong reference.
pub const NOCTIVUE_RT_ARC_RELEASE: &str = "noctivue_rt_arc_release";
/// `noctivue_rt_weak_create(handle: I64) -> I64` — create a non-owning weak handle.
pub const NOCTIVUE_RT_WEAK_CREATE: &str = "noctivue_rt_weak_create";
/// `noctivue_rt_weak_load(handle: I64) -> I64` — upgrade to Option<Arc>.
pub const NOCTIVUE_RT_WEAK_LOAD: &str = "noctivue_rt_weak_load";
pub const NOCTIVUE_RT_WEAK_RETAIN: &str = "noctivue_rt_weak_retain";
pub const NOCTIVUE_RT_WEAK_RELEASE: &str = "noctivue_rt_weak_release";
/// `noctivue_rt_unowned_create(handle: I64) -> I64`.
pub const NOCTIVUE_RT_UNOWNED_CREATE: &str = "noctivue_rt_unowned_create";
/// `noctivue_rt_unowned_load(handle: I64) -> I64`.
pub const NOCTIVUE_RT_UNOWNED_LOAD: &str = "noctivue_rt_unowned_load";
pub const NOCTIVUE_RT_UNOWNED_RETAIN: &str = "noctivue_rt_unowned_retain";
pub const NOCTIVUE_RT_UNOWNED_RELEASE: &str = "noctivue_rt_unowned_release";
/// `noctivue_rt_static_load(id: I64) -> I64`.
pub const NOCTIVUE_RT_STATIC_LOAD: &str = "noctivue_rt_static_load";
/// `noctivue_rt_static_store(id: I64, value: I64)`.
pub const NOCTIVUE_RT_STATIC_STORE: &str = "noctivue_rt_static_store";
/// `noctivue_rt_list_get(list: I64, index: I64) -> I64` — checked list slot read.
pub const NOCTIVUE_RT_LIST_GET: &str = "noctivue_rt_list_get";
/// `noctivue_rt_string_char_at(str: I64, index: I64) -> I32`.
pub const NOCTIVUE_RT_STRING_CHAR_AT: &str = "noctivue_rt_string_char_at";
/// `noctivue_rt_list_append(list: I64, value: I64) -> I64` — copy-on-append.
pub const NOCTIVUE_RT_LIST_APPEND: &str = "noctivue_rt_list_append";

/// `noctivue_rt_panic(str: I64, exit_code: I32) -> !`.
pub const NOCTIVUE_RT_PANIC: &str = "noctivue_rt_panic";

/// `noctivue_rt_str_from_parts(ptr: I64, len: I64) -> I64` — wrap
/// `.rodata` literal bytes in a fresh header.
pub const NOCTIVUE_RT_STR_FROM_PARTS: &str = "noctivue_rt_str_from_parts";

/// `noctivue_rt_str_from_int(v: I64) -> I64`.
pub const NOCTIVUE_RT_STR_FROM_INT: &str = "noctivue_rt_str_from_int";

/// `noctivue_rt_str_from_float(v: F64) -> I64`.
pub const NOCTIVUE_RT_STR_FROM_FLOAT: &str = "noctivue_rt_str_from_float";

/// `noctivue_rt_str_from_bool(v: I8) -> I64` (`0` = false).
pub const NOCTIVUE_RT_STR_FROM_BOOL: &str = "noctivue_rt_str_from_bool";

/// `noctivue_rt_str_from_char(v: I32) -> I64` — UTF-8 encode a Unicode scalar.
pub const NOCTIVUE_RT_STR_FROM_CHAR: &str = "noctivue_rt_str_from_char";

/// `noctivue_rt_str_concat(a: I64, b: I64) -> I64`.
pub const NOCTIVUE_RT_STR_CONCAT: &str = "noctivue_rt_str_concat";

/// `noctivue_rt_sleep_ms(ms: I64)` — Phase 5/M4: block the calling
/// thread for `ms` milliseconds. Traps loudly on negative input
/// (mirrors the interpreter's `sleep_builtin` panic); the message is
/// owned by the runtime, like the checked-division traps below.
pub const NOCTIVUE_RT_SLEEP_MS: &str = "noctivue_rt_sleep_ms";

/// `noctivue_rt_exit(code: I64) -> !` — flush stdout and terminate.
pub const NOCTIVUE_RT_EXIT: &str = "noctivue_rt_exit";

/// `noctivue_rt_args() -> I64` — packed list of user argument strings.
pub const NOCTIVUE_RT_ARGS: &str = "noctivue_rt_args";

/// `noctivue_rt_fs_exists(path: I64) -> I8` (`0` = false).
pub const NOCTIVUE_RT_FS_EXISTS: &str = "noctivue_rt_fs_exists";
/// `noctivue_rt_fs_read_bytes(path: I64) -> I64` — packed `Result<[Int], String>`.
pub const NOCTIVUE_RT_FS_READ_BYTES: &str = "noctivue_rt_fs_read_bytes";
/// `noctivue_rt_fs_write_bytes(path: I64, bytes: I64) -> I64` — packed `Result<Unit, String>`.
pub const NOCTIVUE_RT_FS_WRITE_BYTES: &str = "noctivue_rt_fs_write_bytes";

/// `noctivue_rt_io_write(str: I64)` — stdout, no newline.
pub const NOCTIVUE_RT_IO_WRITE: &str = "noctivue_rt_io_write";

/// `noctivue_rt_io_writeln(str: I64)` — stdout plus a newline.
pub const NOCTIVUE_RT_IO_WRITELN: &str = "noctivue_rt_io_writeln";

/// `noctivue_rt_env_set(name: I64, value: I64)` — process environment.
pub const NOCTIVUE_RT_ENV_SET: &str = "noctivue_rt_env_set";

/// `noctivue_rt_log_emit(level: I64, message: I64)` — one
/// `[LEVEL] message` line to stderr (level uppercased in the runtime).
pub const NOCTIVUE_RT_LOG_EMIT: &str = "noctivue_rt_log_emit";

/// `noctivue_rt_http_server_register(server: I64, method: I64, path: I64,
/// handler: I64)` — register a route; unknown servers are ignored
/// (mirrors the interpreter, which never fails here).
pub const NOCTIVUE_RT_HTTP_SERVER_REGISTER: &str = "noctivue_rt_http_server_register";

/// `noctivue_rt_http_server_shutdown(server: I64)` — stop the server.
pub const NOCTIVUE_RT_HTTP_SERVER_SHUTDOWN: &str = "noctivue_rt_http_server_shutdown";

/// `noctivue_rt_checked_sdiv(a: I64, b: I64) -> I64` — traps loudly on
/// zero instead of emitting a bare `sdiv` (see `lower.rs`'s Div arm).
pub const NOCTIVUE_RT_CHECKED_SDIV: &str = "noctivue_rt_checked_sdiv";

/// `noctivue_rt_checked_udiv(a: I64, b: I64) -> I64`.
pub const NOCTIVUE_RT_CHECKED_UDIV: &str = "noctivue_rt_checked_udiv";

/// `noctivue_rt_checked_srem(a: I64, b: I64) -> I64`.
pub const NOCTIVUE_RT_CHECKED_SREM: &str = "noctivue_rt_checked_srem";

/// `noctivue_rt_checked_urem(a: I64, b: I64) -> I64`.
pub const NOCTIVUE_RT_CHECKED_UREM: &str = "noctivue_rt_checked_urem";

/// `noctivue_rt_frem(a: F64, b: F64) -> F64` — Cranelift IR has no float
/// remainder instruction, so `%` on floats calls out (never traps,
/// matching the VM).
pub const NOCTIVUE_RT_FREM: &str = "noctivue_rt_frem";

/// Phase 5: net.http FFI stubs.
pub const NOCTIVUE_RT_HTTP_GET: &str = "noctivue_rt_http_get";
pub const NOCTIVUE_RT_HTTP_POST: &str = "noctivue_rt_http_post";
pub const NOCTIVUE_RT_HTTP_SERVER_START: &str = "noctivue_rt_http_server_start";
pub const NOCTIVUE_RT_HTTP_SERVER_SERVE: &str = "noctivue_rt_http_server_serve";

// Dashboard FFI exposure (Phase 3, Step 4).
pub const NOCTIVUE_DASHBOARD_ECHO: &str = "noctivue_dashboard_echo";
pub const NOCTIVUE_DASHBOARD_ARITH: &str = "noctivue_dashboard_arith";

// New: [+Char] and [+String] runtime symbols.
pub const NOCTIVUE_RT_CHAR_GT: &str = "noctivue_rt_char_gt";
pub const NOCTIVUE_RT_CHAR_LE: &str = "noctivue_rt_char_le";
pub const NOCTIVUE_RT_STRING_PUSH: &str = "noctivue_rt_string_push";
pub const NOCTIVUE_RT_STRING_POP: &str = "noctivue_rt_string_pop";
pub const NOCTIVUE_RT_STRING_EQ: &str = "noctivue_rt_string_eq";
pub const NOCTIVUE_RT_CHAR_EQ: &str = "noctivue_rt_char_eq";

use crate::hir::types::Ty;
use cranelift_codegen::ir::types as clif_types;
use cranelift_codegen::ir::Type as ClifType;

/// Tag stored beside each native closure environment slot. Resource tags
/// let the runtime retain captures when the closure is created and release
/// them with the environment.
pub(crate) fn closure_capture_kind(ty: &Ty) -> u64 {
    match ty {
        Ty::Fn(_, _) => 1,
        Ty::Named(name, _) if name == "Weak" => 2,
        Ty::Named(name, _) if name == "Unowned" => 3,
        Ty::Named(name, _) if name == "Arc" => 4,
        _ => 0,
    }
}

/// Single source of truth for every runtime import: `(symbol, params,
/// returns)`. The driver declares exactly this table, in this order, so
/// adding a runtime function is one row here plus one field on each of
/// the driver's `RtIds` / lowerer's `RtRefs` structs — the compiler
/// rejects a mismatch (no silent drift between declaration and use).
///
/// HOSTED LINK RULE (2026-09-17): every row here MUST have a matching
/// `#[no_mangle]` definition in `runtime-native`, whether or not any
/// lowering currently calls it — hosted objects carry all declared
/// imports as undefined symbols and MSVC link fails the whole binary
/// when even one is missing (observed: deleting `string_eq`/`char_eq`
/// broke every native test). The freestanding profile declares none of
/// these imports. Add and remove rows only together with their runtime
/// definitions, never one side alone.
pub const RUNTIME_IMPORTS: &[(&str, &[ClifType], &[ClifType])] = &[
    (NOCTIVUE_RT_PRINT, &[clif_types::I64], &[]),
    (NOCTIVUE_RT_ALLOC, &[clif_types::I64], &[clif_types::I64]),
    (
        NOCTIVUE_RT_ALLOC_BYTES,
        &[clif_types::I64],
        &[clif_types::I64],
    ),
    (
        NOCTIVUE_RT_REALLOC_BYTES,
        &[clif_types::I64, clif_types::I64],
        &[clif_types::I64],
    ),
    (
        NOCTIVUE_RT_CLOSURE_NEW,
        &[clif_types::I64, clif_types::I64, clif_types::I64],
        &[clif_types::I64],
    ),
    (NOCTIVUE_RT_CLOSURE_RELEASE, &[clif_types::I64], &[]),
    (NOCTIVUE_RT_CLOSURE_RETAIN, &[clif_types::I64], &[]),
    (
        NOCTIVUE_RT_CLOSURE_FUNC,
        &[clif_types::I64],
        &[clif_types::I64],
    ),
    (
        NOCTIVUE_RT_CLOSURE_ENV,
        &[clif_types::I64],
        &[clif_types::I64],
    ),
    (NOCTIVUE_RT_FREE_BYTES, &[clif_types::I64], &[]),
    (
        NOCTIVUE_RT_BYTE_BUFFER_OP,
        &[
            clif_types::I64,
            clif_types::I64,
            clif_types::I64,
            clif_types::I64,
        ],
        &[clif_types::I64],
    ),
    (
        NOCTIVUE_RT_ORDERED_MAP_OP,
        &[
            clif_types::I64,
            clif_types::I64,
            clif_types::I64,
            clif_types::I64,
            clif_types::I64,
            clif_types::I64,
            clif_types::I64,
        ],
        &[clif_types::I64],
    ),
    (
        NOCTIVUE_RT_ARC_ALLOC,
        &[clif_types::I64],
        &[clif_types::I64],
    ),
    (NOCTIVUE_RT_ARC_RETAIN, &[clif_types::I64], &[]),
    (NOCTIVUE_RT_ARC_LOAD, &[clif_types::I64], &[clif_types::I64]),
    (NOCTIVUE_RT_ARC_RELEASE, &[clif_types::I64], &[]),
    (
        NOCTIVUE_RT_WEAK_CREATE,
        &[clif_types::I64],
        &[clif_types::I64],
    ),
    (
        NOCTIVUE_RT_WEAK_LOAD,
        &[clif_types::I64],
        &[clif_types::I64],
    ),
    (NOCTIVUE_RT_WEAK_RETAIN, &[clif_types::I64], &[]),
    (NOCTIVUE_RT_WEAK_RELEASE, &[clif_types::I64], &[]),
    (
        NOCTIVUE_RT_UNOWNED_CREATE,
        &[clif_types::I64],
        &[clif_types::I64],
    ),
    (
        NOCTIVUE_RT_UNOWNED_LOAD,
        &[clif_types::I64],
        &[clif_types::I64],
    ),
    (NOCTIVUE_RT_UNOWNED_RETAIN, &[clif_types::I64], &[]),
    (NOCTIVUE_RT_UNOWNED_RELEASE, &[clif_types::I64], &[]),
    (
        NOCTIVUE_RT_STATIC_LOAD,
        &[clif_types::I64],
        &[clif_types::I64],
    ),
    (
        NOCTIVUE_RT_STATIC_STORE,
        &[clif_types::I64, clif_types::I64],
        &[],
    ),
    (NOCTIVUE_RT_PANIC, &[clif_types::I64, clif_types::I32], &[]),
    (
        NOCTIVUE_RT_STR_FROM_PARTS,
        &[clif_types::I64, clif_types::I64],
        &[clif_types::I64],
    ),
    (
        NOCTIVUE_RT_STR_FROM_INT,
        &[clif_types::I64],
        &[clif_types::I64],
    ),
    (
        NOCTIVUE_RT_STR_FROM_FLOAT,
        &[clif_types::F64],
        &[clif_types::I64],
    ),
    (
        NOCTIVUE_RT_STR_FROM_BOOL,
        &[clif_types::I8],
        &[clif_types::I64],
    ),
    (
        NOCTIVUE_RT_STR_FROM_CHAR,
        &[clif_types::I32],
        &[clif_types::I64],
    ),
    (
        NOCTIVUE_RT_STR_CONCAT,
        &[clif_types::I64, clif_types::I64],
        &[clif_types::I64],
    ),
    (
        NOCTIVUE_RT_LIST_GET,
        &[clif_types::I64, clif_types::I64],
        &[clif_types::I64],
    ),
    (
        NOCTIVUE_RT_STRING_CHAR_AT,
        &[clif_types::I64, clif_types::I64],
        &[clif_types::I32],
    ),
    (
        NOCTIVUE_RT_LIST_APPEND,
        &[clif_types::I64, clif_types::I64],
        &[clif_types::I64],
    ),
    (NOCTIVUE_RT_SLEEP_MS, &[clif_types::I64], &[]),
    (NOCTIVUE_RT_EXIT, &[clif_types::I64], &[]),
    (NOCTIVUE_RT_ARGS, &[], &[clif_types::I64]),
    (NOCTIVUE_RT_FS_EXISTS, &[clif_types::I64], &[clif_types::I8]),
    (
        NOCTIVUE_RT_FS_READ_BYTES,
        &[clif_types::I64],
        &[clif_types::I64],
    ),
    (
        NOCTIVUE_RT_FS_WRITE_BYTES,
        &[clif_types::I64, clif_types::I64],
        &[clif_types::I64],
    ),
    (NOCTIVUE_RT_IO_WRITE, &[clif_types::I64], &[]),
    (NOCTIVUE_RT_IO_WRITELN, &[clif_types::I64], &[]),
    (
        NOCTIVUE_RT_ENV_SET,
        &[clif_types::I64, clif_types::I64],
        &[],
    ),
    (
        NOCTIVUE_RT_LOG_EMIT,
        &[clif_types::I64, clif_types::I64],
        &[],
    ),
    (
        NOCTIVUE_RT_HTTP_SERVER_REGISTER,
        &[
            clif_types::I64,
            clif_types::I64,
            clif_types::I64,
            clif_types::I64,
        ],
        &[],
    ),
    (NOCTIVUE_RT_HTTP_SERVER_SHUTDOWN, &[clif_types::I64], &[]),
    (
        NOCTIVUE_RT_CHECKED_SDIV,
        &[clif_types::I64, clif_types::I64],
        &[clif_types::I64],
    ),
    (
        NOCTIVUE_RT_CHECKED_UDIV,
        &[clif_types::I64, clif_types::I64],
        &[clif_types::I64],
    ),
    (
        NOCTIVUE_RT_CHECKED_SREM,
        &[clif_types::I64, clif_types::I64],
        &[clif_types::I64],
    ),
    (
        NOCTIVUE_RT_CHECKED_UREM,
        &[clif_types::I64, clif_types::I64],
        &[clif_types::I64],
    ),
    (
        NOCTIVUE_RT_FREM,
        &[clif_types::F64, clif_types::F64],
        &[clif_types::F64],
    ),
    // Phase 5: net.http FFI stubs (string-header pointers, I64 contract).
    (NOCTIVUE_RT_HTTP_GET, &[clif_types::I64], &[clif_types::I64]),
    (
        NOCTIVUE_RT_HTTP_POST,
        &[clif_types::I64, clif_types::I64],
        &[clif_types::I64],
    ),
    (
        NOCTIVUE_RT_HTTP_SERVER_START,
        &[clif_types::I64],
        &[clif_types::I64],
    ),
    (NOCTIVUE_RT_HTTP_SERVER_SERVE, &[clif_types::I64], &[]),
    // Phase 3, Step 4: dashboard FFI exposure.
    (
        NOCTIVUE_DASHBOARD_ECHO,
        &[clif_types::I64],
        &[clif_types::I64],
    ),
    (
        NOCTIVUE_DASHBOARD_ARITH,
        &[clif_types::I64, clif_types::I64],
        &[clif_types::I64],
    ),
    // Phase 3, Step 4: string/char comparison FFI.
    (
        NOCTIVUE_RT_STRING_EQ,
        &[clif_types::I64, clif_types::I64],
        &[clif_types::I64],
    ),
    (
        NOCTIVUE_RT_CHAR_EQ,
        &[clif_types::I64, clif_types::I64],
        &[clif_types::I64],
    ),
    // New: [+Char] twins.
    (
        NOCTIVUE_RT_CHAR_GT,
        &[clif_types::I64, clif_types::I64],
        &[clif_types::I8],
    ),
    (
        NOCTIVUE_RT_CHAR_LE,
        &[clif_types::I64, clif_types::I64],
        &[clif_types::I8],
    ),
    // New: [+String] twins.
    (
        NOCTIVUE_RT_STRING_PUSH,
        &[clif_types::I64, clif_types::I64],
        &[clif_types::I64],
    ),
    (
        NOCTIVUE_RT_STRING_POP,
        &[clif_types::I64],
        &[clif_types::I64],
    ),
];

/// Runtime imports implemented by the experimental Noctivue-native runtime
/// and its Windows glue. The remaining hosted ABI rows are intentionally
/// unavailable in this profile until their Noctivue implementations land.
pub const NOCTIVUE_RUNTIME_IMPORTS: &[&str] = &[
    NOCTIVUE_DASHBOARD_ARITH,
    NOCTIVUE_DASHBOARD_ECHO,
    NOCTIVUE_RT_ALLOC,
    NOCTIVUE_RT_ALLOC_BYTES,
    NOCTIVUE_RT_REALLOC_BYTES,
    NOCTIVUE_RT_FREE_BYTES,
    NOCTIVUE_RT_ARC_ALLOC,
    NOCTIVUE_RT_ARC_LOAD,
    NOCTIVUE_RT_ARC_RELEASE,
    NOCTIVUE_RT_ARC_RETAIN,
    NOCTIVUE_RT_ORDERED_MAP_OP,
    NOCTIVUE_RT_CLOSURE_NEW,
    NOCTIVUE_RT_CLOSURE_RETAIN,
    NOCTIVUE_RT_CLOSURE_FUNC,
    NOCTIVUE_RT_CLOSURE_ENV,
    NOCTIVUE_RT_CLOSURE_RELEASE,
    NOCTIVUE_RT_UNOWNED_CREATE,
    NOCTIVUE_RT_UNOWNED_LOAD,
    NOCTIVUE_RT_UNOWNED_RELEASE,
    NOCTIVUE_RT_UNOWNED_RETAIN,
    NOCTIVUE_RT_WEAK_CREATE,
    NOCTIVUE_RT_WEAK_LOAD,
    NOCTIVUE_RT_WEAK_RELEASE,
    NOCTIVUE_RT_WEAK_RETAIN,
    NOCTIVUE_RT_BYTE_BUFFER_OP,
    NOCTIVUE_RT_CHAR_EQ,
    NOCTIVUE_RT_CHAR_GT,
    NOCTIVUE_RT_CHAR_LE,
    NOCTIVUE_RT_CHECKED_SDIV,
    NOCTIVUE_RT_CHECKED_SREM,
    NOCTIVUE_RT_CHECKED_UDIV,
    NOCTIVUE_RT_CHECKED_UREM,
    NOCTIVUE_RT_ENV_SET,
    NOCTIVUE_RT_EXIT,
    NOCTIVUE_RT_FREM,
    NOCTIVUE_RT_FS_EXISTS,
    NOCTIVUE_RT_HTTP_GET,
    NOCTIVUE_RT_HTTP_POST,
    NOCTIVUE_RT_HTTP_SERVER_REGISTER,
    NOCTIVUE_RT_HTTP_SERVER_SERVE,
    NOCTIVUE_RT_HTTP_SERVER_SHUTDOWN,
    NOCTIVUE_RT_HTTP_SERVER_START,
    NOCTIVUE_RT_IO_WRITE,
    NOCTIVUE_RT_IO_WRITELN,
    NOCTIVUE_RT_LIST_APPEND,
    NOCTIVUE_RT_LIST_GET,
    NOCTIVUE_RT_LOG_EMIT,
    NOCTIVUE_RT_PANIC,
    NOCTIVUE_RT_PRINT,
    NOCTIVUE_RT_SLEEP_MS,
    NOCTIVUE_RT_STATIC_LOAD,
    NOCTIVUE_RT_STATIC_STORE,
    NOCTIVUE_RT_STR_CONCAT,
    NOCTIVUE_RT_STR_FROM_BOOL,
    NOCTIVUE_RT_STR_FROM_CHAR,
    NOCTIVUE_RT_STR_FROM_FLOAT,
    NOCTIVUE_RT_STR_FROM_INT,
    NOCTIVUE_RT_STR_FROM_PARTS,
    NOCTIVUE_RT_STRING_CHAR_AT,
    NOCTIVUE_RT_STRING_EQ,
    NOCTIVUE_RT_STRING_POP,
    NOCTIVUE_RT_STRING_PUSH,
];
