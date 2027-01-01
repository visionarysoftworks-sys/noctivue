#!/usr/bin/env python3
"""Build runtime objects from src/ and glue/.

Needs: a noct built from this repository, llvm-objcopy, llvm-dlltool, and
llvm-mc or clang. Override the compiler with --noct PATH.
"""
import argparse
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

HERE = Path(__file__).resolve().parent
TARGET = "x86_64-pc-windows-msvc"


def tool(name):
    path = shutil.which(name)
    if not path:
        sys.exit(f"missing tool: {name} (install LLVM and put it on PATH)")
    return path


def run(*args, **kwargs):
    subprocess.run([str(a) for a in args], check=True, **kwargs)


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument("--noct", default=shutil.which("noct") or "noct")
    parser.add_argument("--output-dir", type=Path, default=HERE / "build")
    args = parser.parse_args()
    noct = args.noct
    noct = shutil.which(noct) or str(Path(noct).resolve())
    out = args.output_dir.resolve()
    if out == (HERE / "prebuilt").resolve():
        parser.error("--output-dir cannot be prebuilt; existing artifacts are kept untouched")
    out.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory() as temp:
        temp = Path(temp)
        source = temp / "runtime.nv"
        source.write_bytes(b"".join(p.read_bytes() for p in sorted((HERE / "src").glob("*.nv"))))
        run(noct, "build", "runtime.nv", "--runtime=noctivue",
            f"--emit-object={temp / 'raw.obj'}", "--target", TARGET, cwd=temp)
        # The compiler requires a `main`; rename it so programs keep theirs.
        run(tool("llvm-objcopy"), "--redefine-sym", "noctivue_main=nvrt_unused_main",
            temp / "raw.obj", out / "runtime.obj")
    glue = HERE / "glue" / "glue.s"
    if shutil.which("llvm-mc"):
        run(tool("llvm-mc"), "-filetype=obj", f"-triple={TARGET}", glue, "-o", out / "glue.obj")
    else:
        run(tool("clang"), "-c", f"--target={TARGET}", glue, "-o", out / "glue.obj")
    run(tool("llvm-dlltool"), "-m", "i386:x86-64", "-d", HERE / "glue" / "kernel32.def",
        "-l", out / "kernel32.lib")
    print(f"built {out}")


if __name__ == "__main__":
    main()
