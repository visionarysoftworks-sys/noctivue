# Examples

The `io` domain uses a flat layout: `buffer.nv`, `reader.nv`, `writer.nv` and
the host stream modules sit at the domain root. Imports resolve relative to the
importing file (then the package `lib/` directory), so a file inside
`examples/` cannot import its parent modules.

The runnable example therefore lives beside the modules:

    noct run example.nv

from `stdlib/io`. It reads a small table with `reader`, formats it with
`writer`, and collects names with `buffer`.
