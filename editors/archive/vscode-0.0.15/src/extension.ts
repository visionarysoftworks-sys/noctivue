// Noctivue Language Support Extension
// Provides LSP client for Noctivue language support

import * as vscode from 'vscode';
import {
  LanguageClient,
  LanguageClientOptions,
  ServerOptions,
  TransportKind
} from 'vscode-languageclient/node';
import * as path from 'path';
import * as fs from 'fs';

let client: LanguageClient;

const SERVER_BINARY = process.platform === 'win32' ? 'noctivue-lsp.exe' : 'noctivue-lsp';

export async function activate(context: vscode.ExtensionContext) {
  console.log('Noctivue extension activated');

  // Keep `.noct/` (fetched dependency trees, resolver caches, build
  // output) out of the Explorer, search, and the file watcher. Two
  // reasons, both practical: a dependency's sources are not the user's
  // code, so letting the server analyze and report on them produces
  // diagnostics that look like the user's own; and watching a
  // multi-megabyte tree churns the workspace for no benefit.
  //
  // `configurationDefaults` already ships these keys, so a fresh
  // workspace is correct with zero code here. This block only makes the
  // setting enforceable: turning it OFF removes the keys so the user can
  // manage `.noct` visibility themselves, and turning it back ON
  // restores them.
  void applyFetchedDependencyExcludes();

  const config = vscode.workspace.getConfiguration('noctivue');
  const lspEnabled = config.get<boolean>('lsp.enabled', true);

  if (!lspEnabled) {
    console.log('Noctivue LSP disabled by configuration');
    return;
  }

  const serverExecutable = await resolveServer(context, config);
  if (!serverExecutable) {
    console.log('Noctivue LSP server could not be resolved');
    return;
  }

  console.log(`Starting Noctivue LSP server from: ${serverExecutable}`);

  // Server options
  const serverOptions: ServerOptions = {
    run: { command: serverExecutable, transport: TransportKind.stdio },
    debug: { command: serverExecutable, transport: TransportKind.stdio }
  };

  // Client options: one client, one server binary, two languages.
  // Both `.nv` and `nestpkg` manifests are served by the same noctivue-lsp
  // process, which routes nestpkg files by their fixed URI filenames.
  const clientOptions: LanguageClientOptions = {
    documentSelector: [
      { scheme: 'file', language: 'noctivue' },
      { scheme: 'untitled', language: 'noctivue' },
      { scheme: 'file', language: 'nestpkg' },
      { scheme: 'untitled', language: 'nestpkg' }
    ],
    synchronize: {
      // Generic lockfiles are deliberately NOT watched: only the fixed
      // nestpkg filenames are claimed (Cargo.lock must never route here).
      fileEvents: [
        vscode.workspace.createFileSystemWatcher('**/*.nv'),
        vscode.workspace.createFileSystemWatcher('**/*.nvpm'),
        vscode.workspace.createFileSystemWatcher('**/nestpkg.lock'),
        vscode.workspace.createFileSystemWatcher('**/nestpkg.workspace')
      ],
      // Forward settings changes so the server can react instead of
      // requiring a window reload.
      configurationSection: 'noctivue'
    },
    initializationOptions: {
      workspaceFeatures: config.get<boolean>('lsp.workspaceFeatures', true),
      workspaceDiagnostics: config.get<boolean>('diagnostics.workspace.enabled', true),
      workspaceMaxFiles: config.get<number>('diagnostics.workspace.maxFiles', 500),
      workspaceExclude: config.get<string[]>('diagnostics.workspace.exclude', [])
    }
  };

  // Create and start the language client
  client = new LanguageClient(
    'noctivue',
    'Noctivue Language Server',
    serverOptions,
    clientOptions
  );

  // Start the client
  try {
    await client.start();
    console.log('Noctivue LSP client started');
  } catch (error) {
    console.error('Failed to start Noctivue LSP client:', error);
    void vscode.window.showErrorMessage(`Failed to start Noctivue LSP: ${error}`);
  }

  context.subscriptions.push(
    vscode.commands.registerCommand('noctivue.restartServer', () => {
      if (client) {
        client.stop().then(() => client.start());
      }
    })
  );

  // Register a command to show output channel
  context.subscriptions.push(
    vscode.commands.registerCommand('noctivue.showOutput', () => {
      client.outputChannel.show();
    })
  );

  // Re-run the workspace analysis on demand (the server also does this
  // automatically on startup and manifest changes).
  context.subscriptions.push(
    vscode.commands.registerCommand('noctivue.recheckWorkspace', () => {
      void client.sendNotification('noctivue/recheckWorkspace');
    })
  );
}

export function deactivate(): Thenable<void> | undefined {
  if (!client) {
    return undefined;
  }
  return client.stop();
}

/**
 * Sync the `files.exclude` / `search.exclude` / `files.watcherExclude`
 * entries for `.noct` with the `noctivue.excludeFetchedDependencies`
 * setting.
 *
 * Each section is merged rather than replaced, so unrelated user excludes
 * (node_modules, .venv, target) survive. Writes go to the Workspace
 * target: they are derived from a setting, so they belong to the
 * workspace rather than the user's global profile. Nothing is written
 * when the effective value already matches, so a normal activation is a
 * no-op and a user who hand-edited these keys is only overridden if they
 * leave the setting enabled.
 */
async function applyFetchedDependencyExcludes(): Promise<void> {
  const wanted = vscode.workspace
    .getConfiguration('noctivue')
    .get<boolean>('excludeFetchedDependencies', true);

  const sections: Array<[string, string, Record<string, boolean>]> = [
    // [configuration section, key within it, entries to enforce]
    ['files', 'exclude', { '.noct': true }],
    ['search', 'exclude', { '.noct': true }],
    ['files', 'watcherExclude', { '.noct/**': true }]
  ];

  for (const [section, key, entries] of sections) {
    const config = vscode.workspace.getConfiguration(section);
    const current = config.get<Record<string, boolean>>(key, {});
    const differs = Object.entries(entries).some(
      ([pattern, value]) => Boolean(current?.[pattern]) !== value
    );
    const hasAny = Object.keys(entries).some((pattern) => pattern in (current ?? {}));
    if (wanted && !differs) {
      continue;
    }
    if (!wanted && !hasAny) {
      continue;
    }
    const next = { ...(current ?? {}) };
    for (const [pattern, value] of Object.entries(entries)) {
      if (value) {
        next[pattern] = true;
      } else {
        delete next[pattern];
      }
    }
    try {
      await config.update(key, next, vscode.ConfigurationTarget.Workspace);
    } catch (error) {
      // A read-only or untrusted workspace must not break activation;
      // the exclusion is an optimization, not a correctness requirement.
      console.warn(`Noctivue: could not update ${section}.${key}: ${error}`);
    }
  }
}

// ── Server discovery ────────────────────────────────────────────────────────

function firstExisting(candidates: string[]): string | undefined {
  return candidates.find((candidate) => fs.existsSync(candidate));
}

/** Per-platform binary shipped inside the VSIX (`bin/<platform>/`). */
function bundledServerPath(context: vscode.ExtensionContext): string | undefined {
  return firstExisting([
    path.join(context.extensionPath, 'bin', `${process.platform}-${process.arch}`, SERVER_BINARY)
  ]);
}

/** Cargo target directory, for running the extension from this checkout. */
function developmentServerPath(context: vscode.ExtensionContext): string | undefined {
  const projectRoot = path.dirname(path.dirname(context.extensionPath));
  // Prefer release (the tested build); debug only as a fallback. A stale
  // debug binary must never shadow release.
  return firstExisting([
    path.join(projectRoot, 'target', 'release', SERVER_BINARY),
    path.join(projectRoot, 'target', 'debug', SERVER_BINARY)
  ]);
}

/** Server downloaded on first run into the extension's global storage. */
function downloadedServerPath(context: vscode.ExtensionContext): string | undefined {
  return firstExisting([
    path.join(context.globalStorageUri.fsPath, 'server', SERVER_BINARY)
  ]);
}

async function resolveServer(
  context: vscode.ExtensionContext,
  config: vscode.WorkspaceConfiguration
): Promise<string | undefined> {
  const configured = config.get<string>('lsp.serverPath', '').trim();
  if (configured) {
    return configured;
  }
  const existing =
    bundledServerPath(context) ??
    developmentServerPath(context) ??
    downloadedServerPath(context);
  if (existing) {
    return existing;
  }
  return promptForServer(context, config);
}

async function promptForServer(
  context: vscode.ExtensionContext,
  config: vscode.WorkspaceConfiguration
): Promise<string | undefined> {
  const template = config.get<string>('lsp.serverDownloadUrl', '').trim();
  const download = 'Download';
  const setPath = 'Set Path';
  const actions = template ? [download, setPath] : [setPath];
  const choice = await vscode.window.showInformationMessage(
    template
      ? 'The Noctivue language server is not installed. Download it now?'
      : 'The Noctivue language server is not installed. Set its path in settings.',
    ...actions
  );
  if (choice === download && template) {
    return downloadServer(context, template);
  }
  if (choice === setPath) {
    void vscode.commands.executeCommand(
      'workbench.action.openSettings',
      'noctivue.lsp.serverPath'
    );
  }
  return undefined;
}

async function downloadServer(
  context: vscode.ExtensionContext,
  template: string
): Promise<string | undefined> {
  const version = String(context.extension.packageJSON.version ?? '0.0.0');
  const platform = `${process.platform}-${process.arch}`;
  const url = template
    .replace(/\{version\}/g, version)
    .replace(/\{platform\}/g, platform)
    .replace(/\{exe\}/g, process.platform === 'win32' ? '.exe' : '');
  const destDir = path.join(context.globalStorageUri.fsPath, 'server');
  const destination = path.join(destDir, SERVER_BINARY);
  try {
    await vscode.window.withProgress(
      {
        location: vscode.ProgressLocation.Notification,
        title: 'Downloading Noctivue language server',
        cancellable: true
      },
      async (progress, token) => {
        const controller = new AbortController();
        token.onCancellationRequested(() => controller.abort());
        const response = await fetch(url, { signal: controller.signal });
        if (!response.ok) {
          throw new Error(`HTTP ${response.status} for ${url}`);
        }
        const bytes = Buffer.from(await response.arrayBuffer());
        await fs.promises.mkdir(destDir, { recursive: true });
        await fs.promises.writeFile(destination, bytes);
        if (process.platform !== 'win32') {
          await fs.promises.chmod(destination, 0o755);
        }
        progress.report({ message: `${bytes.length} bytes` });
      }
    );
    return destination;
  } catch (error) {
    void vscode.window.showErrorMessage(
      `Noctivue: language server download failed (${error}). ` +
        `Set 'noctivue.lsp.serverPath' or 'noctivue.lsp.serverDownloadUrl'.`
    );
    return undefined;
  }
}