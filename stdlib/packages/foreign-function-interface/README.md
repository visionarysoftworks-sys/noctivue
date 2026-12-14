# foreign-function-interface

Declarative FFI descriptors: C types, `extern fn` declarations, safe pointer
wrappers and ownership-on-return rules.

Priority: **P0 - Launch critical**. Domain: Operating Systems, Processes & FFI.

**This package never calls native code.** It validates and describes
declarations; real invocation belongs to a runtime adapter.

## Model

    CType      = CInt | CLong | CPointer | CString | CStruct
    ExternDecl { name: String, args: [CType], result: CType }
    SafePointer { address: Int, valid: Bool }
    Ownership  = CallerOwned | CalleeOwned

`CType` variants carry a `C` prefix because bare `Int`/`String` would read as
the language's own types; they map to C `int`, `long`, pointer, `char *` and
opaque `struct`.

## API

`lib/types.nv`:

- `CType`, `describe_ctype`, `is_pointer`, `is_address`, `equals_ctype`

`lib/ownership.nv`:

- `Ownership`, `describe_ownership`, `is_caller_owned`, `is_callee_owned`,
  `equals_ownership`

`lib/pointer.nv`:

- `SafePointer`, `null_pointer`, `from_address`, `checked_pointer`
- `is_null`, `is_dangling`, `invalidate`
- `require_pointer` - `Result<Int, String>`, the null-check gate
- `describe`, `equal_pointer`

`lib/declaration.nv`:

- `ExternDecl`, `new_decl`, `arity`, `max_arity`
- `is_valid_name`, `validate_decl` (rejects empty/bad names and arity > 16)
- `describe_decl`

## Rules

- Address `0` is null and never valid; a negative address is invalid too.
- `require_pointer` refuses an invalid wrapper with an explicit `Err` - an
  invalid handle is never silently passed as an address.
- `validate_decl` checks shape only: name characters and argument count. It
  does not resolve symbols or check ABI compatibility.
- Call convention and ABI layout are adapter concerns and are deliberately
  not modeled here.

## Dependencies

None beyond the language core.

## Tests

    noct test

Test files: `tests/types_test.nv`, `tests/pointer_test.nv`,
`tests/declaration_test.nv`, `tests/barrel_test.nv`.

## Example

    noct run examples/minimal.nv
