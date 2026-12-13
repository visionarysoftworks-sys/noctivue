# atomic-file

Safe temporary-file and atomic-replacement patterns for file writes.

Status: **0.1.0**. Pure `.nv` planning plus an explicit, capability-checked
host boundary. No dependencies beyond the language core.

This runtime exposes text file reads/writes (`fs_read_text`,
`fs_write_text`, `fs_exists`, directory listing and mtime) but **no atomic
rename, file removal, or directory sync**. The package therefore plans
fully, validates fully, and reports the missing host capability instead of
overwriting a target non-atomically.

## Public API

Import the barrel (`lib/main.nv`). The namespaces `error`, `plan`, `host`
and `api` are re-exported too.

| Item | Signature | Meaning |
| --- | --- | --- |
| `Plan` | `{ temp: String, target: String, bytes: [Int] }` | A staged replacement. |
| `write_plan` | `(String, [Int]) -> Plan` | Default temp suffix (`.tmp`). |
| `write_plan_with` | `(String, [Int], String) -> Plan` | Tagged temp suffix. |
| `temp_path` | `(String) -> String` | `target + ".tmp"`. |
| `temp_path_with` | `(String, String) -> String` | `target + "." + tag + ".tmp"`. |
| `validate_plan` | `(Plan) -> Result<Plan, AtomicError>` | Check target, temp and byte range. |
| `plan_target` / `plan_temp` / `plan_bytes` / `plan_byte_count` | accessors | Read a plan. |
| `describe_plan` | `(Plan) -> String` | One-line summary (payload not dumped). |
| `replace` | `(Plan) -> Result<String, String>` | Host write; capability-checked. |
| `sync_parent_dir` | `(String) -> Result<String, String>` | Durability step; capability-checked. |
| `cleanup_on_error` | `(Plan, AtomicError) -> Option<String>` | Pure cleanup decision. |
| `available_builtins` / `required_builtins` / `missing_builtins` | `() -> [String]` | Declared host facts. |
| `can_replace` / `can_sync_parent_dir` / `can_cleanup` | `() -> Bool` | Convenience predicates. |
| `AtomicError` | `{ stage: String, message: String }` | Structured failure. |
| `atomic_error` / `error_stage` / `error_message` / `error_describe` / `error_is_capability` | error API | Build and read it. |
| `stage_plan` / `stage_validate` / `stage_replace` / `stage_sync` / `stage_cleanup` | `() -> String` | Stage names. |
| `package_name` / `package_priority` / `capabilities` / `capability_count` | metadata | The contract surface as data. |

## Plan semantics

`Plan.temp` is a sibling of `Plan.target` so a rename stays on one
filesystem. `Plan.bytes` is the payload, each element a byte value
`0..=255`.

`validate_plan` rejects:

- an empty target;
- a target containing an ASCII control character;
- a target ending in `/` or `\` (it names a file, not a directory);
- an empty or control-containing temporary path;
- a temporary path equal to the target;
- any byte outside `0..=255`.

On success it returns the plan unchanged, so it composes with a host call.

## Host boundary

| Builtin | Present | Needed for |
| --- | --- | --- |
| `fs_read_text`, `fs_write_text`, `fs_exists`, `fs_list_dir_builtin`, `fs_modified_millis_builtin` | yes | text IO |
| `fs_rename` | **no** | atomic replace |
| `fs_remove_file` | **no** | cleanup |
| `fs_sync_dir` | **no** | durable parent directory |

`replace` validates the plan, then returns:

```
atomic_file.replace: capability unavailable: the runtime exposes no
atomic rename builtin (fs_rename); refusing to overwrite <target>
non-atomically
```

`sync_parent_dir` returns the analogous error. `cleanup_on_error` returns
`Some(temp)` for a replace/sync failure (the temporary file may exist) and
`None` for a plan/validation failure (it was never created). The decision
is pure and testable; actually removing the file needs a remove builtin
that this runtime lacks.

When the runtime grows those builtins, `lib/host.nv` is where the real
calls belong; the plan and error types do not change.

## Usage

```noctivue
import atomic_file

fn main():
    let candidate = atomic_file::write_plan("out.txt", [104, 105])
    match atomic_file::validate_plan(candidate):
        Ok(checked):
            let target = checked.target
            println("ready for {target}")
        Err(e):
            let why = atomic_file::error_describe(e)
            println("bad plan: {why}")
```

See `examples/minimal.nv`:

    noct run examples/minimal.nv

## Tests

    noct test

Four suites cover error construction, plan naming/validation (including
every rejection rule), the host capability boundary and cleanup decision,
and the barrel surface.

## Limitations

- No atomic replace, file removal, or directory sync exists in this
  runtime; the package reports that rather than degrading silently.
- `temp_path` is deterministic, not unique. Use `temp_path_with` with a
  caller-chosen unique tag when two writers may share a target.
- `Plan.bytes` is `[Int]`; the runtime has no binary file write builtin to
  hand it to yet.
