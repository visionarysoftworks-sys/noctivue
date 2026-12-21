// Smoke tests for the rebuilt extension, run inside a real VS Code instance
// by @vscode/test-electron (see ../runTest.ts) against tests/fixtures/ws.
import * as assert from 'assert';
import * as fs from 'fs';
import * as vscode from 'vscode';

import type { NoctivueApi } from '../../extension';

const EXTENSION_ID = 'noctivue.noctivue';

function delay(ms: number): Promise<void> {
  return new Promise((resolve) => setTimeout(resolve, ms));
}

async function waitFor(predicate: () => boolean, timeoutMs: number): Promise<boolean> {
  const deadline = Date.now() + timeoutMs;
  while (Date.now() < deadline) {
    if (predicate()) {
      return true;
    }
    await delay(250);
  }
  return predicate();
}

suite('Noctivue extension', () => {
  let extension: vscode.Extension<NoctivueApi>;

  suiteSetup(async () => {
    const found = vscode.extensions.getExtension<NoctivueApi>(EXTENSION_ID);
    assert.ok(found, `extension ${EXTENSION_ID} is not installed`);
    extension = found;
    await extension.activate();
  });

  test('activates in a Noctivue workspace', () => {
    assert.ok(extension.isActive, 'extension did not activate');
  });

  test('registers both contributed commands', async () => {
    const commands = await vscode.commands.getCommands(true);
    for (const id of ['noctivue.restartServer', 'noctivue.showOutput']) {
      assert.ok(commands.includes(id), `${id} is not registered`);
    }
  });

  test('contributes the Noctivue Dark theme', () => {
    const contributes = extension.packageJSON?.contributes ?? {};
    const themes: Array<{ label?: string; uiTheme?: string }> = contributes.themes ?? [];
    assert.ok(
      themes.some((theme) => theme.label === 'Noctivue Dark' && theme.uiTheme === 'vs-dark'),
      'Noctivue Dark (vs-dark) is not contributed'
    );
  });

  test('language client reaches running state', async function () {
    const serverPath = vscode.workspace
      .getConfiguration('noctivue')
      .get<string>('lsp.serverPath', '');
    if (!serverPath || !fs.existsSync(serverPath)) {
      // Documented skip: no server binary is discoverable in this checkout.
      // Build one (`cargo build -p noctivue-lsp`) and re-run `npm test`.
      console.log(
        'SKIPPED: no noctivue-lsp binary discoverable ' +
          `(noctivue.lsp.serverPath = ${JSON.stringify(serverPath)}). ` +
          'Build it with: cargo build -p noctivue-lsp'
      );
      this.skip();
      return;
    }

    const api = await extension.activate();
    const running = await waitFor(() => api.clientState() === 'running', 60_000);
    assert.ok(
      running,
      `language client did not reach running state (state: ${api.clientState()}, server: ${serverPath})`
    );
  });
});
