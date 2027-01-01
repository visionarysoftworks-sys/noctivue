#!/usr/bin/env python3
"""Compare both runtimes on every .nv file in a folder (run on Windows).

  python compare.py FOLDER --noct path/to/noct
Programs that the default build cannot compile are reported as SKIP.
"""
import argparse, os, shutil, subprocess, sys, tempfile
from pathlib import Path

parser = argparse.ArgumentParser()
parser.add_argument("folder")
parser.add_argument("--noct", default="noct")
args = parser.parse_args()
noct = shutil.which(args.noct) or str(Path(args.noct).resolve())
folder = Path(args.folder).resolve()
env = dict(os.environ, NOCT_RUNTIME_DIR=str(Path(__file__).resolve().parent.parent / "prebuilt"))
tally = {}


def note(result, name):
    tally[result] = tally.get(result, 0) + 1
    if result != "SAME":
        print(result, name)


for source in sorted(folder.glob("*.nv")):
    with tempfile.TemporaryDirectory() as temp:
        results = []
        for runtime in ("rust", "noctivue"):
            exe = Path(temp) / f"{runtime}.exe"
            build = subprocess.run([noct, "build", str(source), f"--runtime={runtime}", "-o", str(exe)],
                                   cwd=folder, env=env, capture_output=True)
            if build.returncode or not exe.exists():
                break
            try:
                r = subprocess.run([str(exe)], cwd=temp, env=env, capture_output=True,
                                   stdin=subprocess.DEVNULL, timeout=60)
                results.append((r.returncode, r.stdout, r.stderr))
            except subprocess.TimeoutExpired:
                results.append("timeout")
        if not results:
            note("SKIP", source.name)
        elif len(results) == 1:
            note("NOCTIVUE-BUILD-FAILED", source.name)
        else:
            note("SAME" if results[0] == results[1] else "DIFF", source.name)

print(tally)
sys.exit(1 if tally.get("DIFF") else 0)
