#!/usr/bin/env python3
"""Build smoke.nv with --runtime=noctivue, then check output, replay and stats.

  python smoke.py --noct path/to/noct
Add --runner wine to run the .exe through Wine.
"""
import argparse, json, os, shutil, subprocess, sys, tempfile
from pathlib import Path

HERE = Path(__file__).resolve().parent
EXPECTED = ("list:4:4;float:0.30000000000000004;neg:-3;text:é λ;wrote;"
            "ok:héllo;err;env:yes;time:true;")

parser = argparse.ArgumentParser()
parser.add_argument("--noct", default="noct")
parser.add_argument("--runner", default="")
args = parser.parse_args()
noct = shutil.which(args.noct) or str(Path(args.noct).resolve())
failures = 0


def check(name, ok, detail=""):
    global failures
    failures += not ok
    print(("PASS " if ok else "FAIL ") + name + ("" if ok else f": {detail}"))


with tempfile.TemporaryDirectory() as temp:
    work = Path(temp)
    shutil.copy(HERE / "smoke.nv", work)
    env = dict(os.environ, NOCT_RUNTIME_DIR=str(HERE.parent / "prebuilt"))
    for key in ("NOCT_RECORD", "NOCT_REPLAY", "NOCT_STATS"):
        env.pop(key, None)
    subprocess.run([noct, "build", "smoke.nv", "--windows", "--runtime=noctivue",
                    "-o", "smoke.exe"], cwd=work, env=env, check=True)
    command = args.runner.split() + [str(work / "smoke.exe")]

    def run(**extra):
        r = subprocess.run(command, cwd=work, env=dict(env, **extra),
                           capture_output=True, timeout=120)
        return r.returncode, r.stdout.decode("utf-8", "replace"), r.stderr.decode("utf-8", "replace")

    code, out, err = run()
    check("output", code == 0 and out == EXPECTED, (code, out, err))
    code, recorded, err = run(NOCT_RECORD="run.nvlog")
    check("record", code == 0 and recorded == EXPECTED, (code, err))
    (work / "smoke.txt").unlink()
    code, out, err = run(NOCT_REPLAY="run.nvlog")
    check("replay", code == 0 and out == recorded, (code, out, err))
    check("replay did not write files", not (work / "smoke.txt").exists())
    data = bytearray((work / "run.nvlog").read_bytes())
    data[len(data) // 2] ^= 1
    (work / "bad.nvlog").write_bytes(data)
    code, _, err = run(NOCT_REPLAY="bad.nvlog")
    check("damaged log rejected", code == 3, (code, err))
    code, _, err = run(NOCT_STATS="1")
    try:
        ok = json.loads(err.strip().splitlines()[-1])["appends"] == 1
    except (ValueError, IndexError, KeyError):
        ok = False
    check("statistics", code == 0 and ok, err)

sys.exit(1 if failures else 0)
