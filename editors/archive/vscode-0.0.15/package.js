// Packages a platform-specific VSIX after `npm run compile` and
// `npm run bundle:server` have produced out/ and bin/<platform>/.
//
// The target is the running platform; build each platform on that platform
// (or cross-compile the server and pass the matching --target).

const { execSync } = require('child_process');
const fs = require('fs');
const path = require('path');

const target = `${process.platform}-${process.arch}`;
const pkg = JSON.parse(fs.readFileSync(path.join(__dirname, 'package.json'), 'utf8'));
const out = `noctivue-${pkg.version}-${target}.vsix`;
const command = `npx vsce package --no-dependencies --target ${target} --out ${out}`;

console.log(`> ${command}`);
execSync(command, { cwd: __dirname, stdio: 'inherit' });
console.log(`Packaged ${out}`);
