// Smoke tests for the rebuilt extension, run inside a real VS Code instance
// by @vscode/test-electron (see ../runTest.ts) against tests/fixtures/ws.
import * as assert from 'assert';
import * as fs from 'fs';
import * as path from 'path';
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

  test('highlights redesigned contextual syntax and ships matching snippets', () => {
    const grammarPath = path.join(
      extension.extensionPath,
      'syntaxes',
      'noctivue.tmLanguage.json'
    );
    const grammar = JSON.parse(fs.readFileSync(grammarPath, 'utf8')) as {
      patterns: Array<{ match?: string; name?: string }>;
    };
    const matches = grammar.patterns.map((pattern) => pattern.match).filter(Boolean);
    for (const word of [
      'alias',
      'archetype',
      'contract',
      'extend',
      'otherwise',
      'private',
      'route',
      'shift',
      'state',
      'task_group',
    ]) {
      assert.ok(matches.some((match) => match?.includes(`\\b${word}\\b`)), `${word} is not highlighted`);
    }
    const redesignedScopes: Record<string, string> = {
      derive: 'keyword.declaration.function.pure.noctivue',
      alias: 'keyword.declaration.alias.noctivue',
      archetype: 'keyword.declaration.type.product.noctivue',
      contract: 'keyword.declaration.contract.noctivue',
      extend: 'keyword.declaration.extension.noctivue',
      ffi: 'keyword.declaration.ffi.noctivue',
      layout: 'keyword.modifier.layout.noctivue',
      otherwise: 'keyword.control.otherwise.noctivue',
      private: 'keyword.modifier.visibility.noctivue',
      route: 'keyword.control.route.noctivue',
      shift: 'keyword.declaration.function.effect.noctivue',
      state: 'keyword.declaration.type.sum.noctivue',
      task_group: 'keyword.control.concurrent.noctivue'
    };
    for (const [word, scope] of Object.entries(redesignedScopes)) {
      const pattern = grammar.patterns.find((entry) => entry.match === `\\b${word}\\b`);
      assert.strictEqual(pattern?.name, scope, `${word} should have a role-specific syntax token`);
    }

    for (const word of [
      'enum',
      'export',
      'extern',
      'fn',
      'impl',
      'match',
      'struct',
      'task',
      'trait',
    ]) {
      const pattern = grammar.patterns.find((entry) => entry.match === `\\b${word}\\b`);
      assert.strictEqual(
        pattern?.name,
        'invalid.illegal.legacy.noctivue',
        `${word} should be highlighted as removed syntax`
      );
    }

    const operatorScopes: Array<[string, string]> = [
      ['<\\-', 'keyword.operator.initialization.noctivue'],
      ['\\|>', 'keyword.operator.pipeline.noctivue'],
      ['\\?\\?', 'keyword.operator.coalescing.noctivue'],
      ['\\?', 'keyword.operator.propagation.noctivue'],
      ['=>', 'keyword.operator.closure.noctivue'],
      ['::', 'keyword.operator.namespace.noctivue'],
      ['=', 'invalid.illegal.legacy.noctivue'],
      ['\\+=', 'invalid.illegal.legacy.noctivue']
    ];
    for (const [operator, scope] of operatorScopes) {
      const pattern = grammar.patterns.find((entry) => entry.match === operator);
      assert.strictEqual(pattern?.name, scope, `${operator} should have its own syntax token`);
    }

    const themePath = path.join(
      extension.extensionPath,
      'themes',
      'noctivue-dark-color-theme.json'
    );
    const theme = JSON.parse(fs.readFileSync(themePath, 'utf8')) as {
      semanticTokenColors: Record<string, string>;
    };
    assert.strictEqual(theme.semanticTokenColors.declaration, '#f472b6');

    const snippetsPath = path.join(
      extension.extensionPath,
      'snippets',
      'noctivue.code-snippets'
    );
    const snippets = JSON.parse(fs.readFileSync(snippetsPath, 'utf8')) as Record<string, unknown>;
    for (const name of [
      'Noctivue async shift',
      'Noctivue contract',
      'Noctivue extend',
      'Noctivue route',
      'Noctivue task group',
    ]) {
      assert.ok(name in snippets, `${name} snippet is missing`);
    }
    assert.ok(!('Noctivue trait' in snippets), 'obsolete trait snippet remains');
    assert.ok(!('Noctivue impl' in snippets), 'obsolete impl snippet remains');

    const languageConfig = JSON.parse(
      fs.readFileSync(path.join(extension.extensionPath, 'language-configuration.json'), 'utf8')
    ) as { comments?: { lineComment?: string } };
    assert.strictEqual(languageConfig.comments?.lineComment, '#');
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
