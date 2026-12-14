# xml

A standalone non-validating XML parser and renderer over a typed element
tree: elements with attributes, comments, processing instructions, CDATA,
the five predefined entities, offset-bearing errors, tree accessors and a
projection onto the shared `data_model::Value` tree - written in pure
Noctivue.

Priority: **P2**. Domain: Serialization, Schemas & Data Formats.
Placement: official library package (registry).

## API

Import the barrel with `import main` (or a module directly: `parser`,
`node`, `render`, `error`, `value_bridge`).

### `Node` - the tree

```nv
struct Node:
    name: String
    attributes: [[String]]   // ordered [name, value] pairs
    children: [Node]
    text: String             // character data directly inside this element

struct Document:
    root: Node
```

The language has no map type, so attributes are an ordered list of
two-element string lists and lookup is a linear scan. A `Node` contains
lists, so it is move-only: every accessor consumes the node it reads.
Re-parse when you need the same tree twice.

Mixed content (text interleaved with child elements) is **flattened**: all
direct character data lands in `text` and children keep their order among
themselves. A rendered document therefore emits the element text before its
children.

### Parsing

| Function | Signature |
| --- | --- |
| `parse` | `fn parse(text: String) -> Result<Document, XmlError>` |
| `xml_error` | `fn xml_error(offset: Int, message: String) -> XmlError` |
| `describe` | `fn describe(error: XmlError) -> String` |

`XmlError` is `struct XmlError { offset: Int, message: String }`; `offset`
is a **0-based character offset** into the input (`text[i]` indexes chars).

Supported:

- elements, nested to any depth, attributes quoted with `"` or `'`;
- self-closing elements (`<a/>`);
- comments and processing instructions, skipped between markup;
- CDATA sections: literal text, appended with **no** entity decoding;
- the five predefined entities in text and attribute values: `&amp;`
  `&lt;` `&gt;` `&quot;` `&apos;`.

Rejected with an offset:

- unknown entities and numeric character references (`&#...;`) - the
  language cannot build a `Char` from a code point above ASCII, so partial
  support would lie;
- `<!DOCTYPE ...>`;
- mismatched tags (the error names both: ``mismatched closing tag:
  expected `</a>`, found `</b>` ``), unclosed elements, unterminated
  comments / CDATA / instructions / attribute values;
- duplicate attributes, unquoted attribute values, trailing content after
  the root, and text without a root element.

`describe` renders `XML error at offset <n>: <message>`.

### Tree accessors

| Function | Signature | Result |
| --- | --- | --- |
| `make_node` | `fn make_node(name: String) -> Node` | Empty element. |
| `make_element` | `fn make_element(name: String, attributes: [[String]], children: [Node], text: String) -> Node` | From parts. |
| `make_document` | `fn make_document(root: Node) -> Document` | From a root. |
| `root_of` | `fn root_of(value: Document) -> Node` | The root element. |
| `find` | `fn find(value: Node, name: String) -> Option<Node>` | First match in pre-order, the node itself included. |
| `children_named` | `fn children_named(value: Node, name: String) -> [Node]` | Direct children only. |
| `text_of` | `fn text_of(value: Node) -> String` | All character data in the subtree, document order. |
| `attribute` | `fn attribute(value: Node, name: String) -> Option<String>` | First matching attribute pair. |

### Rendering

| Function | Signature |
| --- | --- |
| `render` | `fn render(document: Document) -> String` |
| `render_node` | `fn render_node(value: Node) -> String` |

Text escapes `&`, `<` and `>`; attribute values also escape `"`.
Attributes keep their stored order and use double quotes. An element with
no text and no children renders self-closing (`<a/>`), attributes included.

## Generic value projection

`value_bridge::to_value(node)` maps an element onto `data_model::Value`:

```text
object {
  name:       text,
  attributes: array of [name, value] text arrays,
  children:   array of element objects,
  text:       text
}
```

The projection is one-way on purpose: `Value` is generic, and rebuilding an
element from it would only re-derive what the parser already has.

## Example

A runnable version lives in [`examples/minimal.nv`](examples/minimal.nv):

    noct run examples/minimal.nv

```nv
import error
import node
import parser

match parser::parse("<p id=\"7\">hi</p>"):
    Ok(doc):
        let root = node::root_of(doc)
        match node::attribute(root, "id"):
            Some(id): println("id: " + id)
            None: println("no id")
    Err(e): println("bad xml: " + error::describe(e))
```

Output of the full example:

```text
root: catalog
books: 2
book id: 1
book id: 2
first title: First
rendered: <catalog><book id="1"><title>First</title></book><book id="2"><title>Second</title></book></catalog>
generic kind: object
error: XML error at offset 6: mismatched closing tag: expected `</b>`, found `</a>`
```

## Escaping rules

`render` escapes:

| Context | Input char | Output |
| --- | --- | --- |
| text | `&` | `&amp;` |
| text | `<` | `&lt;` |
| text | `>` | `&gt;` |
| attribute | `&` `<` `>` | same as text |
| attribute | `"` | `&quot;` |

Everything else is emitted unchanged.

## Tests

    noct test

Five suites (`tests/*.nv`): the package contract, parsing (shapes,
attributes, entities, comments, CDATA, every rejection with its offset),
tree accessors, rendering (escaping, quoting, round trips) and the generic
value projection.

## Dependencies

`data_model = 0.0.1` for the generic value projection. Everything else is
the language core.

## Limitations

- **Non-validating.** No DTD or schema checking; `<!DOCTYPE>` is rejected.
- **No numeric character references.** ASCII-only `Char` construction
  makes them impossible to support honestly.
- **Mixed content is flattened** into `text` plus ordered children; exact
  re-serialization of mixed content is not preserved.
- **CDATA is not distinguished** from ordinary text after parsing.
- **Values are move-only.** Every accessor consumes its node.
