import { copyFile, cp, mkdir, stat } from "node:fs/promises";
import path from "node:path";
import { fileURLToPath } from "node:url";

const [wasmArgument, outputArgument] = process.argv.slice(2);
if (!wasmArgument) {
  throw new Error("Usage: node package-static.mjs <wasm-file> [output-directory]");
}

const webSource = path.dirname(fileURLToPath(import.meta.url));
const repositoryRoot = path.resolve(webSource, "..", "..", "..");
const wasmSource = path.resolve(wasmArgument);
const outputRoot = path.resolve(
  outputArgument ?? path.join(repositoryRoot, "target", "ui-m2-static"),
);
const webOutput = path.join(outputRoot, "examples", "ui_m2", "web");
const wasmOutput = path.join(outputRoot, "target", "ui-m2-browser.wasm");

function isWithin(parent, candidate) {
  const relativePath = path.relative(parent, candidate);
  return (
    relativePath === "" ||
    (relativePath !== ".." &&
      !relativePath.startsWith(`..${path.sep}`) &&
      !path.isAbsolute(relativePath))
  );
}

if (isWithin(webSource, outputRoot) || isWithin(outputRoot, webSource)) {
  throw new Error("The output directory must not overlap the source web directory");
}

if (!(await stat(wasmSource)).isFile()) {
  throw new Error(`WASM input is not a file: ${wasmSource}`);
}

await mkdir(path.dirname(webOutput), { recursive: true });
await cp(webSource, webOutput, {
  recursive: true,
  filter: (source) => path.basename(source) !== "tests",
});
await mkdir(path.dirname(wasmOutput), { recursive: true });
await copyFile(wasmSource, wasmOutput);
console.log(`Static UI-M2 bundle written to ${outputRoot}`);
