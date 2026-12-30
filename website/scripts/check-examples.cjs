// Extract fenced ```nv blocks from the docs and run the ones that look like
// complete programs, so every taught example is checked against the build.
const fs = require('fs');
const path = require('path');
const os = require('os');
const {spawnSync} = require('child_process');

const docsRoot = process.argv[2];
const requestedNoct = process.argv[3];
const noct =
  process.env.NOCT_BIN ||
  (requestedNoct && requestedNoct !== 'docs' ? requestedNoct : 'noct');
const outDir = path.join(os.tmpdir(), 'nv-doc-check');
fs.rmSync(outDir, {recursive: true, force: true});
fs.mkdirSync(outDir, {recursive: true});

function walk(dir) {
  return fs.readdirSync(dir, {withFileTypes: true}).flatMap((e) => {
    const p = path.join(dir, e.name);
    return e.isDirectory() ? walk(p) : [p];
  });
}

const skipMarkers = [
  'Not valid',
  'Not supported today',
  'Do not use today',
  'behaves like',
  'does not produce a usable list',
];

let total = 0;
let ran = 0;
let failed = 0;
const skipped = [];
for (const file of walk(docsRoot).filter((f) => f.endsWith('.md'))) {
  const text = fs.readFileSync(file, 'utf8');
  const lines = text.split(/\r?\n/);
  let inBlock = false;
  let lang = '';
  let block = [];
  let blockStart = 0;
  const blocks = [];
  lines.forEach((line, i) => {
    const fence = line.match(/^(`{3,})\s*([\w-]*)\s*$/);
    if (!inBlock && fence) {
      inBlock = true;
      lang = fence[2];
      block = [];
      blockStart = i + 1;
    } else if (inBlock && /^`{3,}\s*$/.test(line)) {
      blocks.push({lang, code: block.join('\n'), line: blockStart});
      inBlock = false;
    } else if (inBlock) {
      block.push(line);
    }
  });

  for (const b of blocks) {
    if (b.lang !== 'nv') continue;
    total++;
    if (!/^(?:(?:derive|shift)\s+)?main\s*\(/m.test(b.code)) continue;
    if (skipMarkers.some((m) => b.code.includes(m))) continue;
    // Imported modules need a project layout, which an isolated example block
    // does not provide.
    const importLines = b.code.split(/\r?\n/).filter((l) => /^\s*import\s/.test(l));
    if (importLines.length > 0) {
      skipped.push(`${path.relative(docsRoot, file)}:${b.line} (project imports)`);
      continue;
    }
    // Blocks that demonstrate a failing assertion on purpose.
    if (/assert\(1 == 2/.test(b.code)) {
      skipped.push(`${path.relative(docsRoot, file)}:${b.line} (intentional failure)`);
      continue;
    }
    // Multi-program blocks separated by blank lines with several mains are
    // still valid files (later definitions win), so run them as-is.
    ran++;
    const rel = path.relative(docsRoot, file).replace(/[\\/]/g, '_');
    const filePath = path.join(outDir, `${rel}_L${b.line}.nv`);
    fs.writeFileSync(filePath, b.code, 'utf8');
    const res = spawnSync(noct, ['run', filePath], {
      encoding: 'utf8',
      timeout: 20000,
    });
    const ok = res.status === 0;
    if (!ok) {
      failed++;
      console.log(`FAIL ${path.relative(process.cwd(), file)}:${b.line}`);
      const output = `${res.stdout || ''}${res.stderr || ''}`.trim();
      console.log(
        output
          .split(/\r?\n/)
          .slice(0, 8)
          .map((l) => `    ${l}`)
          .join('\n'),
      );
    }
  }
}

console.log(`\nnv blocks: ${total}, complete programs run: ${ran}, failed: ${failed}`);
if (skipped.length > 0) {
  console.log('skipped (checked separately):');
  for (const s of skipped) console.log(`  ${s}`);
}
process.exit(failed === 0 ? 0 : 1);
