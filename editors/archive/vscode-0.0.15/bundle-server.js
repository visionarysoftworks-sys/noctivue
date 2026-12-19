// Copies the release language-server binary into the extension so a
// platform-specific VSIX can ship it under bin/<platform>/.
//
// Usage:
//   cargo build --release -p noctivue-lsp
//   npm run bundle:server
//
// An explicit source path may be passed: node bundle-server.js <path>.

const fs = require('fs');
const path = require('path');

const target = `${process.platform}-${process.arch}`;
const binary = process.platform === 'win32' ? 'noctivue-lsp.exe' : 'noctivue-lsp';
const repoRoot = path.join(__dirname, '..', '..');
const source = process.argv[2] || path.join(repoRoot, 'target', 'release', binary);

if (!fs.existsSync(source)) {
  console.error(`bundle-server: ${source} not found.`);
  console.error('Build it first: cargo build --release -p noctivue-lsp');
  process.exit(1);
}

const destination = path.join(__dirname, 'bin', target, binary);
fs.mkdirSync(path.dirname(destination), { recursive: true });
fs.copyFileSync(source, destination);
console.log(`Bundled ${source} -> ${destination}`);
