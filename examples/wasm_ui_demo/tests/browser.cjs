const assert = require("node:assert/strict");
const fs = require("node:fs");
const http = require("node:http");
const path = require("node:path");
const { chromium } = require("playwright");

async function main() {
  const wasmPath = process.argv[2];
  assert.ok(wasmPath, "provide the compiled dashboard.wasm path");
  const wasm = fs.readFileSync(path.resolve(wasmPath));
  const html = fs.readFileSync(path.join(__dirname, "..", "index.html"));
  const server = http.createServer((request, response) => {
    if (request.url === "/dashboard.wasm") {
      response.writeHead(200, { "content-type": "application/wasm" });
      response.end(wasm);
    } else if (request.url === "/" || request.url === "/index.html") {
      response.writeHead(200, { "content-type": "text/html; charset=utf-8" });
      response.end(html);
    } else {
      response.writeHead(404);
      response.end();
    }
  });
  await new Promise((resolve) => server.listen(0, "127.0.0.1", resolve));

  let browser;
  try {
    browser = await chromium.launch({ headless: true });
    const page = await browser.newPage();
    const pageErrors = [];
    page.on("pageerror", (error) => pageErrors.push(error.message));
    const address = server.address();
    await page.goto(`http://127.0.0.1:${address.port}/`);
    await page.waitForFunction(() => document.documentElement.dataset.ready);
    assert.equal(await page.locator("h1").textContent(), "Northstar Analytics");
    assert.equal(await page.locator("#revenue").textContent(), "$128,430");
    assert.equal(await page.locator("#active-users").textContent(), "8,294");
    assert.equal(await page.locator("#conversion").textContent(), "4.82%");
    assert.equal(await page.locator("#orders").textContent(), "1,392");
    assert.equal(await page.locator("#service-status").textContent(), "All systems operational");
    assert.equal(await page.locator("#wasm-status").textContent(), "WASM module ready");
    await page.getByRole("button", { name: "Refresh snapshot" }).click();
    assert.equal(await page.locator("#wasm-status").textContent(), "WASM module ready · 1 refreshes");
    assert.deepEqual(pageErrors, []);
  } finally {
    if (browser) await browser.close();
    await new Promise((resolve, reject) => server.close((error) => error ? reject(error) : resolve()));
  }
}

main().catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
