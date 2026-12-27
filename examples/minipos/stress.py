"""Worst-case stress test for minipos. Run next to pos.db, server running, same POS_KEY.
Usage: python stress.py [light|heavy]     (stdlib only)"""
import json, os, socket, sqlite3, sys, time, urllib.request, urllib.error
from concurrent.futures import ThreadPoolExecutor

HOST, PORT = "127.0.0.1", 8080
KEY = os.environ.get("POS_KEY", "")
HEAVY = len(sys.argv) > 1 and sys.argv[1] == "heavy"
THREADS = 100 if HEAVY else 40
SALES = 3000 if HEAVY else 600
FLOOD = 20000 if HEAVY else 3000
bad = 0

def call(path, data=None, raw=None, timeout=60):
    body = raw if raw is not None else (None if data is None else json.dumps({"key": KEY, **data}))
    req = urllib.request.Request(f"http://{HOST}:{PORT}{path}", data=None if body is None else body.encode("utf-8", "replace"))
    try:
        with urllib.request.urlopen(req, timeout=timeout) as r:
            return r.status, r.read().decode()
    except urllib.error.HTTPError as e:
        return e.code, e.read().decode()
    except Exception as e:
        return 0, repr(e)

def check(name, ok, detail=""):
    global bad
    bad += not ok
    print(("PASS " if ok else "FAIL ") + name + ("" if ok else "  " + str(detail)))

def alive():
    return call("/health", timeout=10)[0] == 200

tag = str(time.time_ns())
check("server up", alive())

print("\n[1] Oversell race: %d buyers fight for 500 units" % SALES)
s, b = call("/products/add", {"name": "Race " + tag, "price": 1000, "stock": 500})
pid = json.loads(b)["rows"][0][0]
t0 = time.time()
with ThreadPoolExecutor(THREADS) as p:
    codes = list(p.map(lambda _: call("/sales", {"items": [{"product_id": pid, "qty": 1}], "paid": 1000})[0], range(SALES)))
ok, rej = codes.count(201), codes.count(409)
print(f"   {ok} sold, {rej} rejected, {len(codes)-ok-rej} other, {time.time()-t0:.1f}s")
check("sold exactly 500", ok == 500, codes.count(0))
check("no unexpected codes", ok + rej == SALES, {c: codes.count(c) for c in set(codes)})
rows = json.loads(call("/products/list", {})[1])["rows"]
check("stock is zero, never negative", next(r[3] for r in rows if r[0] == pid) == 0)

print("\n[2] Hostile input")
big = '{"key":"%s","pad":"%s"}' % (KEY, "A" * (3 * 1024 * 1024))
check("3 MB body refused or handled", call("/products/list", raw=big)[0] in (200, 400, 401, 413, 0), call("/products/list", raw=big)[0])
for name, raw in [("empty body", ""), ("garbage", "\x00\x01\xff{{{"), ("deep nesting", "[" * 5000), ("unicode", json.dumps({"key": KEY, "name": "Sükari 🍬 ☃", "price": 5, "stock": 1}))]:
    st = call("/products/add", raw=raw)[0]
    check(name + " -> no 500", st != 500 and st != 0, st)
lines = lambda n: {"items": [{"product_id": pid, "qty": 1}] * n, "paid": 10**9}
check("101-line basket rejected", call("/sales", lines(101))[0] == 400)
for label, d in [("float qty", {"items": [{"product_id": pid, "qty": 1.5}], "paid": 99}), ("string qty", {"items": [{"product_id": pid, "qty": "1"}], "paid": 99}),
                 ("huge paid", {"items": [{"product_id": pid, "qty": 1}], "paid": 9e30}), ("missing paid", {"items": [{"product_id": pid, "qty": 1}]})]:
    st = call("/sales", d)[0]
    check(label + " -> clean 4xx", 400 <= st < 500, st)
check("still alive", alive())

print("\n[3] Dead connections (slow clients)")
socks = []
for i in range(200 if HEAVY else 100):
    try:
        s = socket.create_connection((HOST, PORT), timeout=5)
        if i % 2: s.sendall(b"POST /sales HTTP/1.1\r\nContent-Length: 5000\r\n\r\n{")
        socks.append(s)
    except Exception:
        break
print(f"   holding {len(socks)} half-open connections")
t0 = time.time(); st = call("/health", timeout=30)[0]
check("health works while they idle", st == 200, f"{st} after {time.time()-t0:.1f}s")
for s in socks: s.close()
check("recovers after they drop", alive())

print("\n[4] Flood: %d requests" % FLOOD)
lat = []
def hit(_):
    t = time.time(); r = call("/health", timeout=30)[0]; lat.append(time.time() - t); return r
t0 = time.time()
with ThreadPoolExecutor(THREADS) as p:
    res = list(p.map(hit, range(FLOOD)))
lat.sort()
print(f"   {FLOOD/(time.time()-t0):.0f} req/s, p50 {lat[len(lat)//2]*1000:.0f} ms, p99 {lat[int(len(lat)*.99)]*1000:.0f} ms")
check("no failed requests", res.count(200) == FLOOD, {c: res.count(c) for c in set(res)})
print("   >> Now look at the server's memory in Task Manager and note it.")

print("\n[5] Database audit (reads pos.db directly)")
if os.path.exists("pos.db"):
    db = sqlite3.connect("pos.db")
    check("integrity_check ok", db.execute("PRAGMA integrity_check").fetchone()[0] == "ok")
    neg = db.execute("SELECT count(*) FROM products WHERE stock < 0").fetchone()[0]
    check("no negative stock", neg == 0, neg)
    orphan = db.execute("SELECT count(*) FROM sales s WHERE total != coalesce((SELECT sum(qty*unit_price) FROM sale_lines WHERE sale_id=s.id),-1)").fetchone()[0]
    check("every sale total matches its lines", orphan == 0, orphan)
    short = db.execute("SELECT count(*) FROM sales WHERE paid < total").fetchone()[0]
    check("no underpaid sales", short == 0, short)
else:
    print("   pos.db not found here; run this from the server's folder")
print("\nFAILURES:", bad); sys.exit(1 if bad else 0)
