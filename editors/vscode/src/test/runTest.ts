// Downloads VS Code with @vscode/test-electron and runs the compiled suite in
// out/test/suite against tests/fixtures/ws.
//
// The fixture's .vscode/settings.json is written here, not committed: it
// points noctivue.lsp.serverPath at this checkout's debug server when the
// binary exists, so the client test can start a real server. When no binary
// is found the setting stays empty and the client test skips itself with a
// documented message (see suite/extension.test.ts).
import * as fs from 'fs';
import * as path from 'path';
import { runTests } from '@vscode/test-electron';

const SERVER_BINARY = process.platform === 'win32' ? 'noctivue-lsp.exe' : 'noctivue-lsp';

/** First existing server binary of this checkout: debug, then release. */
function discoverServer(repoRoot: string): string {
  const candidates = [
    path.join(repoRoot, 'target', 'debug', SERVER_BINARY),
    path.join(repoRoot, 'target', 'release', SERVER_BINARY)
  ];
  return candidates.find((candidate) => fs.existsSync(candidate)) ?? '';
}

function writeWorkspaceSettings(extensionDevelopmentPath: string, workspacePath: string): void {
  const repoRoot = path.dirname(path.dirname(extensionDevelopmentPath));
  const serverPath = discoverServer(repoRoot);
  const settingsDir = path.join(workspacePath, '.vscode');
  fs.mkdirSync(settingsDir, { recursive: true });
  fs.writeFileSync(
    path.join(settingsDir, 'settings.json'),
    `${JSON.stringify(
      {
        'noctivue.lsp.serverPath': serverPath,
        'noctivue.lsp.enabled': Boolean(serverPath)
      },
      null,
      2
    )}\n`
  );
  console.log(
    serverPath
      ? `Test workspace server: ${serverPath}`
      : 'Test workspace server: none found (client test will be skipped)'
  );
}

async function main(): Promise<void> {
  const extensionDevelopmentPath = path.resolve(__dirname, '../../');
  const extensionTestsPath = path.resolve(__dirname, './suite/index');
  const workspacePath = path.resolve(extensionDevelopmentPath, 'tests/fixtures/ws');

  writeWorkspaceSettings(extensionDevelopmentPath, workspacePath);

  await runTests({
    // Pinned to the engine floor from package.json for deterministic runs;
    // set VSCODE_TEST_VERSION to smoke-test another build.
    version: process.env.VSCODE_TEST_VERSION ?? '1.91.0',
    extensionDevelopmentPath,
    extensionTestsPath,
    launchArgs: [
      workspacePath,
      '--disable-workspace-trust',
      '--skip-welcome',
      '--skip-release-notes',
      // Trace logging is not cosmetic here: without a trace flag VS Code's
      // main process can shut down before the extension host connects, so
      // the suite never runs while VS Code still exits 0. Observed on this
      // machine: 0/5 runs without a trace flag, 5/5 with one.
      '--verbose'
    ]
  });
}

main().catch((error) => {
  console.error('Failed to run the extension tests:', error);
  process.exit(1);
});
