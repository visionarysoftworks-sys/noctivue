#!/usr/bin/env node
// Copies the built Noctivue language server into the extension so a
// platform-specific VSIX can ship it under bin/<platform>-<arch>/.
//
// Source, in order:
//   1. an explicit path: node bundle-server.js <path>
//   2. target/release/noctivue-lsp[.exe]  (the packaged server)
//   3. target/debug/noctivue-lsp[.exe]    (documented fallback for local work)
//
// Usage:
//   cargo build --release -p noctivue-lsp
//   npm run bundle:server
'use strict';

const fs = require('fs');
const path = require('path');

const binary = process.platform === 'win32' ? 'noctivue-lsp.exe' : 'noctivue-lsp';
const target = `${process.platform}-${process.arch}`;
const repoRoot = path.join(__dirname, '..', '..');

const candidates = process.argv[2]
  ? [process.argv[2]]
  : [
      path.join(repoRoot, 'target', 'release', binary),
      path.join(repoRoot, 'target', 'debug', binary)
    ];

const source = candidates.find((candidate) => fs.existsSync(candidate));
if (!source) {
  console.error('bundle-server: no server binary found. Tried:');
  for (const candidate of candidates) {
    console.error(`  ${candidate}`);
  }
  console.error('Build it first: cargo build --release -p noctivue-lsp');
  process.exit(1);
}
if (source !== candidates[0] && !process.argv[2]) {
  console.warn(`bundle-server: using fallback ${source} (release build not found)`);
}

const destination = path.join(__dirname, 'bin', target, binary);
fs.mkdirSync(path.dirname(destination), { recursive: true });
fs.copyFileSync(source, destination);
console.log(`Bundled ${source} -> ${destination}`);
