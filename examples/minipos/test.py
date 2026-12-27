"""Smoke test. Start the server first, with the same POS_KEY. Stdlib only."""
import json, os, sys, time, urllib.request, urllib.error
from concurrent.futures import ThreadPoolExecutor

BASE = "http://127.0.0.1:8090"
KEY = os.environ.get("POS_KEY", "")
failures = 0

def call(path, data=None, raw=None):
    body = raw if raw is not None else (None if data is None else json.dumps({"key": KEY, **data}))
    req = urllib.request.Request(BASE + path, data=None if body is None else body.encode())
    try:
        with urllib.request.urlopen(req, timeout=30) as r:
            return r.status, r.read().decode()
    except urllib.error.HTTPError as e:
        return e.code, e.read().decode()

def check(name, got, want):
    global failures
    ok = got == want
    failures += not ok
    print(("PASS " if ok else "FAIL ") + name + ("" if ok else f": got {got}, want {want}"))

def product(name, stock, price=1000):
    status, body = call("/products/add", {"name": name, "price": price, "stock": stock})
    check("add " + name, status, 201)
    return json.loads(body)["rows"][0][0]

def stock_of(pid):
    rows = json.loads(call("/products/list", {})[1])["rows"]
    return next(r[3] for r in rows if r[0] == pid)

def sale(pid, qty, paid):
    return call("/sales", {"items": [{"product_id": pid, "qty": qty}], "paid": paid})

tag = str(time.time_ns())
check("health", call("/health")[0], 200)
check("wrong key", call("/products/list", raw='{"key":"nope"}')[0], 401)
check("not json", call("/products/list", raw="hello")[0], 401)
a = product("Sugar " + tag, 10, 4500)
b = product("Salt " + tag, 1, 1000)
check("duplicate name", call("/products/add", {"name": "Sugar " + tag, "price": 1, "stock": 1})[0], 409)
check("fractional price", call("/products/add", {"name": "X" + tag, "price": 1.5, "stock": 1})[0], 409)
check("quote in name", call("/products/add", {"name": "O'Brien \"x\"); DROP TABLE products;-- " + tag, "price": 5, "stock": 1})[0], 201)
status, body = sale(a, 2, 10000)
check("sale", status, 201)
check("total and change", json.loads(body)["rows"][0][1:], [9000, 10000, 1000])
check("stock reduced", stock_of(a), 8)
check("underpaid", sale(a, 2, 100)[0], 409)
check("oversell", sale(b, 2, 9999)[0], 409)
check("unknown product", sale(999999999, 1, 9999)[0], 409)
check("negative qty", sale(a, -5, 9999)[0], 409)
check("empty sale", call("/sales", {"items": [], "paid": 0})[0], 400)
check("mixed basket fails", call("/sales", {"items": [{"product_id": a, "qty": 1}, {"product_id": b, "qty": 5}], "paid": 99999})[0], 409)
check("rollback kept stock", (stock_of(a), stock_of(b)), (8, 1))

c = product("Race " + tag, 10)
with ThreadPoolExecutor(20) as pool:
    codes = list(pool.map(lambda _: sale(c, 1, 1000)[0], range(30)))
check("concurrent: sold exactly 10", (codes.count(201), codes.count(409), stock_of(c)), (10, 20, 0))
check("report", call("/report/today", {})[0], 200)

def call_h(path, data=None, raw=None):
    body = raw if raw is not None else json.dumps({"key": KEY, **(data or {})})
    req = urllib.request.Request(BASE + path, data=body.encode())
    try:
        with urllib.request.urlopen(req, timeout=30) as r:
            return r.status, dict(r.headers), r.read().decode()
    except urllib.error.HTTPError as e:
        return e.code, dict(e.headers), e.read().decode()

call("/products/add", {"name": "=SUM(A1) Tea, \"large\" " + tag, "price": 700, "stock": 3})
st, h, txt = call_h("/products/export")
check("export products 200", st, 200)
check("export is csv download", ("text/csv" in h.get("Content-Type", ""), "products.csv" in h.get("Content-Disposition", "")), (True, True))
check("csv header row", txt.startswith("id,name,price,stock\r\n"), True)
check("formula defused and quoted", "\"'=SUM(A1) Tea, \"\"large\"\" " + tag + "\"" in txt, True)
check("export needs key", call_h("/products/export", raw='{"key":"nope"}')[0], 401)
st, h, txt = call_h("/report/export")
check("sales export 200 + header", (st, txt.startswith("sale_id,total,paid,change,time_eat\r\n")), (200, True))
print("FAILURES:", failures)
sys.exit(1 if failures else 0)
