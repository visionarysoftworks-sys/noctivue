const assert = require("node:assert/strict");
const fs = require("node:fs");
const http = require("node:http");
const path = require("node:path");
const { chromium } = require(path.resolve(
  __dirname,
  "..",
  "..",
  "..",
  "wasm_ui_demo",
  "node_modules",
  "playwright",
));

async function main() {
  const wasmPath = process.argv[2];
  assert.ok(wasmPath, "provide the compiled UI-M2 browser module");
  const wasm = fs.readFileSync(path.resolve(wasmPath));
  const webRoot = path.resolve(__dirname, "..");
  const server = http.createServer((request, response) => {
    if (request.url === "/") {
      response.writeHead(200, { "content-type": "text/html; charset=utf-8" });
      response.end(fs.readFileSync(path.join(webRoot, "index.html")));
    } else if (request.url === "/host.mjs") {
      response.writeHead(200, { "content-type": "text/javascript; charset=utf-8" });
      response.end(fs.readFileSync(path.join(webRoot, "host.mjs")));
    } else if (request.url === "/target/ui-m2-browser.wasm") {
      response.writeHead(200, { "content-type": "application/wasm" });
      response.end(wasm);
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

    const heading = page.getByRole("heading", { name: "Noctivue Operations", level: 1 });
    const metrics = page.getByRole("region", { name: "Key metrics" });
    const refresh = page.getByRole("button", { name: "Refresh snapshot" });
    const status = page.getByRole("status");
    await heading.waitFor();
    assert.ok(await metrics.isVisible());
    assert.deepEqual(await page.locator(".metric-card h2").allTextContents(), [
      "Revenue",
      "Active users",
      "Conversion",
      "Orders",
    ]);
    assert.deepEqual(await page.locator(".metric-value").allTextContents(), [
      "$128,430",
      "8,294",
      "4.82%",
      "1,392",
    ]);
    assert.equal(await status.textContent(), "Dashboard ready. Snapshot loaded.");
    await page.keyboard.press("Tab");
    assert.equal(await refresh.evaluate((element) => element === document.activeElement), true);
    await page.keyboard.press("Enter");
    await page.waitForFunction(
      () => document.querySelector("#status").textContent === "Snapshot refreshed 1 time.",
    );
    await page.setViewportSize({ width: 375, height: 812 });
    assert.equal(
      await page.evaluate(() => document.documentElement.scrollWidth <= document.documentElement.clientWidth),
      true,
      "dashboard should fit a mobile viewport without horizontal scrolling",
    );
    assert.deepEqual(pageErrors, []);
  } finally {
    if (browser) await browser.close();
    await new Promise((resolve, reject) =>
      server.close((error) => (error ? reject(error) : resolve())),
    );
  }
}

main().catch((error) => {
  console.error(error);
  process.exitCode = 1;
});
