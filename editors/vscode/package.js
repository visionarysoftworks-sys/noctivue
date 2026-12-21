#!/usr/bin/env node
// Packages a platform-specific VSIX after:
//   npm run compile         (out/extension.js)
//   npm run bundle:server   (bin/<platform>-<arch>/noctivue-lsp[.exe])
//
// Usage:
//   node package.js [target]
//   target defaults to the running platform (e.g. win32-x64).
//
// Requires the @vscode/vsce devDependency (npx vsce).
'use strict';

const { execSync } = require('child_process');
const fs = require('fs');
const path = require('path');

const target = process.argv[2] || `${process.platform}-${process.arch}`;
const binary = target.startsWith('win32') ? 'noctivue-lsp.exe' : 'noctivue-lsp';
const server = path.join(__dirname, 'bin', target, binary);

if (!fs.existsSync(path.join(__dirname, 'out', 'extension.js'))) {
  console.error('package: out/extension.js is missing. Run: npm run compile');
  process.exit(1);
}
if (!fs.existsSync(server)) {
  console.error(`package: ${server} is missing. Run: npm run bundle:server`);
  console.error('Packaging without the bundled server is not supported; bin/ is only shipped when bundling.');
  process.exit(1);
}

const pkg = JSON.parse(fs.readFileSync(path.join(__dirname, 'package.json'), 'utf8'));
const out = `noctivue-${pkg.version}-${target}.vsix`;
const command = `npx vsce package --no-dependencies --target ${target} --out ${out}`;

console.log(`> ${command}`);
execSync(command, { cwd: __dirname, stdio: 'inherit' });
console.log(`Packaged ${out}`);
