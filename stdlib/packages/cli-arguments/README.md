# cli-arguments

Declarative command-line parsing for Noctivue programs: a schema of
`ArgSpec`s in, a structured `Parsed` result (or a typed `ParseError`) out,
plus deterministic help text.

Status: **0.1.0**. Pure `.nv` with no dependencies beyond the language core
and this package's own internal modules.

## Public API

Import the barrel (`lib/main.nv`); every item below is available flat, and
the module namespaces (`spec`, `parse`, `query`, `help`, `api`) are
re-exported as well.

| Item | Signature | Meaning |
| --- | --- | --- |
| `ArgSpec` | `{ name: String, short: String, long: String, takes_value: Bool, required: Bool }` | One option. `name` is the stable key; `short`/`long` are the spellings; an empty `short` means long-only. |
| `Specs` | `{ specs: [ArgSpec] }` | An ordered schema. |
| `specs` | `([ArgSpec]) -> Specs` | Wrap an ordered list. |
| `spec_count` / `find_long` / `find_short` / `find_name` | schema queries | Lookup helpers used by the parser. |
| `Parsed` | `{ flags: [String], values: [[String]], positionals: [String] }` | A successful parse. `values` entries are `[name, value]` pairs. |
| `ParseError` | `{ kind: String, message: String }` | A rejected line. |
| `parse` | `([String], Specs) -> Result<Parsed, ParseError>` | Parse an argument list against a schema. |
| `flag` | `(Parsed, String) -> Bool` | Was the flag given at least once? |
| `value` | `(Parsed, String) -> Option<String>` | First value for an option. |
| `positional` | `(Parsed, Int) -> Option<String>` | Positional at an index (negative / out of range is `None`). |
| `positional_count` / `flag_count` / `value_count` | `(Parsed) -> Int` | Counts, repeats included. |
| `help_text` | `(Specs) -> String` | Deterministic option summary. |
| `package_name` / `package_priority` / `capabilities` / `capability_count` | metadata | The contract surface as data. |

## Accepted spellings

- `--name value` and `--name=value` for long options;
- `-n value`, `-n=value` and `-nVALUE` for short options;
- `--name` for flags (options with `takes_value: false`);
- `--` ends option parsing: everything after it is positional;
- a lone `-` is positional;
- everything else is positional, in order.

Short options are not clustered: `-abc` is read as short option `a` with
attached value `bc`, not as three flags.

## Errors

`parse` stops at the first problem. `kind` is one of:

| kind | When |
| --- | --- |
| `unknown-argument` | `--nope` / `-z` does not match any spec. |
| `missing-value` | A value option is last on the line. |
| `unexpected-value` | A flag was given an inline value (`--verbose=yes`). |
| `missing-required` | A required spec never appeared (checked last). |

The message names the offending spelling, e.g.
``option `--name` requires a value``.

## Move semantics

`Specs`, `Parsed` and the argument lists contain lists, and list-containing
values are moved by a call in this language. A `Parsed` value is therefore
consumed by each query; re-parse (cheap and pure) or rebuild when several
queries are needed. The example re-parses per line on purpose.

## Example

Run from the package root:

    noct run examples/minimal.nv

Output:

    verbose: true
    output:  build/app
    input:   src/main.nv
    rejected: unknown option `--nope`
    Usage: program [options]

    Options:
      -v, --verbose
      -o, --output <value>

## Tests

    noct test

The suite covers every accepted spelling, repeats, the `--` terminator, the
lone `-` positional, all four error kinds with exact messages, absent-option
queries, out-of-range positionals, exact help text and the barrel surface.

## Language notes

- `list_append_builtin` is the language's list-growth primitive (interpreter
  and type checker; see `docs/LANGUAGE_DISCOVERED_LIMITATIONS.md`).
- String helpers count characters, never bytes, so a non-ASCII argument can
  never index past the end of the string.
- Struct literals are bound before being passed to a function, per the
  language rule that a struct literal cannot nest inside a call argument.
