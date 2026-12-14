# Language audit: what a Noctivue-written runtime needs

Audit date: 2026-12-14. Source of truth is the implementation, not the
specification: lexer, AST, parser, type checker, interpreter, native backend,
and `runtime-native`.

## Method

- Read the token set (`compiler/src/lexer/token.rs`), AST nodes
  (`compiler/src/ast/mod.rs`), the HIR type set (`compiler/src/hir/types.rs`),
  and the parser's type/expression entry points.
- Ran the probes in `trial/probes/` with `noct run` and, where relevant,
  `noct build`.
- Checked the native runtime's exported ABI in `runtime-native/src/lib.rs`.

## What works today

| Area | Status |
| --- | --- |
| `extern "C" fn` declarations | works |
| Calling a foreign function in `unsafe:` | works in **native builds** (`GetStdHandle` returned `1088`) |
| `unsafe:` blocks | works |
| `export extern "C" fn` | parses; export linkage not yet verified |
| `#[repr(C)]` on a struct | works |
| Fixed-width integers (`Int8/16/32`, `UInt/8/16/32`, `Float32`) | work |
| Closures, function values, structs, enums, `match`, `Option`, `Result`, modules, lists, strings, ranges, loops | work |
| `?` error propagation | works |

Proven failure: calling a foreign function through the **interpreter** does not
error - it silently returns `()` (`extern_call.nv` printed `()` before the
native test). That is a correctness gap on its own.

## Missing features, by priority

### P0 - the runtime cannot be written without these

| # | Feature | Why the runtime needs it | Evidence | Where to implement |
| --- | --- | --- | --- | --- |
| 1 | Raw pointer types `*const T`, `*mut T` | Every OS call takes or returns pointers; the runtime is pointer work | `pointer_type.nv`: `expected type, found Star`; `Ty` has no pointer variant | `ast::TypeExpr`, `hir::types::Ty`, parser, typeck, backends |
| 2 | Address-of `&expr` / `&mut expr` | Pass buffers and out-params to Win32 | `pointer_ops.nv`: `unrecognised character '&'`; no `&` token | `lexer/token.rs`, parser unary, AST |
| 3 | Dereference `*expr` | Read/write memory behind a pointer | no unary star in `UnaryOp` | parser unary, AST, typeck, backends |
| 4 | Pointer/integer casts (`as`, or intrinsics) | Turn handles and addresses into values and back | `cast.nv`: `expected expression, found As` | parser cast level, typeck cast rules |
| 5 | Bitwise operators `& \| ^ ~ << >>` | Alignment, flags, masks, headers | no tokens; `BinOp` has no bitwise variants | lexer, AST, typeck, interpreter, backends |
| 6 | `sizeof` / `alignof` (or `Int` intrinsics) | Allocate and walk structs, build headers | zero occurrences in compiler | typeck builtins, backends |
| 7 | Nullable pointer value (`null`, or cast from `0`) | Optional OS handles, empty buffers | no null literal | literal/AST + typeck |
| 8 | Mutable globals (`static`, or usable `const`) | Allocator state, panic hook, cached handles | `const_use.nv`: `unknown identifier 'LIMIT'`; no `Item::Static` | AST, parser, typeck, backends |
| 9 | List append / push | Runtime buffers, string builders, arg lists | `list_push.nv`: `list has no method 'push'` | typeck method table, interp, runtime ABI |
| 10 | Declarative native linking (`#[link(name = "user32")]` or equivalent) | The runtime must bind kernel32, user32, ws2_32... | parser accepts only `#[repr(C)]` | parser attributes, codegen link args, package shims |
| 11 | A written runtime ABI contract | A Noctivue runtime must export the exact `noctivue_rt_*` symbols and memory layouts the backend emits | `runtime-native/src/lib.rs` exports the surface; layouts are implicit | docs + a symbol/layout table checked by a test |

### P1 - needed for a functional, not just compiling, runtime

| # | Feature | Why |
| --- | --- | --- |
| 12 | Fixed-size arrays or byte buffers | Headers, code buffers, stack buffers without heap churn |
| 13 | Pointer arithmetic / slicing | Walk buffers, offset into structs |
| 14 | Calling a `CFunction` value | Callbacks (`WNDPROC`, allocator hooks); the type exists, the call path is unverified |
| 15 | Passing/returning `#[repr(C)]` structs by value | Many Win32 APIs |
| 16 | Unions and packed structs | Some Win32 structs; can be avoided at first |
| 17 | Volatile read/write | Memory-mapped registers; not needed for a first Win32 runtime |
| 18 | Atomics | Thread-safe allocator and lazy init |
| 19 | Numeric casts and `Char` <-> integer | Bytes, code pages, UTF-8/UTF-16 conversion |
| 20 | String <-> bytes conversion | The runtime is where strings are built |
| 21 | Process exit with a code (`main` return is ignored today) | Runtime owns the exit path |
| 22 | Command-line args and environment | Already partly in runtime-native; needs a Noctivue path |
| 23 | Panic hook / abort control | Runtime must report and unwind deliberately |
| 24 | `defer` | Reserved keyword, not implemented; cleanup in the runtime |
| 25 | Generics inference | Runtime code would be monomorphic without it; painful but not blocking |
| 26 | `let` immutability enforcement | The runtime trusts invariants |

### P2 - makes the runtime improvable, not merely possible

| # | Feature |
| --- | --- |
| 27 | Traits and `impl` methods resolving |
| 28 | Type aliases (`type Handle = *mut Unit`) |
| 29 | Struct patterns and destructuring |
| 30 | `match` and `if` as expressions |
| 31 | Tuple field access (`.0`) |
| 32 | Compile-time constants / constant evaluation |
| 33 | Variadic extern declarations |
| 34 | Inline assembly |
| 35 | Documentation generation for the runtime API |

## The runtime architecture this implies

The native build already accepts several files and concatenates them, entry
point last. That makes a Noctivue runtime practical:

```
noct build trial/runtime/*.nv app.nv
```

The runtime sources are compiled into the same object as the app and define
the `noctivue_rt_*` symbols the backend emits. The Rust `runtime-native` crate
then disappears from the link line, and with the link kit (D7) the SDK needs
only the bundled linker and CRT.

Required order:

1. Add the P0 features to the language in Rust (pointer types, `&`, `*`, casts,
   bitwise, `sizeof`/`alignof`, statics, list push, link attributes).
2. Extract and document the runtime ABI: every `noctivue_rt_*` symbol, its
   signature, and the string/list/struct layouts.
3. Write the smallest runtime in Noctivue: allocation, stdout, panic.
4. Link a hello-world plus a list/string program against it and run it with the
   Rust runtime removed.
5. Grow the runtime feature by feature, keeping the Rust implementation as the
   reference until parity.

## Open questions

- Should the runtime be a Noctivue source tree shipped in the SDK, or
  precompiled to a `.nvir`/object at SDK build time?
- Do we keep `runtime-native` as the reference implementation during the
  rewrite, and how do we test the two against each other?
- Which allocator backs the runtime on Windows: `HeapAlloc` or
  `VirtualAlloc`?
