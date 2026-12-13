# resource-budgets

Enforce memory, CPU-time, task, recursion and payload budgets per scope.

Priority: **P0 - Launch critical**. Domain: The Noctivue Edge.

A `Budget` is the remaining allowance for three resources - `memory`, `time`
and `handles` - as plain value data. Every operation returns a fresh budget;
nothing here reads a clock, allocates, or keeps global state. The three-field
shape is the contract, so the original grant is not retained: `release` grows
an allowance back, and `reserve` is the explicit overdraft that makes
`exceeded` observable.

## API

### `budget`

| Item | Signature | Notes |
|---|---|---|
| `Budget` | `struct { memory, time, handles: Int }` | Remaining allowance. |
| `budget` | `(Int, Int, Int) -> Result<Budget, String>` | Validates all three are non-negative. |
| `is_valid` | `(Budget) -> Bool` | False after an overdraft. |
| `consume` | `(Budget, String, Int) -> Result<Budget, String>` | Checked spend; never goes below zero. |
| `release` | `(Budget, String, Int) -> Result<Budget, String>` | Returns allowance; range-checked addition. |
| `reserve` | `(Budget, String, Int) -> Result<Budget, String>` | Allows an overdraft (negative field). |
| `try_reserve` | `(Budget, String, Int) -> Result<Budget, String>` | Checked pre-flight form of `consume`. |
| `remaining` | `(Budget, String) -> Int` | Field value; `0` for an unknown resource. |
| `exceeded` | `(Budget, String) -> Bool` | True when the field is negative (or unknown). |
| `snapshot` | `(Budget) -> String` | `Budget(memory=100, time=50, handles=2)`. |
| `is_resource` / `amount_of` / `with_amount` | helpers | Resource-name validation and field access. |

### `scope`

| Item | Signature | Notes |
|---|---|---|
| `BudgetScope` | `struct { parent: Budget, child: Budget }` | The documented **value pair**. |
| `with_budget` | `(Budget, Budget) -> Result<BudgetScope, String>` | Deducts the child allowance from the parent. |
| `parent_of` / `child_of` | `(BudgetScope) -> Budget` | Pair accessors. |
| `describe_pair` | `(BudgetScope) -> String` | Deterministic rendering. |

## Example

```nv
import budget

fn main():
    match budget::budget(64, 100, 4):
        Ok(pool):
            match budget::consume(pool, "memory", 16):
                Ok(spent):
                    println(budget::snapshot(spent))   // Budget(memory=48, ...)
                Err(e):
                    println("spend failed: {e}")
        Err(e):
            println("invalid budget: {e}")
```

Run the shipped example from the package root:

```text
noct run examples/minimal.nv
```

## Design notes

- **Three fields, remaining semantics.** The contract fixes
  `Budget { memory, time, handles }`; each field is what is *left*, so
  `remaining` is a field read and `consume` is a checked subtraction.
- **Overrun is data.** `consume`/`try_reserve` reject an overrun; `reserve`
  records it as a negative field so `exceeded` can report it after the fact.
- **No hidden grant.** Since the original allowance is not stored, `release`
  is not capped at it. A scope that needs the cap keeps the grant and uses
  `with_budget`.
- **Value pairs.** `with_budget` returns both halves instead of mutating a
  parent, matching the language's value semantics.

## Tests

```text
noct test
```

## Dependencies

None.
