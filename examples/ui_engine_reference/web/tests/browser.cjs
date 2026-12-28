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
  assert.ok(wasmPath, "provide the compiled UI Engine browser module");
  const wasm = fs.readFileSync(path.resolve(wasmPath));
  const webRoot = path.resolve(__dirname, "..");
  const server = http.createServer((request, response) => {
    if (request.url === "/" || request.url === "/index.html") {
      response.writeHead(200, { "content-type": "text/html; charset=utf-8" });
      response.end(fs.readFileSync(path.join(webRoot, "index.html")));
    } else if (request.url === "/host.mjs") {
      response.writeHead(200, { "content-type": "text/javascript; charset=utf-8" });
      response.end(fs.readFileSync(path.join(webRoot, "host.mjs")));
    } else if (request.url === "/target/ui-engine-reference.wasm") {
      response.writeHead(200, {
        "content-type": "application/wasm",
        "cache-control": "no-store",
      });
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
    await page.getByRole("heading", { name: /Layout & Measure\/Pass Sandbox/ }).waitFor();
    await page.waitForTimeout(500);
    assert.deepEqual(
      pageErrors,
      [],
      `browser startup should not throw: ${await page.locator("body").innerText()}`,
    );
    assert.equal(await page.locator("#statEvents").textContent(), "1");

    assert.equal(await page.locator("#statDensity").textContent(), "3.0x xxhdpi");
    assert.equal(await page.locator(".layout-node").count(), 5);
    assert.equal(await page.locator(".scrollbox-row").count(), 20);
    assert.equal(await page.locator(".swatch").count(), 6);

    await page.locator("#btnTheme").click();
    assert.equal(await page.locator("html").getAttribute("data-theme"), "dark");
    assert.equal(await page.locator("#statTheme").textContent(), "dark");
    await page.locator("#btnPhone").click();
    assert.equal(await page.locator("#statViewport").textContent(), "412 × 915 dp");

    await page.locator("#densitySel").selectOption("2");
    assert.equal(await page.locator("#statDensity").textContent(), "2.0x xhdpi");
    await page.locator("#layoutMode").selectOption("grid");
    assert.equal(await page.locator("#flexStage").evaluate((element) =>
      element.classList.contains("mode-grid")), true);
    await page.locator("#btnAddNode").click();
    assert.equal(await page.locator(".layout-node").count(), 6);

    await page.locator("#inputText").fill("abc");
    assert.equal(await page.locator("#inputText").evaluate((element) =>
      element.classList.contains("input-error")), true);
    assert.equal(await page.locator("#inputHint").textContent(), "Minimum 4 characters required.");
    await page.locator("#inputText").fill("valid");
    assert.equal(await page.locator("#inputText").evaluate((element) =>
      element.classList.contains("input-valid")), true);

    await page.locator("#stepInc").click();
    assert.equal(await page.locator("#stepVal").textContent(), "4");
    await page.locator("#chkAll").check();
    assert.equal(await page.locator(".chk-child:checked").count(), 3);
    assert.equal(await page.locator("#chkAll").evaluate((element) => element.indeterminate), false);
    await page.locator('[data-tab="render"]').click();
    assert.match(await page.locator("#tabPanel").textContent(), /Skia\/Canvas pass/);

    await page.locator("#btnOpenModal").click();
    assert.equal(await page.locator("#modalBackdrop").evaluate((element) =>
      element.classList.contains("open")), true);
    await page.keyboard.press("Escape");
    assert.equal(await page.locator("#modalBackdrop").evaluate((element) =>
      element.classList.contains("open")), false);

    const pad = page.locator("#pointerPad");
    await pad.scrollIntoViewIfNeeded();
    const bounds = await pad.boundingBox();
    await page.mouse.move(bounds.x + 45, bounds.y + 35);
    await page.mouse.down();
    await page.mouse.up();
    assert.equal(await page.locator("#padState").textContent(), "ACTION_UP");
    assert.equal(await page.locator("#eventLog .log-entry").count() > 0, true);

    await page.locator("#btnAnimToggle").click();
    assert.equal(await page.locator("#btnAnimToggle").textContent(), "Play");
    await page.locator("#btnLogClear").click();
    assert.equal(await page.locator("#statEvents").textContent(), "0");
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
