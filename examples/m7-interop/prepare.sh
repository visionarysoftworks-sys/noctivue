#!/usr/bin/env sh
set -eu

root=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
host=$(rustc -vV | sed -n 's/^host: //p')

case "$host" in
    x86_64-unknown-linux-gnu)
        artifact="$root/deps/cverify/lib/verify-linux.o"
        ;;
    *)
        printf 'unsupported rustc host for this example: %s\n' "$host" >&2
        exit 1
        ;;
esac

mkdir -p "$root/deps/cverify/lib"
mkdir -p "$root/.noct"
rustc --crate-type=lib --emit=obj --target "$host" \
    "$root/deps/cverify/verify.rs" -o "$artifact"
wasm-tools parse "$root/deps/math/component.wat" \
    -o "$root/deps/math/component.wasm"
