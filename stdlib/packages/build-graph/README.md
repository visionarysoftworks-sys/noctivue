# build-graph

A dependency graph as a value: nodes, directed edges, neighbour queries,
deterministic build order, cycle detection and stable text rendering.

Status: **0.1.0**. Pure `.nv` with no dependencies beyond the language core
and this package's own internal modules.

## Model

`BuildGraph { nodes: [String], edges: [[String]] }` keeps two ordered
lists. An edge is a `[from, to]` pair meaning **`from` depends on `to`**.
Insertion order is preserved everywhere, so every operation is
deterministic.

Edits are checked:

- `add_node` rejects an empty or duplicate name;
- `add_edge` rejects a self-edge and an unknown endpoint, naming the node;
- a duplicate edge is a no-op.

`BuildGraph` contains lists, and list-containing values are moved by a call
in this language; `copy_graph` rebuilds a fresh value when one must be used
twice. Threading the returned graph forward is the intended style.

## Public API

Import the barrel (`lib/main.nv`); items are also available under the
`model`, `query`, `order`, `render` and `api` namespaces.

| Item | Signature | Meaning |
| --- | --- | --- |
| `BuildGraph` | `{ nodes: [String], edges: [[String]] }` | The graph value. |
| `empty_graph` / `copy_graph` | `() -> BuildGraph` / `(BuildGraph) -> BuildGraph` | Fresh values. |
| `add_node` | `(BuildGraph, String) -> Result<BuildGraph, String>` | Add a unique, non-empty node. |
| `add_edge` | `(BuildGraph, String, String) -> Result<BuildGraph, String>` | Add `from -> to`; rejects self-edges and unknown nodes. |
| `node_count` / `edge_count` | `(BuildGraph) -> Int` | Sizes. |
| `has_node` / `has_edge` / `node_index` | membership and index queries | Structural lookups. |
| `dependencies` | `(BuildGraph, String) -> [String]` | Outgoing neighbours (what the node needs), insertion order. |
| `dependents` | `(BuildGraph, String) -> [String]` | Incoming neighbours (what needs the node), insertion order. |
| `topological_order` | `(BuildGraph) -> Result<[String], String>` | Dependencies-first build order; the error names a node on a cycle. |
| `detect_cycles` | `(BuildGraph) -> [String]` | Every node that lies on a cycle, in node order. |
| `render` | `(BuildGraph) -> String` | Stable line-oriented text. |
| metadata | `package_name`, `package_priority`, `capabilities`, `capability_count` | The contract surface as data. |

## Ordering

`topological_order` is Kahn's algorithm in build order: a node's count is
its number of dependencies, ready nodes are emitted earliest-insertion
first, and emitting a node releases its dependents. The result depends only
on node insertion order.

On a cycle the error is `cycle detected involving node \`x\`` where `x` is
actually on the cycle. `detect_cycles` returns all cycle members, so an
empty list means "acyclic".

## Rendering

```text
BuildGraph(3 nodes, 2 edges)
  node: app
  node: lib
  node: core
  edge: app -> lib
  edge: lib -> core
```

## Example

Run from the package root:

    noct run examples/minimal.nv

Output:

    BuildGraph(3 nodes, 3 edges)
      node: app
      node: lib
      node: core
      edge: app -> lib
      edge: lib -> core
      edge: app -> core
    app depends on: lib core
    build order: core lib app
    rejected: cycle detected involving node `a`
    cycle members: 2

## Tests

    noct test

The suite covers node/edge validation and exact error messages, duplicate
edges, membership and indexing, both neighbour directions with ordering,
empty and independent-node ordering, cycle errors that name a member,
`detect_cycles` for 2- and 3-cycles, exact rendering, and the barrel
surface.

## Language notes

- `list_append_builtin` is the language's list-growth primitive
  (interpreter and type checker; see `docs/LANGUAGE_DISCOVERED_LIMITATIONS.md`).
- Nested list indexing (`graph.edges[i][1]`) and list element assignment
  (`count[i] = count[i] - 1`) are used instead of maps or sets, which the
  language core does not provide.
- A graph is a value, never a global: two graphs never influence each other
  and tests need no reset.
