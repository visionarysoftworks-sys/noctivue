//! Native-mode runtime, Phase 3 Step 1 minimal surface.
//!
//! Every function here is `extern "C"` and `#[no_mangle]`: these are the
//! only symbols Cranelift-compiled Noctivue code is allowed to call into
//! directly (see `compiler/src/backends/cranelift/abi.rs`). Anything not
//! listed here does not exist yet — Step 4 (FFI.md) grows this file, it
//! does not replace it.
//!
//! ## String model
//!
//! A Noctivue `String` crosses this boundary, and lives in compiled code,
//! as a single pointer to a heap header:
//!
//! ```text
//! struct NvStr { data: *const u8, len: usize }   // 16 bytes
//! ```
//!
//! Single-pointer (not `(ptr, len)` pairs) is deliberate: NIR values map
//! 1:1 onto Cranelift values, so a two-word string representation would
//! need multi-value plumbing through every Phi, merge, call, and return
//! in both the Cranelift backend and any future backend. One pointer
//! keeps all of that untouched. This matches FFI.md §7's statement that
//! Noctivue `String` is UTF-8 and "not necessarily null-terminated" — a
//! real C-string boundary (for `strlen` et al.) is Step 4's concern and
//! goes through explicit conversion functions, not through these helpers.
//!
//! Native allocations are tracked by a process arena and released at
//! shutdown. Individual values remain immutable handles until then.

use std::alloc::{alloc, alloc_zeroed, dealloc, realloc, Layout};
use std::collections::{HashMap, HashSet};
use std::io::Write;
use std::slice;
use std::str;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Mutex, OnceLock};

pub mod foreign_runtime;
pub mod gui_a11y;
pub mod gui_accessibility;
pub mod gui_animation;
pub mod gui_gesture;
#[cfg(any(target_os = "android", target_os = "linux", target_os = "macos"))]
pub mod gui_native;
pub mod gui_render_offset;
pub mod gui_scroll;
#[cfg(feature = "skia")]
pub mod gui_skia;
pub mod gui_text;
pub mod gui_web;
pub mod gui_window_registry;
#[cfg(windows)]
pub mod gui_windows;
pub mod scroll_tune;
#[cfg(feature = "skia")]
pub mod skia_backend;
#[cfg(feature = "skia-gl")]
pub mod skia_gl;
pub mod ui_engine;
#[cfg(all(test, target_os = "linux", feature = "gtk4-spike"))]
mod ui_engine_gtk4_composition_spike;
#[cfg(all(test, windows, feature = "skia-gl"))]
mod ui_engine_win32_composition_spike;
#[cfg(feature = "wasm")]
pub mod wasm;

/// Layout of the 16-byte string header: `(data: *const u8, len: usize)`.
fn header_layout() -> Layout {
    Layout::from_size_align(16, 8).expect("NvStr header layout")
}

#[repr(C)]
struct NvArcHeader {
    strong: AtomicUsize,
    value: u64,
}

#[derive(Default)]
struct AllocationArena {
    allocations: Vec<(usize, Layout, bool)>,
}

impl AllocationArena {
    fn allocate(&mut self, layout: Layout, zeroed: bool) -> *mut u8 {
        self.allocate_with_kind(layout, zeroed, false)
    }

    fn allocate_freeable(&mut self, layout: Layout, zeroed: bool) -> *mut u8 {
        self.allocate_with_kind(layout, zeroed, true)
    }

    fn allocate_with_kind(&mut self, layout: Layout, zeroed: bool, freeable: bool) -> *mut u8 {
        let pointer = unsafe {
            if zeroed {
                alloc_zeroed(layout)
            } else {
                alloc(layout)
            }
        };
        if !pointer.is_null() {
            self.allocations.push((pointer as usize, layout, freeable));
        }
        pointer
    }

    fn release_all(&mut self) -> usize {
        let allocations = std::mem::take(&mut self.allocations);
        let count = allocations.len();
        for (pointer, layout, _) in allocations {
            unsafe { dealloc(pointer as *mut u8, layout) };
        }
        count
    }

    fn release_freeable(&mut self, pointer: *mut u8) -> bool {
        let Some(index) = self
            .allocations
            .iter()
            .position(|(address, _, freeable)| *address == pointer as usize && *freeable)
        else {
            return false;
        };
        let (address, layout, _) = self.allocations.swap_remove(index);
        unsafe { dealloc(address as *mut u8, layout) };
        true
    }

    fn reallocate_freeable(&mut self, pointer: *mut u8, layout: Layout) -> Option<*mut u8> {
        let index = self
            .allocations
            .iter()
            .position(|(address, _, freeable)| *address == pointer as usize && *freeable)?;
        let (address, old_layout, _) = self.allocations[index];
        let resized = unsafe { realloc(address as *mut u8, old_layout, layout.size()) };
        if !resized.is_null() {
            self.allocations[index] = (resized as usize, layout, true);
        }
        Some(resized)
    }

    fn allocation_size(&self, pointer: *const u8) -> Option<usize> {
        self.allocations.iter().find_map(|(address, layout, _)| {
            (*address == pointer as usize).then_some(layout.size())
        })
    }
}

#[cfg(test)]
static ARC_OBJECTS: AtomicUsize = AtomicUsize::new(0);

static ARC_HANDLES: OnceLock<Mutex<HashSet<usize>>> = OnceLock::new();
static STATIC_VALUES: OnceLock<Mutex<HashMap<u64, u64>>> = OnceLock::new();
static RUNTIME_ARENA: OnceLock<Mutex<AllocationArena>> = OnceLock::new();
static BYTE_BUFFERS: OnceLock<Mutex<ByteBufferRegistry>> = OnceLock::new();

#[derive(Default)]
struct ByteBufferRegistry {
    next: u64,
    buffers: HashMap<u64, Vec<u8>>,
}

fn runtime_arena() -> &'static Mutex<AllocationArena> {
    RUNTIME_ARENA.get_or_init(|| Mutex::new(AllocationArena::default()))
}

fn allocate_tracked(layout: Layout, zeroed: bool) -> *mut u8 {
    runtime_arena()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .allocate(layout, zeroed)
}

fn allocate_user_bytes(layout: Layout) -> *mut u8 {
    runtime_arena()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .allocate_freeable(layout, true)
}

fn tracked_allocation_size(pointer: *const u8) -> Option<usize> {
    runtime_arena()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .allocation_size(pointer)
}

/// Release all process-lifetime allocations and remaining managed ARC
/// objects. Safe to call more than once.
pub extern "C" fn noctivue_rt_shutdown() {
    byte_buffer_registry()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .buffers
        .clear();
    *static_values()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner) = HashMap::new();
    let handles = {
        let mut handles = arc_handles()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        std::mem::take(&mut *handles)
    };
    for handle in &handles {
        unsafe { drop(Box::from_raw(*handle as *mut NvArcHeader)) };
    }
    #[cfg(test)]
    ARC_OBJECTS.fetch_sub(handles.len(), Ordering::Relaxed);
    runtime_arena()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .release_all();
}

fn runtime_exit(code: i32) -> ! {
    noctivue_rt_shutdown();
    std::process::exit(code)
}

fn static_values() -> &'static Mutex<HashMap<u64, u64>> {
    STATIC_VALUES.get_or_init(|| Mutex::new(HashMap::new()))
}

#[no_mangle]
pub extern "C" fn noctivue_rt_static_load(id: u64) -> u64 {
    let values = static_values()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    match values.get(&id) {
        Some(value) => *value,
        None => {
            drop(values);
            eprintln!("noctivue: static storage read before initialization");
            runtime_exit(1);
        }
    }
}

#[no_mangle]
pub extern "C" fn noctivue_rt_static_store(id: u64, value: u64) {
    static_values()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .insert(id, value);
}

fn arc_handles() -> &'static Mutex<HashSet<usize>> {
    ARC_HANDLES.get_or_init(|| Mutex::new(HashSet::new()))
}

/// Allocate an ARC object containing one machine-word payload. The payload
/// representation matches native NIR's boxed-value ABI.
#[no_mangle]
pub extern "C" fn noctivue_rt_arc_alloc(value: u64) -> u64 {
    let handle = Box::into_raw(Box::new(NvArcHeader {
        strong: AtomicUsize::new(1),
        value,
    }));
    arc_handles()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .insert(handle as usize);
    #[cfg(test)]
    ARC_OBJECTS.fetch_add(1, Ordering::Relaxed);
    handle as usize as u64
}

/// Add a strong reference to an ARC object returned by
/// `noctivue_rt_arc_alloc`.
///
/// # Safety
/// `handle` must be a live ARC handle and the caller must own a strong ref.
#[no_mangle]
pub unsafe extern "C" fn noctivue_rt_arc_retain(handle: u64) {
    let header = handle as usize as *mut NvArcHeader;
    let handles = arc_handles()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if header.is_null() || !handles.contains(&(header as usize)) {
        drop(handles);
        eprintln!("noctivue: invalid ARC retain");
        runtime_exit(1);
    }
    if (*header)
        .strong
        .fetch_update(Ordering::Relaxed, Ordering::Relaxed, |count| {
            count.checked_add(1).filter(|_| count != 0)
        })
        .is_err()
    {
        drop(handles);
        eprintln!("noctivue: invalid ARC retain");
        runtime_exit(1);
    }
}

/// Read the machine-word payload of a live ARC object.
///
/// # Safety
/// `handle` must be a live ARC handle and the caller must own a strong ref.
#[no_mangle]
pub unsafe extern "C" fn noctivue_rt_arc_load(handle: u64) -> u64 {
    let header = handle as usize as *mut NvArcHeader;
    let handles = arc_handles()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if header.is_null() || !handles.contains(&(header as usize)) {
        drop(handles);
        eprintln!("noctivue: invalid ARC load");
        runtime_exit(1);
    }
    (*header).value
}

/// Release a strong reference, freeing the object after its final owner.
///
/// # Safety
/// `handle` must be a live ARC handle and the caller must own one strong ref.
#[no_mangle]
pub unsafe extern "C" fn noctivue_rt_arc_release(handle: u64) {
    let header = handle as usize as *mut NvArcHeader;
    let mut handles = arc_handles()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if header.is_null() || !handles.contains(&(header as usize)) {
        drop(handles);
        eprintln!("noctivue: invalid ARC release");
        runtime_exit(1);
    }
    let previous = (*header)
        .strong
        .fetch_update(Ordering::Release, Ordering::Relaxed, |count| {
            count.checked_sub(1)
        });
    let Ok(previous) = previous else {
        drop(handles);
        eprintln!("noctivue: ARC reference count underflow");
        runtime_exit(1);
    };
    if previous == 1 {
        handles.remove(&(header as usize));
        std::sync::atomic::fence(Ordering::Acquire);
        drop(Box::from_raw(header));
        #[cfg(test)]
        ARC_OBJECTS.fetch_sub(1, Ordering::Relaxed);
    }
}

/// Allocate a header pointing at `bytes` (which are copied into a fresh
/// heap buffer owned by the header). Returns the header pointer.
unsafe fn alloc_str(bytes: &[u8]) -> *mut u8 {
    let header = allocate_tracked(header_layout(), false) as *mut (*const u8, usize);
    if header.is_null() {
        eprintln!("noctivue: runtime error: string allocation failed");
        runtime_exit(NOCTIVUE_TRAP_EXIT_CODE);
    }
    let buf = if bytes.is_empty() {
        std::ptr::null()
    } else {
        let Ok(layout) = Layout::from_size_align(bytes.len(), 1) else {
            eprintln!("noctivue: runtime error: string allocation size overflow");
            runtime_exit(NOCTIVUE_TRAP_EXIT_CODE);
        };
        let dst = allocate_tracked(layout, false);
        if dst.is_null() {
            eprintln!("noctivue: runtime error: string allocation failed");
            runtime_exit(NOCTIVUE_TRAP_EXIT_CODE);
        }
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), dst, bytes.len());
        dst as *const u8
    };
    (*header).0 = buf;
    (*header).1 = bytes.len();
    header as *mut u8
}

pub fn make_noct_string(value: &str) -> *mut u8 {
    unsafe { alloc_str(value.as_bytes()) }
}

/// Read a Noctivue string at a foreign-runtime boundary, rejecting invalid
/// pointers, oversized values, and invalid UTF-8 instead of substituting text.
///
/// # Safety
/// `header` must point to a readable Noctivue string header.
pub unsafe fn read_noct_string(header: *const u8) -> Result<String, String> {
    if header.is_null() {
        return Err("foreign-runtime string argument has a null header".to_string());
    }
    let data = *(header as *const *const u8);
    let len = *(header as *const usize).add(1);
    if len > 1024 * 1024 {
        return Err("foreign-runtime string argument exceeds 1 MiB".to_string());
    }
    if len == 0 {
        return Ok(String::new());
    }
    if data.is_null() {
        return Err("foreign-runtime string argument has a null data pointer".to_string());
    }
    str::from_utf8(slice::from_raw_parts(data, len))
        .map(str::to_owned)
        .map_err(|error| format!("foreign-runtime string argument is not UTF-8: {error}"))
}

/// Read `(data, len)` back out of a header pointer. Null header yields
/// empty; malformed UTF-8 yields a placeholder (a bad header means a
/// compiler bug upstream, not a user error — defensive fallback only).
unsafe fn read_str(header: *const u8) -> &'static str {
    if header.is_null() {
        return "";
    }
    let data = *(header as *const *const u8);
    let len = *(header as *const usize).add(1);
    if data.is_null() || len == 0 {
        return "";
    }
    let bytes = slice::from_raw_parts(data, len);
    str::from_utf8(bytes).unwrap_or("<invalid utf8>")
}

/// `noctivue_rt_print(str)` — write a string to stdout, no trailing
/// newline (matches the VM's `print!("{}", v)`; `println` is a separate,
/// not-yet-lowered builtin per NIR.md §6).
///
/// # Safety
/// `str` must be a header pointer produced by this module's constructors.
#[no_mangle]
pub unsafe extern "C" fn noctivue_rt_print(str_header: *const u8) {
    let s = read_str(str_header);
    let stdout = std::io::stdout();
    let mut lock = stdout.lock();
    let _ = lock.write_all(s.as_bytes());
    let _ = lock.flush();
}

/// `noctivue_rt_str_from_parts(ptr, len)` — wrap a UTF-8 byte range
/// (typically `.rodata` string-literal bytes emitted by codegen) in a
/// fresh header. Used for every string literal.
#[no_mangle]
pub unsafe extern "C" fn noctivue_rt_str_from_parts(ptr: *const u8, len: usize) -> *mut u8 {
    if ptr.is_null() || len == 0 {
        return alloc_str(b"");
    }
    alloc_str(slice::from_raw_parts(ptr, len))
}

/// `noctivue_rt_string_to_cstr(header)` — copy a Noctivue string into a
/// newly allocated, NUL-terminated buffer for explicit C-ABI handoff.
///
/// # Safety
/// `header` must be a string header produced by this runtime.
#[no_mangle]
pub unsafe extern "C" fn noctivue_rt_string_to_cstr(header: *const u8) -> *mut u8 {
    if header.is_null() {
        return std::ptr::null_mut();
    }
    let data = *(header as *const *const u8);
    let len = *(header as *const usize).add(1);
    if data.is_null() && len != 0 {
        return std::ptr::null_mut();
    }
    let prefix = std::mem::size_of::<usize>();
    let Some(buffer_len) = len.checked_add(1) else {
        return std::ptr::null_mut();
    };
    let Some(allocation_len) = prefix.checked_add(buffer_len) else {
        return std::ptr::null_mut();
    };
    let Ok(layout) = Layout::from_size_align(allocation_len, 1) else {
        return std::ptr::null_mut();
    };
    let allocation = allocate_tracked(layout, false);
    if allocation.is_null() {
        return allocation;
    }
    let cstr = allocation.add(prefix);
    std::ptr::write_unaligned(allocation as *mut usize, len);
    if len != 0 {
        std::ptr::copy_nonoverlapping(data, cstr, len);
    }
    *cstr.add(len) = 0;
    cstr
}

/// Free a buffer returned by `noctivue_rt_string_to_cstr`.
///
/// # Safety
/// `cstr` must be null or a buffer returned by `noctivue_rt_string_to_cstr`.
#[no_mangle]
pub unsafe extern "C" fn noctivue_rt_cstr_free(cstr: *mut u8) {
    if cstr.is_null() {
        return;
    }
    let prefix = std::mem::size_of::<usize>();
    let allocation = cstr.sub(prefix);
    let len = std::ptr::read_unaligned(allocation as *const usize);
    let allocation_len = prefix + len + 1;
    if let Ok(layout) = Layout::from_size_align(allocation_len, 1) {
        std::alloc::dealloc(allocation, layout);
    }
}

/// `noctivue_rt_str_from_int(v)` — decimal rendering, matching Rust's
/// `{}` (and therefore the VM's `to_string`) for integers.
#[no_mangle]
pub extern "C" fn noctivue_rt_str_from_int(v: i64) -> *mut u8 {
    unsafe { alloc_str(v.to_string().as_bytes()) }
}

/// `noctivue_rt_str_from_float(v)` — decimal rendering via `{}`.
#[no_mangle]
pub extern "C" fn noctivue_rt_str_from_float(v: f64) -> *mut u8 {
    unsafe { alloc_str(v.to_string().as_bytes()) }
}

/// `noctivue_rt_str_from_bool(v)` — `v != 0` renders `"true"`, else `"false"`.
#[no_mangle]
pub extern "C" fn noctivue_rt_str_from_bool(v: u8) -> *mut u8 {
    unsafe { alloc_str(if v != 0 { b"true" } else { b"false" }) }
}

/// `noctivue_rt_str_from_char(v)` — UTF-8 encode a Unicode scalar value.
#[no_mangle]
pub extern "C" fn noctivue_rt_str_from_char(v: u32) -> *mut u8 {
    let Some(character) = char::from_u32(v) else {
        unsafe {
            let message = alloc_str(b"invalid Unicode scalar passed as Char");
            noctivue_rt_panic(message, NOCTIVUE_TRAP_EXIT_CODE);
        }
    };
    unsafe { alloc_str(character.to_string().as_bytes()) }
}

/// `noctivue_rt_str_from_str(s)` — identity: return the header pointer
/// unchanged. Declared in `abi::RUNTIME_IMPORTS` for API symmetry and
/// therefore emitted as an import in every native object, so the
/// definition must exist even though no lowering calls it yet. Safe
/// (not `unsafe`): the pointer is passed through untouched, never
/// dereferenced — strings are immutable values, so no copy is needed.
#[no_mangle]
pub extern "C" fn noctivue_rt_str_from_str(s: *mut u8) -> *mut u8 {
    s
}

/// `noctivue_rt_str_concat(a, b)` — fresh header holding `a` followed by `b`.
#[no_mangle]
pub unsafe extern "C" fn noctivue_rt_str_concat(a: *const u8, b: *const u8) -> *mut u8 {
    let sa = read_str(a);
    let sb = read_str(b);
    let mut buf = Vec::with_capacity(sa.len() + sb.len());
    buf.extend_from_slice(sa.as_bytes());
    buf.extend_from_slice(sb.as_bytes());
    alloc_str(&buf)
}

/// The one exit code every native-mode runtime trap uses. Decided
/// (IMPLEMENTATION_PLAN.md Phase 3, Step 1/2 boundary): every runtime
/// trap on every backend exits with the SAME code regardless of trap
/// kind — this matches the ALREADY-SHIPPED behavior of both other
/// backends (every `VmError` variant collapses to exit 1 in
/// `cmd_run_vm.rs`; every `RuntimeError` variant collapses to exit 1 in
/// `interp/src/lib.rs`'s `run`). There is no precedent anywhere in this
/// codebase for a differentiated exit code per trap kind, so native
/// does not invent one. Every future trap call site (Step 2's
/// `try_unwrap`-on-None/Err, `unreachable`, etc.) MUST pass this
/// constant, never a literal. Revisiting this is a new three-way
/// contract requiring a DECISIONS.md entry and changes to all three
/// backends together, not a native-only choice.
pub const NOCTIVUE_TRAP_EXIT_CODE: i32 = 1;

/// `noctivue_rt_panic(str, exit_code)` — print a message to stderr and
/// terminate with `exit_code`. The native backend's equivalent of the
/// VM's `Err(VmError::...)` path (NIR.md §4.1 item 3's "no silent
/// recovery" discipline). `exit_code` should be
/// `NOCTIVUE_TRAP_EXIT_CODE` for every current and future call site —
/// see that constant's doc comment.
///
/// # Safety
/// `str` must be a header pointer produced by this module's constructors.
#[no_mangle]
pub unsafe extern "C" fn noctivue_rt_panic(str_header: *const u8, exit_code: i32) -> ! {
    let s = read_str(str_header);
    if s.is_empty() {
        eprintln!("noctivue: runtime error");
    } else {
        eprintln!("noctivue: runtime error: {s}");
    }
    runtime_exit(exit_code);
}

/// `noctivue_rt_div_by_zero() -> !` — zero-argument convenience trap for
/// the Cranelift `Div`/`Rem` lowering's pre-check (Step 1d). Kept
/// separate from `noctivue_rt_panic` so the Cranelift lowering site
/// doesn't need to materialize a message string just to trap — the
/// message is owned here, once, in Rust source (easier to keep in sync
/// with the VM's `VmError::DivisionByZero` `Display` text than
/// duplicating the string at every Cranelift call site).
///
/// Exit code is `NOCTIVUE_TRAP_EXIT_CODE` (`1`), matching `noct run-vm`'s
/// trap path (`cmd_run_vm.rs` returns 1 on `VmError`). Stderr prefixes
/// intentionally differ by backend (`VM error:` vs `noctivue: runtime
/// error:`) — the differential harness normalizes the prefix and asserts
/// on trap class + exit code.
#[no_mangle]
pub extern "C" fn noctivue_rt_div_by_zero() -> ! {
    eprintln!("noctivue: runtime error: division by zero");
    runtime_exit(NOCTIVUE_TRAP_EXIT_CODE);
}

/// Checked integer division for native code: the Cranelift backend has
/// no equivalent of the VM's `div_values` zero-check, and a raw `sdiv`
/// by zero traps the process with no Noctivue-level diagnostic. Routing
/// through here keeps the zero-check + message + exit code in one
/// place, owned by Rust source.
///
/// Overflow (`i64::MIN / -1`): Rust's `/` wraps in release, panics in
/// debug — same profile-dependent behavior as the VM's own `a / b`, so
/// native and VM agree under any given profile. Not silent either way.
#[no_mangle]
pub extern "C" fn noctivue_rt_checked_sdiv(a: i64, b: i64) -> i64 {
    if b == 0 {
        noctivue_rt_div_by_zero();
    }
    a.wrapping_div(b)
}

/// Checked unsigned division. Same trap discipline as `checked_sdiv`.
#[no_mangle]
pub extern "C" fn noctivue_rt_checked_udiv(a: u64, b: u64) -> u64 {
    if b == 0 {
        noctivue_rt_div_by_zero();
    }
    a / b
}

/// Checked signed remainder.
///
/// Honest asymmetry note: the VM's `rem_values` does NOT check for zero
/// — `a % 0` panics inside the VM via Rust's own `%` operator (loud, but
/// a Rust panic message, not `VmError::DivisionByZero`). Native routes
/// through the same division-by-zero trap as the other checked ops, so
/// both backends fail loudly on `% 0` with exit code 1, but their stderr
/// text differs. The differential harness treats this as "same trap
/// class", not byte-identical stderr.
#[no_mangle]
pub extern "C" fn noctivue_rt_checked_srem(a: i64, b: i64) -> i64 {
    if b == 0 {
        noctivue_rt_div_by_zero();
    }
    a.wrapping_rem(b)
}

/// Checked unsigned remainder. Same trap discipline as `checked_srem`.
#[no_mangle]
pub extern "C" fn noctivue_rt_checked_urem(a: u64, b: u64) -> u64 {
    if b == 0 {
        noctivue_rt_div_by_zero();
    }
    a % b
}

/// Float remainder: Cranelift IR has no `frem` instruction, so `%` on
/// floats routes through here. Never traps (matches the VM's
/// `a % b` on floats, including NaN/inf propagation via Rust semantics).
#[no_mangle]
pub extern "C" fn noctivue_rt_frem(a: f64, b: f64) -> f64 {
    a % b
}

/// `noctivue_rt_alloc(bytes)` — zeroed record allocation backing
/// aggregate construction in native code. The returned pointer remains
/// valid until `noctivue_rt_shutdown`.
#[no_mangle]
pub extern "C" fn noctivue_rt_alloc(bytes: usize) -> *mut u8 {
    let Ok(layout) = Layout::from_size_align(bytes.max(8), 8) else {
        eprintln!("noctivue: runtime error: allocation size overflow");
        runtime_exit(NOCTIVUE_TRAP_EXIT_CODE);
    };
    let pointer = allocate_tracked(layout, true);
    if pointer.is_null() {
        eprintln!("noctivue: runtime error: allocation failed");
        runtime_exit(NOCTIVUE_TRAP_EXIT_CODE);
    }
    pointer
}

/// Allocate zeroed, individually freeable storage for native data
/// structures. `bytes == 0` still returns a unique 8-byte allocation.
#[no_mangle]
pub extern "C" fn noctivue_rt_alloc_bytes(bytes: usize) -> *mut u8 {
    let Ok(layout) = Layout::from_size_align(bytes.max(8), 8) else {
        eprintln!("noctivue: runtime error: allocation size overflow");
        runtime_exit(NOCTIVUE_TRAP_EXIT_CODE);
    };
    let pointer = allocate_user_bytes(layout);
    if pointer.is_null() {
        eprintln!("noctivue: runtime error: allocation failed");
        runtime_exit(NOCTIVUE_TRAP_EXIT_CODE);
    }
    pointer
}

/// Resize storage returned by `noctivue_rt_alloc_bytes`. The old allocation
/// remains valid if the allocator reports failure.
#[no_mangle]
pub extern "C" fn noctivue_rt_realloc_bytes(pointer: *mut u8, bytes: usize) -> *mut u8 {
    if pointer.is_null() {
        return noctivue_rt_alloc_bytes(bytes);
    }
    let Ok(layout) = Layout::from_size_align(bytes.max(8), 8) else {
        eprintln!("noctivue: runtime error: allocation size overflow");
        runtime_exit(NOCTIVUE_TRAP_EXIT_CODE);
    };
    let resized = runtime_arena()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .reallocate_freeable(pointer, layout);
    match resized {
        Some(pointer) if !pointer.is_null() => pointer,
        Some(_) => {
            eprintln!("noctivue: runtime error: reallocation failed");
            runtime_exit(NOCTIVUE_TRAP_EXIT_CODE);
        }
        None => {
            eprintln!("noctivue: runtime error: realloc of unowned pointer");
            runtime_exit(NOCTIVUE_TRAP_EXIT_CODE);
        }
    }
}

/// Release storage returned by `noctivue_rt_alloc_bytes`; null is a no-op.
#[no_mangle]
pub extern "C" fn noctivue_rt_free_bytes(pointer: *mut u8) {
    if pointer.is_null() {
        return;
    }
    let released = runtime_arena()
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner)
        .release_freeable(pointer);
    if !released {
        eprintln!("noctivue: runtime error: free of unowned pointer");
        runtime_exit(NOCTIVUE_TRAP_EXIT_CODE);
    }
}

fn byte_buffer_registry() -> &'static Mutex<ByteBufferRegistry> {
    BYTE_BUFFERS.get_or_init(|| Mutex::new(ByteBufferRegistry::default()))
}

/// Dispatch checked ByteBuffer operations. `op` is 0=new, 1=len,
/// 2=capacity, 3=append, 4=get, 5=set, 6=snapshot, 7=release.
/// Handles are process-local and become invalid after release.
#[no_mangle]
pub extern "C" fn noctivue_rt_byte_buffer_op(op: u64, handle: u64, index: i64, value: i64) -> u64 {
    let mut snapshot = None;
    let result = {
        let mut registry = byte_buffer_registry()
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        match op {
            0 => {
                let Ok(capacity) = usize::try_from(index) else {
                    drop(registry);
                    runtime_trap("byte_buffer_new_builtin: capacity is out of range");
                };
                let mut buffer = Vec::new();
                if buffer.try_reserve_exact(capacity).is_err() {
                    drop(registry);
                    runtime_trap("byte_buffer_new_builtin: capacity allocation failed");
                }
                let Some(id) = registry.next.checked_add(1) else {
                    drop(registry);
                    runtime_trap("byte_buffer_new_builtin: handle space exhausted");
                };
                registry.next = id;
                registry.buffers.insert(id, buffer);
                id
            }
            1 => match registry.buffers.get(&handle) {
                Some(buffer) => buffer.len() as u64,
                None => runtime_trap("byte buffer handle is released or invalid"),
            },
            2 => match registry.buffers.get(&handle) {
                Some(buffer) => buffer.capacity() as u64,
                None => runtime_trap("byte buffer handle is released or invalid"),
            },
            3 => {
                let Some(byte) = u8::try_from(value).ok() else {
                    drop(registry);
                    runtime_trap("byte_buffer_append_builtin: byte must be between 0 and 255");
                };
                let Some(buffer) = registry.buffers.get_mut(&handle) else {
                    drop(registry);
                    runtime_trap("byte buffer handle is released or invalid");
                };
                if buffer.try_reserve(1).is_err() {
                    drop(registry);
                    runtime_trap("byte_buffer_append_builtin: allocation failed");
                }
                buffer.push(byte);
                buffer.len() as u64
            }
            4 | 5 => {
                let Ok(index) = usize::try_from(index) else {
                    drop(registry);
                    runtime_trap("byte buffer index is out of range");
                };
                if op == 4 {
                    match registry
                        .buffers
                        .get(&handle)
                        .and_then(|buffer| buffer.get(index))
                    {
                        Some(byte) => u64::from(*byte),
                        None => runtime_trap("byte buffer index is out of bounds"),
                    }
                } else {
                    let Some(byte) = u8::try_from(value).ok() else {
                        drop(registry);
                        runtime_trap("byte_buffer_set_builtin: byte must be between 0 and 255");
                    };
                    let Some(buffer) = registry.buffers.get_mut(&handle) else {
                        drop(registry);
                        runtime_trap("byte buffer handle is released or invalid");
                    };
                    let Some(previous) = buffer.get_mut(index) else {
                        drop(registry);
                        runtime_trap("byte buffer index is out of bounds");
                    };
                    let previous_byte = *previous;
                    *previous = byte;
                    u64::from(previous_byte)
                }
            }
            6 => {
                let Some(buffer) = registry.buffers.get(&handle) else {
                    drop(registry);
                    runtime_trap("byte buffer handle is released or invalid");
                };
                snapshot = Some(buffer.clone());
                0
            }
            7 => {
                if registry.buffers.remove(&handle).is_none() {
                    drop(registry);
                    runtime_trap("byte buffer handle is released or invalid");
                }
                0
            }
            _ => {
                drop(registry);
                runtime_trap("invalid ByteBuffer operation");
            }
        }
    };
    if let Some(bytes) = snapshot {
        let Some(slots) = bytes.len().checked_add(1) else {
            runtime_trap("byte_buffer_snapshot_builtin: size overflow");
        };
        let Some(size) = slots.checked_mul(std::mem::size_of::<u64>()) else {
            runtime_trap("byte_buffer_snapshot_builtin: size overflow");
        };
        let list = noctivue_rt_alloc(size).cast::<u64>();
        unsafe {
            list.write(bytes.len() as u64);
            for (position, byte) in bytes.into_iter().enumerate() {
                list.add(position + 1).write(u64::from(byte));
            }
        }
        list as usize as u64
    } else {
        result
    }
}

fn runtime_trap(message: &str) -> ! {
    eprintln!("noctivue: runtime error: {message}");
    runtime_exit(NOCTIVUE_TRAP_EXIT_CODE)
}

/// `noctivue_rt_list_get(list, idx)` — bounds-checked element read
/// from a `[len, e0, e1, ...]` i64 record. Traps loudly (stderr +
/// `NOCTIVUE_TRAP_EXIT_CODE`) on out-of-bounds — same discipline as
/// element stores, never a silent garbage read.
///
/// # Safety
/// `list` must point to a readable record whose first slot holds a
/// valid element count.
#[no_mangle]
pub unsafe extern "C" fn noctivue_rt_list_get(list: *const u8, idx: i64) -> i64 {
    let len = *(list as *const i64);
    if idx < 0 || idx >= len {
        eprintln!("noctivue: runtime error: list index out of bounds");
        runtime_exit(NOCTIVUE_TRAP_EXIT_CODE);
    }
    *(list as *const i64).add(1 + idx as usize)
}

/// `noctivue_rt_string_char_at(string, idx)` — return the Unicode scalar at
/// a zero-based character index. Invalid headers and out-of-range indices
/// trap consistently instead of returning an invalid Char value.
///
/// # Safety
/// `header` must point to a readable Noctivue string header.
#[no_mangle]
pub unsafe extern "C" fn noctivue_rt_string_char_at(header: *const u8, idx: i64) -> u32 {
    let trap = |message: &str| -> ! {
        eprintln!("noctivue: runtime error: {message}");
        runtime_exit(NOCTIVUE_TRAP_EXIT_CODE);
    };
    if header.is_null() {
        trap("string index on a null header");
    }
    if idx < 0 {
        trap("string index out of bounds");
    }
    let data = *(header as *const *const u8);
    let len = *(header as *const usize).add(1);
    if len == 0 || data.is_null() {
        trap("string index out of bounds");
    }
    let bytes = slice::from_raw_parts(data, len);
    let value = str::from_utf8(bytes).unwrap_or_else(|_| trap("invalid UTF-8 string"));
    value
        .chars()
        .nth(idx as usize)
        .map(u32::from)
        .unwrap_or_else(|| trap("string index out of bounds"))
}

/// `noctivue_rt_list_append(list, value)` — allocate a fresh list and append
/// one packed i64 slot. Lists use the `[len, element...]` representation.
///
/// # Safety
/// `list` must point to a readable record whose first slot holds a valid
/// nonnegative element count and whose following slots contain that many i64s.
#[no_mangle]
pub unsafe extern "C" fn noctivue_rt_list_append(list: *const u8, value: i64) -> *mut u8 {
    if list.is_null() {
        eprintln!("noctivue: runtime error: cannot append to a null list");
        runtime_exit(NOCTIVUE_TRAP_EXIT_CODE);
    }
    let len = *(list as *const i64);
    let Some(new_len) = len.checked_add(1) else {
        eprintln!("noctivue: runtime error: list length overflow");
        runtime_exit(NOCTIVUE_TRAP_EXIT_CODE);
    };
    if len < 0 {
        eprintln!("noctivue: runtime error: invalid list length");
        runtime_exit(NOCTIVUE_TRAP_EXIT_CODE);
    }
    let Some(bytes) = new_len
        .checked_add(1)
        .and_then(|slots| slots.checked_mul(std::mem::size_of::<i64>() as i64))
        .and_then(|bytes| {
            usize::try_from(bytes)
                .ok()
                .filter(|size| *size <= isize::MAX as usize)
        })
    else {
        eprintln!("noctivue: runtime error: list allocation size overflow");
        runtime_exit(NOCTIVUE_TRAP_EXIT_CODE);
    };
    let appended = noctivue_rt_alloc(bytes);
    if appended.is_null() {
        eprintln!("noctivue: runtime error: list allocation failed");
        runtime_exit(NOCTIVUE_TRAP_EXIT_CODE);
    }
    std::ptr::copy_nonoverlapping(list, appended, bytes - std::mem::size_of::<i64>());
    *(appended as *mut i64) = new_len;
    *((appended as *mut i64).add(new_len as usize)) = value;
    appended
}

/// `noctivue_rt_strlen(ptr)` — NUL scan for the FFI round trip
/// (Phase 3 exit criterion). No platform `libc` dependency: "scan
/// for NUL" is the whole implementation. Null header/data pointer
/// yields 0; interior NULs stop the scan (C semantics). Noctivue
/// strings are UTF-8 and NOT necessarily null-terminated (FFI.md
/// §7) — the FFI boundary pays the NUL cost, never these helpers.
///
/// # Safety
/// Beyond the null cases above, `ptr` must be a header whose `data`
/// points to at least one readable byte.
#[no_mangle]
pub unsafe extern "C" fn noctivue_rt_strlen(ptr: *const u8) -> i64 {
    if ptr.is_null() {
        return 0;
    }
    let data = *(ptr as *const *const u8);
    if data.is_null() {
        return 0;
    }
    let mut len: i64 = 0;
    while *data.add(len as usize) != 0 {
        len += 1;
    }
    len
}

// ── Phase 5/M4 host-I/O builtins ────────────────────────────────────────────
// Scalar-shaped operations use direct runtime calls; binary file operations
// return native list/result records matching the compiler's aggregate ABI.
// Each mirrors `interp/src/lib.rs`'s `eval_builtin` arm exactly
// (messages, byte counts, blocking behavior); the interpreter is the
// oracle. Result/Option/List-returning builtins need explicit aggregate
// layouts at the compiler/runtime boundary; binary file I/O uses the NIR
// list/result layout documented below.

/// `noctivue_rt_sleep_ms(ms: I64)` — block the calling thread for `ms`
/// milliseconds. Traps loudly on negative input with the interpreter's
/// exact message (the zero-check + message live here, like the checked
/// division helpers own theirs).
#[no_mangle]
pub extern "C" fn noctivue_rt_sleep_ms(ms: i64) {
    if ms < 0 {
        unsafe {
            let msg =
                alloc_str("sleep_builtin requires a non-negative Int (milliseconds)".as_bytes());
            noctivue_rt_panic(msg, NOCTIVUE_TRAP_EXIT_CODE);
        }
    }
    std::thread::sleep(std::time::Duration::from_millis(ms as u64));
}

/// Flush stdout and terminate with a source-requested process exit code.
#[no_mangle]
pub extern "C" fn noctivue_rt_exit(code: i64) -> ! {
    let mut stdout = std::io::stdout();
    if let Err(error) = std::io::Write::flush(&mut stdout) {
        eprintln!("runtime error: failed to flush stdout: {error}");
        runtime_exit(1);
    }
    if !(0..=255).contains(&code) {
        eprintln!("runtime error: exit code {code} is outside 0..=255");
        runtime_exit(1);
    }
    runtime_exit(code as i32)
}

/// Return the command-line arguments after the executable as a packed
/// Noctivue list of String pointers.
#[no_mangle]
pub extern "C" fn noctivue_rt_args() -> *mut u8 {
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    let Ok(len) = i64::try_from(args.len()) else {
        eprintln!("noctivue: runtime error: argument count overflow");
        runtime_exit(NOCTIVUE_TRAP_EXIT_CODE);
    };
    let Some(bytes) = args
        .len()
        .checked_add(1)
        .and_then(|slots| slots.checked_mul(std::mem::size_of::<i64>()))
    else {
        eprintln!("noctivue: runtime error: argument list size overflow");
        runtime_exit(NOCTIVUE_TRAP_EXIT_CODE);
    };
    let list = noctivue_rt_alloc(bytes);
    if list.is_null() {
        eprintln!("noctivue: runtime error: argument list allocation failed");
        runtime_exit(NOCTIVUE_TRAP_EXIT_CODE);
    }
    unsafe {
        let slots = list.cast::<i64>();
        *slots = len;
        for (index, arg) in args.iter().enumerate() {
            *slots.add(index + 1) = alloc_str(arg.as_bytes()) as i64;
        }
    }
    list
}

/// `noctivue_rt_fs_exists(path: I64) -> I8` (`0` = false) — mirrors
/// the interpreter's `fs_exists` (nonexistent paths are `false`, never
/// an error).
///
/// # Safety
/// `path` must be a header pointer produced by this module's constructors.
#[no_mangle]
pub unsafe extern "C" fn noctivue_rt_fs_exists(path: *const u8) -> u8 {
    let p = read_str(path);
    u8::from(std::path::Path::new(p).exists())
}

unsafe fn alloc_result(tag: i64, payload: i64) -> *mut u8 {
    let result = noctivue_rt_alloc(16);
    let slots = result.cast::<i64>();
    *slots = tag;
    *slots.add(1) = payload;
    result
}

unsafe fn alloc_error_result(message: &str) -> *mut u8 {
    let message = alloc_str(message.as_bytes());
    alloc_result(1, message as i64)
}

/// Read a file and return the native NIR representation of
/// `Result<List<Int>, String>`: a result record `[tag, payload]` containing
/// a list record `[len, byte0, ...]` on success.
///
/// # Safety
/// `path` must be a header pointer produced by this module's constructors.
#[no_mangle]
pub unsafe extern "C" fn noctivue_rt_fs_read_bytes(path: *const u8) -> *mut u8 {
    let path = read_str(path);
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) => return alloc_error_result(&error.to_string()),
    };
    let Some(allocation_size) = bytes
        .len()
        .checked_add(1)
        .and_then(|slots| slots.checked_mul(std::mem::size_of::<i64>()))
    else {
        return alloc_error_result("fs_read_bytes: file is too large");
    };
    let list = noctivue_rt_alloc(allocation_size);
    let slots = list.cast::<i64>();
    *slots = bytes.len() as i64;
    for (index, byte) in bytes.iter().enumerate() {
        *slots.add(index + 1) = i64::from(*byte);
    }
    alloc_result(0, list as i64)
}

/// Write a native NIR `List<Int>` to disk, returning
/// `Result<Unit, String>`. The full list is range-checked before the file is
/// opened, so an invalid byte never leaves a truncated or partial file.
///
/// # Safety
/// `path` must be a string header and `list` a `[len, element...]` record
/// produced by this runtime's native aggregate ABI.
#[no_mangle]
pub unsafe extern "C" fn noctivue_rt_fs_write_bytes(path: *const u8, list: *const u8) -> *mut u8 {
    let Some(allocation_size) = tracked_allocation_size(list) else {
        return alloc_error_result("fs_write_bytes: expected path String and [Int]");
    };
    if allocation_size < std::mem::size_of::<i64>() {
        return alloc_error_result("fs_write_bytes: invalid byte list record");
    }
    let len = *(list.cast::<i64>());
    let Ok(len) = usize::try_from(len) else {
        return alloc_error_result("fs_write_bytes: invalid byte list length");
    };
    let Some(record_size) = len
        .checked_add(1)
        .and_then(|slots| slots.checked_mul(std::mem::size_of::<i64>()))
    else {
        return alloc_error_result("fs_write_bytes: invalid byte list length");
    };
    if record_size > allocation_size {
        return alloc_error_result("fs_write_bytes: invalid byte list record");
    }
    let mut bytes = Vec::new();
    if bytes.try_reserve_exact(len).is_err() {
        return alloc_error_result("fs_write_bytes: byte list is too large");
    }
    let values = list.cast::<i64>().add(1);
    for index in 0..len {
        let value = *values.add(index);
        let Ok(byte) = u8::try_from(value) else {
            return alloc_error_result(&format!(
                "fs_write_bytes: element at index {index} is not an Int in 0..=255"
            ));
        };
        bytes.push(byte);
    }
    match std::fs::write(read_str(path), bytes) {
        Ok(()) => alloc_result(0, 0),
        Err(error) => alloc_error_result(&error.to_string()),
    }
}

/// `noctivue_rt_io_write(str: I64)` — stdout, no trailing newline
/// (matches the interpreter's `print!`-without-newline).
///
/// # Safety
/// `str` must be a header pointer produced by this module's constructors.
#[no_mangle]
pub unsafe extern "C" fn noctivue_rt_io_write(str_header: *const u8) {
    let s = read_str(str_header);
    let stdout = std::io::stdout();
    let mut lock = stdout.lock();
    let _ = lock.write_all(s.as_bytes());
    let _ = lock.flush();
}

/// `noctivue_rt_io_writeln(str: I64)` — stdout plus a newline (matches
/// the interpreter's `println!`).
///
/// # Safety
/// `str` must be a header pointer produced by this module's constructors.
#[no_mangle]
pub unsafe extern "C" fn noctivue_rt_io_writeln(str_header: *const u8) {
    let s = read_str(str_header);
    let stdout = std::io::stdout();
    let mut lock = stdout.lock();
    let _ = lock.write_all(s.as_bytes());
    let _ = lock.write_all(b"\n");
    let _ = lock.flush();
}

/// `noctivue_rt_env_set(name: I64, value: I64)` — set a process
/// environment variable (mirrors the interpreter's `env_set_builtin`).
///
/// # Safety
/// Both pointers must be header pointers produced by this module's
/// constructors.
#[no_mangle]
pub unsafe extern "C" fn noctivue_rt_env_set(name: *const u8, value: *const u8) {
    let n = read_str(name).to_owned();
    let v = read_str(value).to_owned();
    unsafe { std::env::set_var(n, v) };
}

/// `noctivue_rt_log_emit(level: I64, message: I64)` — one
/// `[LEVEL] message` line to stderr, no timestamp (deterministic
/// output — mirrors the interpreter's `log_emit_builtin` exactly; the
/// level gate lives in `log/log.nv`, this pipe stays dumb).
///
/// # Safety
/// Both pointers must be header pointers produced by this module's
/// constructors.
#[no_mangle]
pub unsafe extern "C" fn noctivue_rt_log_emit(level: *const u8, message: *const u8) {
    let l = read_str(level).to_owned();
    let m = read_str(message).to_owned();
    eprintln!("[{}] {}", l.to_ascii_uppercase(), m);
}

// Native http-server route table. `http_server_listen` is VM-only
// (its `Result` return has no native representation yet), so no
// listener can exist in this process — but `register`/`shutdown` are
// unconditionally `Unit` on every path (unknown handles are ignored,
// never errors), and this table keeps that behavior structural
// instead of stubbed: entries would serve nothing today (serving
// needs callbacks into compiled program code, which is why
// `serve_loop` stays a loud `UnsupportedInstr`), yet the observable
// contract — register-then-shutdown is silent `Unit` — holds exactly
// (stored routes are never read today — the shape is kept so
// `register` stays structural, not stubbed).
#[allow(dead_code)]
struct NativeRoute {
    method: String,
    path_pattern: String,
    handler: String,
}

struct NativeServerState {
    routes: Vec<NativeRoute>,
    shutdown: bool,
}

static NATIVE_SERVERS: std::sync::Mutex<Option<std::collections::HashMap<i64, NativeServerState>>> =
    std::sync::Mutex::new(None);

fn native_servers(
) -> std::sync::MutexGuard<'static, Option<std::collections::HashMap<i64, NativeServerState>>> {
    NATIVE_SERVERS.lock().unwrap_or_else(|e| e.into_inner())
}

/// `noctivue_rt_http_server_register(server: I64, method: I64,
/// path: I64, handler: I64)` — record a route on a known server;
/// unknown servers are ignored (mirrors the interpreter exactly).
///
/// # Safety
/// The three string pointers must be header pointers produced by this
/// module's constructors.
#[no_mangle]
pub unsafe extern "C" fn noctivue_rt_http_server_register(
    server: i64,
    method: *const u8,
    path: *const u8,
    handler: *const u8,
) {
    let m = read_str(method).to_owned();
    let p = read_str(path).to_owned();
    let h = read_str(handler).to_owned();
    if let Some(table) = native_servers().as_mut() {
        if let Some(state) = table.get_mut(&server) {
            state.routes.push(NativeRoute {
                method: m,
                path_pattern: p,
                handler: h,
            });
        }
    }
}

/// `noctivue_rt_http_server_shutdown(server: I64)` — flag the server
/// stopped and drop it from the table (unknown servers are a silent
/// no-op, mirroring the interpreter exactly).
#[no_mangle]
pub extern "C" fn noctivue_rt_http_server_shutdown(server: i64) {
    if let Some(table) = native_servers().as_mut() {
        if let Some(state) = table.get_mut(&server) {
            state.shutdown = true;
        }
        table.remove(&server);
    }
}

/// `noctivue_dashboard_echo(str: I64) -> I64` — echo a string back
/// through the FFI boundary. Used by the dashboard UI for round-trip
/// string exposure.
#[no_mangle]
pub extern "C" fn noctivue_dashboard_echo(str: i64) -> i64 {
    str
}

/// `noctivue_dashboard_arith(a: I64, b: I64) -> I64` — add two i64 values
/// through the FFI boundary. Used by the dashboard UI for arithmetic
/// exposure.
#[no_mangle]
pub extern "C" fn noctivue_dashboard_arith(a: i64, b: i64) -> i64 {
    a.wrapping_add(b)
}

/// Native runtime equality helpers for strings and characters.
#[no_mangle]
/// # Safety
/// Both non-null arguments must point to valid Noctivue string headers.
pub unsafe extern "C" fn noctivue_rt_string_eq(a: i64, b: i64) -> i64 {
    let left = a as *const u8;
    let right = b as *const u8;
    if left == right {
        return 1;
    }
    if left.is_null() || right.is_null() {
        return 0;
    }

    let left_data = *(left as *const *const u8);
    let left_len = *(left as *const usize).add(1);
    let right_data = *(right as *const *const u8);
    let right_len = *(right as *const usize).add(1);
    if left_len != right_len {
        return 0;
    }
    if left_len == 0 {
        return 1;
    }
    if left_data.is_null() || right_data.is_null() || left_len > isize::MAX as usize {
        return 0;
    }
    (slice::from_raw_parts(left_data, left_len) == slice::from_raw_parts(right_data, right_len))
        as i64
}

#[no_mangle]
pub extern "C" fn noctivue_rt_char_eq(a: i64, b: i64) -> i64 {
    if a == b {
        1
    } else {
        0
    }
}

/// `noctivue_rt_char_gt(a: I64, b: I64) -> I8` — char greater-than.
#[no_mangle]
pub extern "C" fn noctivue_rt_char_gt(a: i64, b: i64) -> u8 {
    (a > b) as u8
}

/// `noctivue_rt_char_le(a: I64, b: I64) -> I8` — char less-than-or-equal.
#[no_mangle]
pub extern "C" fn noctivue_rt_char_le(a: i64, b: i64) -> u8 {
    (a <= b) as u8
}

/// `noctivue_rt_string_push(s: I64, c: I64) -> I64` — push a char onto a string.
#[no_mangle]
pub unsafe extern "C" fn noctivue_rt_string_push(s: i64, c: i64) -> *mut u8 {
    let header = s as *const (*const u8, usize);
    if header.is_null() {
        return noctivue_rt_str_from_parts(std::ptr::null(), 0);
    }
    let data = (*header).0;
    let len = (*header).1;
    let ch = match char::from_u32(c as u32) {
        Some(ch) => ch,
        None => {
            noctivue_rt_panic(
                alloc_str(b"invalid Unicode scalar value").cast(),
                NOCTIVUE_TRAP_EXIT_CODE,
            );
        }
    };
    let mut encoded = [0u8; 4];
    let encoded = ch.encode_utf8(&mut encoded).as_bytes();
    let Some(new_len) = len.checked_add(encoded.len()) else {
        eprintln!("noctivue: runtime error: string length overflow");
        runtime_exit(NOCTIVUE_TRAP_EXIT_CODE);
    };
    let Ok(layout) = Layout::from_size_align(new_len, 1) else {
        eprintln!("noctivue: runtime error: string allocation size overflow");
        runtime_exit(NOCTIVUE_TRAP_EXIT_CODE);
    };
    let dst = allocate_tracked(layout, false);
    if dst.is_null() {
        eprintln!("noctivue: runtime error: string allocation failed");
        runtime_exit(NOCTIVUE_TRAP_EXIT_CODE);
    }
    if data.is_null() || len == 0 {
        std::ptr::write_bytes(dst, 0, new_len);
    } else {
        std::ptr::copy_nonoverlapping(data, dst, len);
    }
    std::ptr::copy_nonoverlapping(encoded.as_ptr(), dst.add(len), encoded.len());
    let new_header = alloc_str(slice::from_raw_parts(dst, new_len));
    new_header
}

/// `noctivue_rt_string_pop(s: I64) -> I64` — pop a char from a string.
/// Returns the new string header (empty string if original was empty).
#[no_mangle]
pub unsafe extern "C" fn noctivue_rt_string_pop(s: i64) -> *mut u8 {
    let header = s as *const (*const u8, usize);
    if header.is_null() {
        return noctivue_rt_str_from_parts(std::ptr::null(), 0);
    }
    let data = (*header).0;
    let len = (*header).1;
    if len == 0 {
        return noctivue_rt_str_from_parts(std::ptr::null(), 0);
    }
    let new_len = len - 1;
    noctivue_rt_str_from_parts(data, new_len)
}

// ── Phase 5: net.http FFI stubs ──────────────────────────────────────────────
//
// These are identity/passthrough stubs that allow the .nv stdlib to call
// them without linker errors. Real network I/O is implemented in later
// Phase 5 iterations; the symbols exist so the API surface is wired.
// Each takes a String header pointer (I64 per abi.rs contract) and
// returns an I64 (String header) representing the result or empty error string.

/// `noctivue_rt_http_get(url: I64) -> I64` — placeholder; returns empty string.
/// Real implementation will perform a DNS lookup + TCP connect + HTTP/1.1 request.
#[no_mangle]
pub extern "C" fn noctivue_rt_http_get(_url: i64) -> i64 {
    0
}

/// `noctivue_rt_http_post(url: I64, body: I64) -> I64` — placeholder.
#[no_mangle]
pub extern "C" fn noctivue_rt_http_post(_url: i64, _body: i64) -> i64 {
    0
}

/// `noctivue_rt_http_server_start(port: I64) -> I64` — returns opaque server handle or 0 on failure.
#[no_mangle]
pub extern "C" fn noctivue_rt_http_server_start(_port: i64) -> i64 {
    0
}

/// `noctivue_rt_http_server_serve(server: I64)` — blocks running the server event loop.
#[no_mangle]
pub extern "C" fn noctivue_rt_http_server_serve(_server: i64) {}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicU64;

    static HOSTIO_TEST_ID: AtomicU64 = AtomicU64::new(0);

    #[test]
    fn allocation_arena_releases_storage_and_can_be_reused() {
        let mut arena = AllocationArena::default();
        let layout = Layout::from_size_align(24, 8).expect("valid test layout");
        let allocation = arena.allocate(layout, true);
        assert!(!allocation.is_null());
        unsafe {
            assert_eq!(*(allocation as *const u64), 0);
            *(allocation as *mut u64) = 42;
            assert_eq!(*(allocation as *const u64), 42);
        }
        assert_eq!(arena.release_all(), 1);
        assert!(arena.allocations.is_empty());

        assert!(!arena.allocate(layout, false).is_null());
        assert_eq!(arena.release_all(), 1);
    }

    #[test]
    fn freeable_arena_allocations_can_grow_and_be_released_once() {
        let mut arena = AllocationArena::default();
        let initial_layout = Layout::from_size_align(8, 8).expect("valid initial layout");
        let pointer = arena.allocate_freeable(initial_layout, true);
        assert!(!pointer.is_null());
        unsafe { *(pointer as *mut u64) = 0xfeed_beef };

        let grown_layout = Layout::from_size_align(64, 8).expect("valid grown layout");
        let pointer = arena
            .reallocate_freeable(pointer, grown_layout)
            .expect("tracked allocations can be resized");
        assert!(!pointer.is_null());
        unsafe { assert_eq!(*(pointer as *const u64), 0xfeed_beef) };
        assert_eq!(arena.allocation_size(pointer), Some(64));
        assert!(arena.release_freeable(pointer));
        assert!(!arena.release_freeable(pointer));
        assert!(arena.allocations.is_empty());
    }

    #[test]
    fn byte_buffer_grows_patches_snapshots_and_releases() {
        let handle = noctivue_rt_byte_buffer_op(0, 0, 1, 0);
        assert_eq!(noctivue_rt_byte_buffer_op(1, handle, 0, 0), 0);
        assert!(noctivue_rt_byte_buffer_op(2, handle, 0, 0) >= 1);
        assert_eq!(noctivue_rt_byte_buffer_op(3, handle, 0, 65), 1);
        assert_eq!(noctivue_rt_byte_buffer_op(3, handle, 0, 66), 2);
        assert!(noctivue_rt_byte_buffer_op(2, handle, 0, 0) >= 2);

        let snapshot = noctivue_rt_byte_buffer_op(6, handle, 0, 0) as *const u64;
        unsafe {
            assert_eq!(*snapshot, 2);
            assert_eq!(*snapshot.add(1), 65);
            assert_eq!(*snapshot.add(2), 66);
        }
        assert_eq!(noctivue_rt_byte_buffer_op(5, handle, 1, 67), 66);
        assert_eq!(noctivue_rt_byte_buffer_op(4, handle, 1, 0), 67);
        unsafe { assert_eq!(*snapshot.add(2), 66) };
        assert_eq!(noctivue_rt_byte_buffer_op(7, handle, 0, 0), 0);
    }

    #[test]
    fn arc_retain_keeps_payload_alive_until_the_last_release() {
        let before = ARC_OBJECTS.load(Ordering::Relaxed);
        unsafe {
            let handle = noctivue_rt_arc_alloc(0xfeed_beef) as usize as *mut NvArcHeader;
            assert_eq!(ARC_OBJECTS.load(Ordering::Relaxed), before + 1);
            assert_eq!((*handle).strong.load(Ordering::Relaxed), 1);
            assert_eq!((*handle).value, 0xfeed_beef);
            assert_eq!(noctivue_rt_arc_load(handle as usize as u64), 0xfeed_beef);

            noctivue_rt_arc_retain(handle as usize as u64);
            assert_eq!((*handle).strong.load(Ordering::Relaxed), 2);
            noctivue_rt_arc_release(handle as usize as u64);
            assert_eq!((*handle).strong.load(Ordering::Relaxed), 1);
            assert_eq!((*handle).value, 0xfeed_beef);
            assert_eq!(ARC_OBJECTS.load(Ordering::Relaxed), before + 1);

            noctivue_rt_arc_release(handle as usize as u64);
            assert_eq!(ARC_OBJECTS.load(Ordering::Relaxed), before);
        }
    }

    #[test]
    fn headers_round_trip() {
        unsafe {
            let h = noctivue_rt_str_from_parts(b"hello".as_ptr(), 5);
            assert_eq!(read_str(h), "hello");
            let n = noctivue_rt_str_from_int(-42);
            assert_eq!(read_str(n), "-42");
            let t = noctivue_rt_str_from_bool(1);
            assert_eq!(read_str(t), "true");
            let c = noctivue_rt_str_from_char('λ' as u32);
            assert_eq!(read_str(c), "λ");
            let c = noctivue_rt_str_concat(h, n);
            assert_eq!(read_str(c), "hello-42");
        }
    }

    #[test]
    fn string_push_encodes_utf8_characters() {
        unsafe {
            let empty = alloc_str(b"");
            let lambda = noctivue_rt_string_push(empty as i64, 'λ' as i64);
            assert_eq!(read_str(lambda), "λ");
            let emoji = noctivue_rt_string_push(lambda as i64, '🦀' as i64);
            assert_eq!(read_str(emoji), "λ🦀");
        }
    }

    #[test]
    fn c_string_conversion_supports_empty_values_and_explicit_free() {
        unsafe {
            let value = alloc_str(b"native text");
            let cstr = noctivue_rt_string_to_cstr(value);
            assert!(!cstr.is_null());
            assert_eq!(
                std::ffi::CStr::from_ptr(cstr.cast()).to_bytes(),
                b"native text"
            );
            noctivue_rt_cstr_free(cstr);

            let empty = alloc_str(b"");
            let empty_cstr = noctivue_rt_string_to_cstr(empty);
            assert!(!empty_cstr.is_null());
            assert_eq!(std::ffi::CStr::from_ptr(empty_cstr.cast()).to_bytes(), b"");
            noctivue_rt_cstr_free(empty_cstr);
            noctivue_rt_cstr_free(std::ptr::null_mut());
        }
    }

    #[test]
    fn print_handles_null_safely() {
        unsafe {
            noctivue_rt_print(std::ptr::null());
        }
    }

    #[test]
    fn str_from_str_is_identity() {
        unsafe {
            let h = noctivue_rt_str_from_parts(b"hello".as_ptr(), 5);
            assert_eq!(noctivue_rt_str_from_str(h), h);
            assert_eq!(read_str(noctivue_rt_str_from_str(h)), "hello");
        }
    }

    #[test]
    fn string_equality_compares_contents_not_header_addresses() {
        unsafe {
            let empty_a = alloc_str(b"");
            let empty_b = alloc_str(b"");
            let text_a = alloc_str(b"same");
            let text_b = alloc_str(b"same");
            let other = alloc_str(b"other");

            assert_eq!(noctivue_rt_string_eq(empty_a as i64, empty_b as i64), 1);
            assert_eq!(noctivue_rt_string_eq(text_a as i64, text_b as i64), 1);
            assert_eq!(noctivue_rt_string_eq(text_a as i64, other as i64), 0);
        }
    }

    #[test]
    fn alloc_and_list_get_round_trip() {
        unsafe {
            let rec = noctivue_rt_alloc(24);
            assert!(!rec.is_null());
            // Zeroed: fresh slots read back 0 without any store.
            assert_eq!(*(rec as *const i64), 0);
            // Shape a 2-list manually: [len=2][10][20].
            *(rec as *mut i64) = 2;
            *(rec as *mut i64).add(1) = 10;
            *(rec as *mut i64).add(2) = 20;
            assert_eq!(noctivue_rt_list_get(rec, 0), 10);
            assert_eq!(noctivue_rt_list_get(rec, 1), 20);
        }
    }

    #[test]
    fn string_char_at_reads_unicode_scalars_by_character_index() {
        unsafe {
            let string = make_noct_string("Aé🙂");
            assert_eq!(noctivue_rt_string_char_at(string, 0), 'A' as u32);
            assert_eq!(noctivue_rt_string_char_at(string, 1), 'é' as u32);
            assert_eq!(noctivue_rt_string_char_at(string, 2), '🙂' as u32);
        }
    }

    #[test]
    fn list_append_copies_prior_values_and_adds_one_slot() {
        unsafe {
            let original = noctivue_rt_alloc(24);
            *(original as *mut i64) = 2;
            *((original as *mut i64).add(1)) = 10;
            *((original as *mut i64).add(2)) = 20;
            let appended = noctivue_rt_list_append(original, 30);
            assert_eq!(*(appended as *const i64), 3);
            assert_eq!(noctivue_rt_list_get(appended, 0), 10);
            assert_eq!(noctivue_rt_list_get(appended, 1), 20);
            assert_eq!(noctivue_rt_list_get(appended, 2), 30);
            assert_eq!(*(original as *const i64), 2);
        }
    }

    #[test]
    fn hostio_sleep_zero_returns() {
        // Zero sleep is a no-op (negative traps the process, so it is
        // covered CLI-side in `native_build.rs`, never here).
        noctivue_rt_sleep_ms(0);
    }

    #[test]
    fn hostio_fs_exists_true_and_false() {
        unsafe {
            let dir = std::env::temp_dir().join("noctivue-rt-hostio");
            std::fs::create_dir_all(&dir).ok();
            let present = dir.join("present.txt");
            std::fs::write(&present, b"x").unwrap();
            let here = alloc_str(present.to_string_lossy().as_bytes());
            assert_eq!(noctivue_rt_fs_exists(here), 1);
            let gone = alloc_str(dir.join("absent.txt").to_string_lossy().as_bytes());
            assert_eq!(noctivue_rt_fs_exists(gone), 0);
            let _ = std::fs::remove_dir_all(&dir);
        }
    }

    #[test]
    fn hostio_binary_read_write_use_nir_list_and_result_layouts() {
        let id = HOSTIO_TEST_ID.fetch_add(1, Ordering::Relaxed);
        let path =
            std::env::temp_dir().join(format!("noctivue-rt-bytes-{}-{id}.bin", std::process::id()));
        let path_str = path.to_string_lossy();
        unsafe {
            let path_header = alloc_str(path_str.as_bytes());
            let list = noctivue_rt_alloc(40);
            let slots = list.cast::<i64>();
            *slots = 4;
            *slots.add(1) = 0;
            *slots.add(2) = 127;
            *slots.add(3) = 128;
            *slots.add(4) = 255;

            let write_result = noctivue_rt_fs_write_bytes(path_header, list).cast::<i64>();
            assert_eq!(*write_result, 0);
            assert_eq!(*write_result.add(1), 0);
            assert_eq!(std::fs::read(&path).unwrap(), [0, 127, 128, 255]);

            let read_result = noctivue_rt_fs_read_bytes(path_header).cast::<i64>();
            assert_eq!(*read_result, 0);
            let read_list = (*read_result.add(1)) as *const i64;
            assert_eq!(*read_list, 4);
            assert_eq!(
                std::slice::from_raw_parts(read_list.add(1), 4),
                [0, 127, 128, 255]
            );
        }
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn hostio_binary_write_rejects_out_of_range_values_before_file_creation() {
        let id = HOSTIO_TEST_ID.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "noctivue-rt-invalid-bytes-{}-{id}.bin",
            std::process::id()
        ));
        let path_str = path.to_string_lossy();
        unsafe {
            let path_header = alloc_str(path_str.as_bytes());
            let list = noctivue_rt_alloc(24);
            let slots = list.cast::<i64>();
            *slots = 2;
            *slots.add(1) = 7;
            *slots.add(2) = 256;

            let result = noctivue_rt_fs_write_bytes(path_header, list).cast::<i64>();
            assert_eq!(*result, 1);
            assert_eq!(
                read_str((*result.add(1)) as *const u8),
                "fs_write_bytes: element at index 1 is not an Int in 0..=255"
            );
            assert!(!path.exists());
        }
    }

    #[test]
    fn hostio_binary_write_rejects_a_list_length_beyond_its_record() {
        let id = HOSTIO_TEST_ID.fetch_add(1, Ordering::Relaxed);
        let path = std::env::temp_dir().join(format!(
            "noctivue-rt-truncated-bytes-{}-{id}.bin",
            std::process::id()
        ));
        let path_str = path.to_string_lossy();
        unsafe {
            let path_header = alloc_str(path_str.as_bytes());
            let list = noctivue_rt_alloc(8);
            *(list.cast::<i64>()) = 2;

            let result = noctivue_rt_fs_write_bytes(path_header, list).cast::<i64>();
            assert_eq!(*result, 1);
            assert_eq!(
                read_str((*result.add(1)) as *const u8),
                "fs_write_bytes: invalid byte list record"
            );
            assert!(!path.exists());
        }
    }

    #[test]
    fn hostio_io_writes_handle_null_safely() {
        // Output itself is asserted CLI-side (pipes); here the
        // contract is "never traps, null-safe like `print`".
        unsafe {
            let h = noctivue_rt_str_from_parts(b"hi".as_ptr(), 2);
            noctivue_rt_io_write(h);
            noctivue_rt_io_writeln(h);
            noctivue_rt_io_write(std::ptr::null());
            noctivue_rt_io_writeln(std::ptr::null());
        }
    }

    #[test]
    fn hostio_env_set_round_trip() {
        unsafe {
            let name = alloc_str(b"NOCTIVUE_RT_HOSTIO_TEST".as_slice());
            let value = alloc_str(b"v42".as_slice());
            noctivue_rt_env_set(name, value);
            assert_eq!(
                std::env::var("NOCTIVUE_RT_HOSTIO_TEST").as_deref(),
                Ok("v42")
            );
            std::env::remove_var("NOCTIVUE_RT_HOSTIO_TEST");
        }
    }

    #[test]
    fn hostio_log_emit_runs() {
        // Line format is asserted CLI-side (stderr pipes); here the
        // contract is "never traps, null-safe".
        unsafe {
            let level = noctivue_rt_str_from_parts(b"info".as_ptr(), 4);
            let msg = noctivue_rt_str_from_parts(b"unit".as_ptr(), 4);
            noctivue_rt_log_emit(level, msg);
            noctivue_rt_log_emit(std::ptr::null(), std::ptr::null());
        }
    }

    #[test]
    fn hostio_http_register_shutdown_unknown_handles() {
        // No listener can exist (listen is VM-only), so every handle
        // is unknown — register/shutdown must be silent no-ops, never
        // traps (mirrors the interpreter exactly).
        unsafe {
            let m = noctivue_rt_str_from_parts(b"GET".as_ptr(), 3);
            let p = noctivue_rt_str_from_parts(b"/".as_ptr(), 1);
            let h = noctivue_rt_str_from_parts(b"h".as_ptr(), 1);
            noctivue_rt_http_server_register(999, m, p, h);
            noctivue_rt_http_server_shutdown(999);
        }
    }

    #[test]
    fn strlen_round_trip() {
        // Phase 3 FFI round-trip proof: a header pointer wrapping the
        // byte address of a C string returns the correct strlen.
        // Lengths INCLUDE the terminator: `from_parts` copies exactly
        // `len` bytes and never appends a NUL, so the caller's bytes
        // must carry it (Noctivue strings are UTF-8, not necessarily
        // null-terminated — FFI.md §7). Anything else reads past the
        // buffer (flaky by construction, never do it).
        unsafe {
            let c_hello = [b'h', b'e', b'l', b'l', b'o', 0u8];
            let header = noctivue_rt_str_from_parts(c_hello.as_ptr(), 6);
            assert_eq!(noctivue_rt_strlen(header), 5);
            let c_empty = [0u8];
            let empty = noctivue_rt_str_from_parts(c_empty.as_ptr(), 0);
            assert_eq!(noctivue_rt_strlen(empty), 0);
            // Interior NULs stop the scan (C semantics).
            let c_with_nul = [b'a', b'b', b'c', 0u8, b'd', b'e', b'f', 0u8];
            let with_nul = noctivue_rt_str_from_parts(c_with_nul.as_ptr(), 8);
            assert_eq!(noctivue_rt_strlen(with_nul), 3);
        }
    }
}
