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

function relativeLuminance(color) {
  const channels = color.match(/^rgba?\((\d+),\s*(\d+),\s*(\d+)\)$/);
  assert.ok(channels, `expected an opaque RGB color, received ${color}`);
  const weights = [0.2126, 0.7152, 0.0722];
  return channels.slice(1).map(Number).reduce((sum, channel, index) => {
    const linear = channel / 255;
    const adjusted = linear <= 0.04045 ? linear / 12.92 : ((linear + 0.055) / 1.055) ** 2.4;
    return sum + adjusted * weights[index];
  }, 0);
}

function contrastRatio(foreground, background) {
  const values = [
    relativeLuminance(foreground),
    relativeLuminance(background),
  ].sort((a, b) => b - a);
  return (values[0] + 0.05) / (values[1] + 0.05);
}

async function verifyThemeContrast(page, colorScheme) {
  await page.emulateMedia({ colorScheme });
  const colors = await page.evaluate(() => {
    const root = getComputedStyle(document.documentElement);
    const pageSurface = getComputedStyle(document.querySelector(".page"));
    const detail = getComputedStyle(document.querySelector(".metric-card p"));
    const button = getComputedStyle(document.querySelector("button"));
    return {
      scheme: root.colorScheme,
      background: root.backgroundColor,
      foreground: root.color,
      surface: pageSurface.backgroundColor,
      detail: detail.color,
      buttonBackground: button.backgroundColor,
      buttonForeground: button.color,
    };
  });
  assert.equal(colors.scheme, colorScheme);
  assert.ok(contrastRatio(colors.foreground, colors.background) >= 4.5);
  assert.ok(contrastRatio(colors.detail, colors.surface) >= 4.5);
  assert.ok(contrastRatio(colors.buttonForeground, colors.buttonBackground) >= 4.5);
  return colors;
}

async function main() {
  const wasmPath = process.argv[2];
  assert.ok(wasmPath, "provide the compiled UI-M2 browser module");
  let wasm = fs.readFileSync(path.resolve(wasmPath));
  const webRoot = process.argv[3]
    ? path.resolve(process.argv[3])
    : path.resolve(__dirname, "..");
  const rebuiltWasmPath = process.argv[4];
  const initialHeading = process.argv[5] || "Noctivue Operations";
  const rebuiltHeading = process.argv[6] || initialHeading;
  const iconFiles = new Map([
    ["/icons/favicon.ico", ["icons/favicon.ico", "image/vnd.microsoft.icon"]],
    ["/icons/favicon-32x32.png", ["icons/favicon-32x32.png", "image/png"]],
    ["/icons/apple-touch-icon.png", ["icons/apple-touch-icon.png", "image/png"]],
    ["/icons/manifest.webmanifest", ["icons/manifest.webmanifest", "application/manifest+json"]],
    ["/icons/icons/icon-192.png", ["icons/icons/icon-192.png", "image/png"]],
    ["/icons/icons/icon-512.png", ["icons/icons/icon-512.png", "image/png"]],
  ]);
  const server = http.createServer((request, response) => {
    if (request.url === "/") {
      response.writeHead(200, { "content-type": "text/html; charset=utf-8" });
      response.end(fs.readFileSync(path.join(webRoot, "index.html")));
    } else if (iconFiles.has(request.url)) {
      const [file, contentType] = iconFiles.get(request.url);
      response.writeHead(200, { "content-type": contentType });
      response.end(fs.readFileSync(path.join(webRoot, file)));
    } else if (request.url === "/host.mjs") {
      response.writeHead(200, { "content-type": "text/javascript; charset=utf-8" });
      response.end(fs.readFileSync(path.join(webRoot, "host.mjs")));
    } else if (request.url === "/target/ui-m2-browser.wasm") {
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

    const manifestLink = page.locator('link[rel="manifest"]');
    assert.equal(await manifestLink.getAttribute("href"), "./icons/manifest.webmanifest");
    const manifestResponse = await page.request.get(
      new URL(await manifestLink.getAttribute("href"), page.url()).toString(),
    );
    assert.equal(manifestResponse.status(), 200);
    const manifest = await manifestResponse.json();
    assert.deepEqual(
      manifest.icons.map((icon) => icon.sizes),
      ["192x192", "512x512"],
    );
    const faviconHref = await page.locator('link[rel="icon"]').first().getAttribute("href");
    const faviconResponse = await page.request.get(new URL(faviconHref, page.url()).toString());
    assert.equal(faviconResponse.status(), 200);
    assert.equal(faviconResponse.headers()["content-type"], "image/vnd.microsoft.icon");
    for (const icon of manifest.icons) {
      const iconResponse = await page.request.get(new URL(icon.src, manifestResponse.url()).toString());
      assert.equal(iconResponse.status(), 200, `manifest icon ${icon.src} should be served`);
      assert.equal(iconResponse.headers()["content-type"], "image/png");
    }

    const heading = page.getByRole("heading", { name: initialHeading, level: 1 });
    const metrics = page.getByRole("region", { name: "Key metrics" });
    const refresh = page.getByRole("button", { name: "Refresh dashboard snapshot" });
    const archived = page.getByRole("checkbox", { name: "Include archived metrics" });
    const status = page.getByRole("status");
    assert.deepEqual(pageErrors, [], `browser startup should not throw: ${await page.locator("body").innerText()}`);
    assert.ok(
      await heading.isVisible(),
      `dashboard should render before interaction; status: ${await status.textContent()}`,
    );
    await heading.waitFor();
    assert.ok(await metrics.isVisible());
    assert.equal(await refresh.evaluate((element) => element.tagName), "BUTTON");
    assert.equal(await refresh.getAttribute("role"), null, "native button semantics should be preserved");
    assert.equal(await refresh.getAttribute("aria-label"), "Refresh dashboard snapshot");
    assert.equal(await archived.evaluate((element) => element.tagName), "INPUT");
    assert.equal(await archived.evaluate((element) => element.type), "checkbox");
    assert.equal(await archived.isChecked(), true, "checked widget state should be rendered");
    assert.equal(await archived.evaluate((element) => element.labels.length), 1);
    const lightTheme = await verifyThemeContrast(page, "light");
    const darkTheme = await verifyThemeContrast(page, "dark");
    assert.notEqual(darkTheme.background, lightTheme.background);
    await page.emulateMedia({ colorScheme: "light" });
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
      () => document.querySelector("#status").textContent === "Noctivue received control.activated.",
    );
    await page.keyboard.press("Tab");
    assert.equal(await archived.evaluate((element) => element === document.activeElement), true);
    await page.keyboard.press("Space");
    await page.waitForFunction(
      () => document.querySelector("#status").textContent ===
        "Noctivue synchronized control.value_changed: false.",
    );
    assert.equal(await archived.isChecked(), false, "Space should toggle the native checkbox state");
    await page.keyboard.press("Space");
    await page.waitForFunction(
      () => document.querySelector("#status").textContent ===
        "Noctivue synchronized control.value_changed: true.",
    );
    assert.equal(await archived.isChecked(), true, "Noctivue should send the updated state back to the host");
    assert.equal(
      await page.evaluate(() => localStorage.getItem("noctivue.control.2.checked")),
      "true",
    );
    await archived.focus();
    await page.keyboard.press("Space");
    await page.waitForFunction(
      () => document.querySelector("#status").textContent ===
        "Noctivue synchronized control.value_changed: false.",
    );
    assert.equal(await archived.isChecked(), false);
    await page.reload();
    const restoredArchived = page.getByRole("checkbox", { name: "Include archived metrics" });
    await restoredArchived.waitFor();
    assert.equal(await restoredArchived.isChecked(), false, "unchecked state should persist across reloads");
    await restoredArchived.focus();
    await page.keyboard.press("Space");
    await page.waitForFunction(
      () => document.querySelector("#status").textContent ===
        "Noctivue synchronized control.value_changed: true.",
    );
    await page.reload();
    const restoredChecked = page.getByRole("checkbox", { name: "Include archived metrics" });
    await restoredChecked.waitFor();
    assert.equal(await restoredChecked.isChecked(), true, "checked state should persist across reloads");
    await page.setViewportSize({ width: 375, height: 812 });
    assert.equal(
      await page.evaluate(() => document.documentElement.scrollWidth <= document.documentElement.clientWidth),
      true,
      "dashboard should fit a mobile viewport without horizontal scrolling",
    );
    assert.deepEqual(pageErrors, []);

    if (rebuiltWasmPath) {
      wasm = fs.readFileSync(path.resolve(rebuiltWasmPath));
      await page.reload();
      const rebuiltTitle = page.getByRole("heading", { name: rebuiltHeading, level: 1 });
      await rebuiltTitle.waitFor();
      assert.equal(await rebuiltTitle.textContent(), rebuiltHeading);
      assert.deepEqual(pageErrors, []);
    }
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
