# minipos: minimal POS backend in Noctivue

Run from this folder (needs `noct` built from the Noctivue repo):

    Windows:  run.bat          Linux/macOS:  ./run.sh

Edit `POS_KEY` in the script first (12+ characters). Server: port 8080,
database file `pos.db` next to where you run it.

Tests (Python 3, standard library only), server running, same key set:

    python test.py              (31 functional checks)
    python stress.py light      (or heavy)

## Layout

    lib/main.nv      routes, request guard, startup
    lib/config.nv    port, database file, key (read via stdlib env)
    lib/web.nv       replies and error mapping (stdlib http response + string)
    lib/store.nv     schema, JSON-row tables, auth (stdlib sqlite wrapper)
    lib/catalog.nv   products, sales, daily report
    lib/csv_out.nv   CSV downloads using the csv and json packages
    stdlib/          the five stdlib files the app uses (copied from the language repo)
    deps/csv, deps/json   registry packages csv@0.0.1, json@0.0.1 (local path dependencies)

Stdlib files are passed on the command line, libraries first, entry point last:
that is how this build loads them. The packages are used through `import`.

## API (POST with a JSON body, except /health)

The handler only receives the body, so the key travels inside it as "key".

| Route | Body | Result |
| --- | --- | --- |
| GET /health | none | {"status":"ok"} |
| POST /products/add | {"key","name","price","stock"} | 201 + product row |
| POST /products/list | {"key"} | all products |
| POST /products/export | {"key"} | products.csv download |
| POST /sales | {"key","items":[{"product_id","qty"}],"paid"} | 201 + sale_id, total, paid, change |
| POST /report/today | {"key"} | today's count and total (EAT, UTC+3) |
| POST /report/export | {"key"} | sales-today.csv download |

Money is whole shillings. Errors: 400 bad basket or unreadable body, 401 bad key,
409 rejected (duplicate name, oversell, underpaid, unknown product), 500 internal.
Text cells starting with = + - @ are prefixed with ' in CSV so Excel cannot run them.

## Known limits

- Interpreter only: `run-vm` and native `build` do not support the DB/HTTP builtins.
- Listens on all interfaces over plain HTTP: keep it on a trusted LAN. The key is not encryption.
- Memory grows with every request served. Restart the server daily.
- Multi-statement transactions stalled under concurrent requests, hence the trigger design.
- Packages could not be fetched from the registry in my sandbox (TLS), so csv and json are
  vendored from the language repo source. Registry versions were not compared byte for byte.
