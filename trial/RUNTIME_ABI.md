# Native runtime ABI v1

This document describes the hosted Cranelift runtime imports declared by
`compiler/src/backends/cranelift/abi.rs::RUNTIME_IMPORTS` and implemented by
`runtime-native`. It is an implementation contract, not yet a stability
guarantee. The Rust runtime is the reference implementation.

The signature column uses Cranelift value types, not Rust source types.
`I64` values used for strings and lists are opaque pointers in the hosted
64-bit ABI; scalar `I64` values are signed or unsigned as stated in the
description. `I8` booleans use zero for false and nonzero for true. Functions
returning `()` have no result. Trapping helpers terminate the process with the
runtime trap exit code.

Lists use a packed `[length, elements...]` record of 64-bit slots. `Option`
and `Result` values use `[tag, payload]` records; for `Result`, tag zero is
`Ok` and tag one is `Err`. Aggregate values cross function and runtime
boundaries as pointers to these records.

## Imported symbols

| Symbol | Cranelift signature | Contract |
| --- | --- | --- |
| `noctivue_rt_print` | `(i64) -> ()` | Write a string to stdout without a newline. |
| `noctivue_rt_alloc` | `(i64) -> i64` | Return zeroed, 8-byte-aligned aggregate storage, released by runtime shutdown. |
| `noctivue_rt_alloc_bytes` | `(i64) -> i64` | Return zeroed, individually freeable byte storage aligned to 8 bytes. |
| `noctivue_rt_realloc_bytes` | `(i64, i64) -> i64` | Resize byte storage created by `noctivue_rt_alloc_bytes`, preserving its prefix. |
| `noctivue_rt_free_bytes` | `(i64) -> ()` | Release byte storage created by `noctivue_rt_alloc_bytes`; null is a no-op. |
| `noctivue_rt_closure_new` | `(i64, i64, i64) -> i64` | Create an owned closure handle for a function pointer and capture environment. |
| `noctivue_rt_closure_retain` | `(i64) -> ()` | Retain a live closure handle. |
| `noctivue_rt_closure_release` | `(i64) -> ()` | Release one closure owner; final release drops captures and frees the environment and handle. |
| `noctivue_rt_closure_func` | `(i64) -> i64` | Read a live closure's function pointer. |
| `noctivue_rt_closure_env` | `(i64) -> i64` | Read a live closure's environment pointer. |
| `noctivue_rt_byte_buffer_op` | `(i64, i64, i64, i64) -> i64` | Dispatch checked ByteBuffer operations; opcode and argument layout are defined below. |
| `noctivue_rt_arc_alloc` | `(i64) -> i64` | Allocate an ARC header holding one machine-word payload with a strong count of one. |
| `noctivue_rt_arc_retain` | `(i64) -> ()` | Add one strong reference to a live ARC handle; invalid handles terminate the process. |
| `noctivue_rt_arc_load` | `(i64) -> i64` | Read the machine-word payload of a live ARC handle. |
| `noctivue_rt_arc_release` | `(i64) -> ()` | Release one strong reference and free the header after its final owner; invalid handles terminate the process. |
| `noctivue_rt_static_load` | `(i64) -> i64` | Read a mutable-global word by ID; reading before initialization terminates the process. |
| `noctivue_rt_static_store` | `(i64, i64) -> ()` | Initialize or replace a mutable-global word by ID. |
| `noctivue_rt_panic` | `(i64, i32) -> ()` | Print the message and terminate with the supplied exit code. |
| `noctivue_rt_str_from_parts` | `(i64, i64) -> i64` | Copy UTF-8 bytes into a fresh Noctivue string header. |
| `noctivue_rt_str_from_int` | `(i64) -> i64` | Format a signed integer as decimal text. |
| `noctivue_rt_str_from_float` | `(f64) -> i64` | Format a floating-point value as text. |
| `noctivue_rt_str_from_bool` | `(i8) -> i64` | Format zero as `false`, nonzero as `true`. |
| `noctivue_rt_str_from_char` | `(i32) -> i64` | UTF-8 encode a Unicode scalar; invalid scalars trap. |
| `noctivue_rt_str_concat` | `(i64, i64) -> i64` | Concatenate two UTF-8 strings into a fresh string. |
| `noctivue_rt_list_get` | `(i64, i64) -> i64` | Bounds-check and read one packed list slot; invalid indices trap. |
| `noctivue_rt_string_char_at` | `(i64, i64) -> i32` | Read a Unicode scalar by character index; invalid indices trap. |
| `noctivue_rt_list_append` | `(i64, i64) -> i64` | Copy a packed list and append one slot; storage is released by runtime shutdown. |
| `noctivue_rt_sleep_ms` | `(i64) -> ()` | Sleep for a non-negative number of milliseconds; negative input traps. |
| `noctivue_rt_exit` | `(i64) -> ()` | Flush stdout and exit with a source-requested code in `0..=255`. |
| `noctivue_rt_args` | `() -> i64` | Return the process arguments as a packed list of string pointers. |
| `noctivue_rt_fs_exists` | `(i64) -> i8` | Test whether a filesystem path exists. |
| `noctivue_rt_fs_read_bytes` | `(i64) -> i64` | Return `Result<List<Int>, String>` using the packed aggregate layouts above. |
| `noctivue_rt_fs_write_bytes` | `(i64, i64) -> i64` | Write a packed `List<Int>` and return `Result<Unit, String>`; reject values outside `0..=255` before opening the file. |
| `noctivue_rt_io_write` | `(i64) -> ()` | Write a string to stdout without a newline. |
| `noctivue_rt_io_writeln` | `(i64) -> ()` | Write a string to stdout followed by a newline. |
| `noctivue_rt_env_set` | `(i64, i64) -> ()` | Set a process environment variable from two strings. |
| `noctivue_rt_log_emit` | `(i64, i64) -> ()` | Emit a level and message to stderr. |
| `noctivue_rt_http_server_register` | `(i64, i64, i64, i64) -> ()` | Register a route on a runtime server handle. |
| `noctivue_rt_http_server_shutdown` | `(i64) -> ()` | Stop a runtime server handle. |
| `noctivue_rt_checked_sdiv` | `(i64, i64) -> i64` | Checked signed division; invalid division traps. |
| `noctivue_rt_checked_udiv` | `(i64, i64) -> i64` | Checked unsigned division; invalid division traps. |
| `noctivue_rt_checked_srem` | `(i64, i64) -> i64` | Checked signed remainder; invalid division traps. |
| `noctivue_rt_checked_urem` | `(i64, i64) -> i64` | Checked unsigned remainder; invalid division traps. |
| `noctivue_rt_frem` | `(f64, f64) -> f64` | Floating-point remainder. |
| `noctivue_rt_http_get` | `(i64) -> i64` | Current HTTP GET stub; returns its placeholder result. |
| `noctivue_rt_http_post` | `(i64, i64) -> i64` | Current HTTP POST stub; returns its placeholder result. |
| `noctivue_rt_http_server_start` | `(i64) -> i64` | Current HTTP server-start stub; returns its placeholder handle. |
| `noctivue_rt_http_server_serve` | `(i64) -> ()` | Current HTTP serve stub. |
| `noctivue_dashboard_echo` | `(i64) -> i64` | Dashboard FFI echo helper. |
| `noctivue_dashboard_arith` | `(i64, i64) -> i64` | Dashboard FFI arithmetic helper. |
| `noctivue_rt_string_eq` | `(i64, i64) -> i64` | Compare string contents; returns zero or nonzero. |
| `noctivue_rt_char_eq` | `(i64, i64) -> i64` | Compare character values; returns zero or nonzero. |
| `noctivue_rt_char_gt` | `(i64, i64) -> i8` | Compare character values using greater-than. |
| `noctivue_rt_char_le` | `(i64, i64) -> i8` | Compare character values using less-than-or-equal. |
| `noctivue_rt_string_push` | `(i64, i64) -> i64` | Return a fresh string with one character appended. |
| `noctivue_rt_string_pop` | `(i64) -> i64` | Return a fresh string with its final character removed. |

## Memory layouts and ownership

- **String handle:** a pointer to a header containing `(data: *const u8,
  len: usize)`, in that order. On a 64-bit target, the header is 16 bytes;
  its byte buffer is UTF-8 and is not NUL-terminated. An empty string may
  have a null data pointer and zero length. Strings made by the native
  runtime are currently retained for process lifetime; there is no string
  release function in this ABI.
- **List handle:** a pointer to signed 64-bit slots laid out as
  `[length, element_0, element_1, ...]`. Each element occupies one 64-bit
  slot. `list_get` and `list_append` expect a valid list header; append
  returns a new allocation and leaves the original unchanged. List
  allocations are currently retained for process lifetime.
- **Aggregate allocation:** `noctivue_rt_alloc` returns zeroed storage
  aligned to 8 bytes, reserving at least 8 bytes even for a zero-sized
  request. Struct field offsets and total sizes are selected by the
  compiler target layout; this helper does not encode a struct schema.
- **Raw byte allocation:** `noctivue_rt_alloc_bytes` returns zeroed,
  8-byte-aligned storage and reserves at least 8 bytes for zero-sized
  requests. Reallocation preserves the prefix and keeps the original
  allocation valid if allocation fails. Reallocation/free of unowned
  pointers terminates the process; freeing null is a no-op.
- **ByteBuffer:** `noctivue_rt_byte_buffer_op(op, handle, index, value)`
  uses opcodes 0–7 for create, length, capacity, append, indexed read,
  indexed patch, immutable list snapshot, and release. It returns an
  opaque handle, scalar value, or list pointer according to the opcode.
  Growth is amortized through the native vector allocator; reads and
  patches are bounds checked, bytes must be in 0–255, and use after
  release terminates the process.
- **ARC handle:** a pointer to a header containing `(strong: AtomicUsize,
  value: u64)`. Allocation starts with one strong reference; retain and
  release update the count, and the final release frees the header. The
  payload is one machine word and follows native NIR's boxed-value ABI.
- **Mutable globals:** stored in a process-wide map from compiler-assigned
  `i64` IDs to machine-word values. Stores initialize or replace entries;
  loads of uninitialized IDs terminate the process.
- **C strings:** explicit C interop uses the separate
  `noctivue_rt_string_to_cstr` / `noctivue_rt_cstr_free` helpers. The
  allocated buffer is NUL-terminated and must be released with its matching
  free function. These helpers are not Cranelift language-runtime imports.

## GUI scroll API

The optional GUI scroll state API is exported by `runtime-native` and is
declared by `stdlib/gui/scroll.nv`. Extents and offsets are `f64`; deltas and
velocities use the same units per second. Scroll view IDs are positive
`i32` values, with zero reserved for "no parent". Mutating functions return
zero on success and `-1` for invalid input, unknown IDs, or a poisoned state
lock. Offset and velocity queries return NaN for an unknown ID or lock error.

| Symbol | C signature | Contract |
| --- | --- | --- |
| `noctivue_gui_scroll_create` | `(i32, f64, f64) -> i32` | Create a view with an optional existing parent, content extent, and viewport extent. |
| `noctivue_gui_scroll_destroy` | `(i32) -> i32` | Destroy a view; direct children become root views. |
| `noctivue_gui_scroll_set_metrics` | `(i32, f64, f64) -> i32` | Update extents and clamp the current offset to the new range. |
| `noctivue_gui_scroll_by` | `(i32, f64, f64) -> i32` | Apply an input delta, estimate velocity, and pass unconsumed movement up the parent chain. Root views absorb residual movement as bounded overscroll. |
| `noctivue_gui_scroll_tick` | `(i32, f64) -> i32` | Advance momentum/friction or overscroll spring physics by a frame interval. |
| `noctivue_gui_scroll_offset` | `(i32) -> f64` | Read the current sub-pixel offset, including overscroll. |
| `noctivue_gui_scroll_velocity` | `(i32) -> f64` | Read the current estimated or inertial velocity. |

## GUI animation API

The frame-driven animation scheduler is exported by `runtime-native` and
wrapped by `stdlib/gui/motion.nv`. Easing values are `0` linear, `1` ease-in,
`2` ease-out, and `3` ease-in-out. Create returns a positive `i32` handle or
`-1` for invalid parameters or a poisoned state lock. Tick intervals are
positive seconds; intervals above 100 ms are capped. Query functions return
NaN for an unknown handle, and completion/validity queries use `-1` for an
unknown handle or lock error. Reduced-motion animations finish at their
target immediately.

| Symbol | C signature | Contract |
| --- | --- | --- |
| `noctivue_gui_animation_create` | `(f64, f64, i64, i32, i32) -> i32` | Create an animation from/to values, duration in milliseconds, easing code, and reduced-motion flag. |
| `noctivue_gui_animation_tick_all` | `(f64) -> i32` | Advance all active animations by a frame interval. |
| `noctivue_gui_animation_value` | `(i32) -> f64` | Read the interpolated property value. |
| `noctivue_gui_animation_is_complete` | `(i32) -> i32` | Read completion state (`0` false, `1` true). |
| `noctivue_gui_animation_is_valid` | `(i32) -> i32` | Return whether a handle is active. |
| `noctivue_gui_animation_destroy` | `(i32) -> i32` | Release an animation handle. |

## Drift control

`RUNTIME_IMPORTS` is the compiler's signature source of truth. A compiler
unit test checks that each imported name is both documented here with its
declared signature and exported from `runtime-native` with `#[no_mangle]`.
When adding or changing an import, update its runtime definition and this
table together.
