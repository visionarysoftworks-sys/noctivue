// Language-server discovery and download.
//
// Order (first hit wins):
//   1. `noctivue.lsp.serverPath`
//   2. bundled `bin/<platform>-<arch>/noctivue-lsp[.exe]`
//   3. development checkout `target/release` then `target/debug`
//   4. a copy previously downloaded into the extension's global storage
//   5. a prompt: Download / Set Path
//
// Dependency-free: node's fs/path plus the global fetch available on the
// Node runtime VS Code ships (>= 18).
import * as fs from 'node:fs';
import * as path from 'node:path';
import * as vscode from 'vscode';

import { NoctivueSettings } from './config';

export const SERVER_BINARY = process.platform === 'win32' ? 'noctivue-lsp.exe' : 'noctivue-lsp';

export type ServerSource = 'configured' | 'bundled' | 'development' | 'downloaded';

export interface ServerResolution {
  readonly command: string;
  readonly source: ServerSource;
}

function firstExisting(candidates: readonly string[]): string | undefined {
  return candidates.find((candidate) => {
    try {
      return fs.existsSync(candidate);
    } catch {
      return false;
    }
  });
}

/** Server shipped inside the VSIX, per platform/arch. */
export function bundledServerPath(context: vscode.ExtensionContext): string | undefined {
  return firstExisting([
    path.join(context.extensionPath, 'bin', `${process.platform}-${process.arch}`, SERVER_BINARY)
  ]);
}

/**
 * Cargo target directory when the extension runs from this checkout
 * (`editors/vscode` -> repo root). Release first: a stale debug binary must
 * never shadow the tested release build.
 */
export function developmentServerPath(context: vscode.ExtensionContext): string | undefined {
  const projectRoot = path.dirname(path.dirname(context.extensionPath));
  return firstExisting([
    path.join(projectRoot, 'target', 'release', SERVER_BINARY),
    path.join(projectRoot, 'target', 'debug', SERVER_BINARY)
  ]);
}

/** Server downloaded on first run into global storage. */
export function downloadedServerPath(context: vscode.ExtensionContext): string | undefined {
  return firstExisting([
    path.join(context.globalStorageUri.fsPath, 'server', SERVER_BINARY)
  ]);
}

/**
 * Resolve the server executable, prompting (and optionally downloading) when
 * nothing is found. Returns `undefined` when the user declines or a download
 * fails; callers treat that as "stay stopped", never as an error to throw.
 */
export async function resolveServer(
  context: vscode.ExtensionContext,
  settings: NoctivueSettings,
  output: vscode.OutputChannel
): Promise<ServerResolution | undefined> {
  if (settings.serverPath) {
    if (fs.existsSync(settings.serverPath)) {
      return { command: settings.serverPath, source: 'configured' };
    }
    output.appendLine(
      `Configured server path does not exist: ${settings.serverPath} (continuing auto-discovery)`
    );
    void vscode.window.showWarningMessage(
      `Noctivue: configured server path does not exist: ${settings.serverPath}`
    );
  }

  const bundled = bundledServerPath(context);
  if (bundled) {
    return { command: bundled, source: 'bundled' };
  }
  const development = developmentServerPath(context);
  if (development) {
    return { command: development, source: 'development' };
  }
  const downloaded = downloadedServerPath(context);
  if (downloaded) {
    return { command: downloaded, source: 'downloaded' };
  }

  return promptForServer(context, settings, output);
}

async function promptForServer(
  context: vscode.ExtensionContext,
  settings: NoctivueSettings,
  output: vscode.OutputChannel
): Promise<ServerResolution | undefined> {
  const download = 'Download';
  const setPath = 'Set Path';
  const canDownload = settings.serverDownloadUrl.length > 0;
  const actions = canDownload ? [download, setPath] : [setPath];
  const choice = await vscode.window.showInformationMessage(
    'The Noctivue language server is not installed.',
    ...actions
  );

  if (choice === download && canDownload) {
    const command = await downloadServer(context, settings.serverDownloadUrl, output);
    return command ? { command, source: 'downloaded' } : undefined;
  }
  if (choice === setPath) {
    await vscode.commands.executeCommand(
      'workbench.action.openSettings',
      'noctivue.lsp.serverPath'
    );
  }
  return undefined;
}

/**
 * Download the server into global storage. Shows a cancellable progress
 * notification; cancellation aborts the fetch. Returns the binary path, or
 * `undefined` on failure/cancel (an error message is shown, nothing throws).
 */
export async function downloadServer(
  context: vscode.ExtensionContext,
  template: string,
  output: vscode.OutputChannel
): Promise<string | undefined> {
  const version = String(context.extension.packageJSON.version ?? '0.0.0');
  const platform = `${process.platform}-${process.arch}`;
  const url = template
    .replace(/\{version\}/g, version)
    .replace(/\{platform\}/g, platform)
    .replace(/\{exe\}/g, process.platform === 'win32' ? '.exe' : '');

  const destination = path.join(context.globalStorageUri.fsPath, 'server', SERVER_BINARY);
  const temporary = `${destination}.download`;

  try {
    await vscode.window.withProgress(
      {
        location: vscode.ProgressLocation.Notification,
        title: 'Downloading Noctivue language server',
        cancellable: true
      },
      async (progress, token) => {
        const controller = new AbortController();
        const cancellation = token.onCancellationRequested(() => controller.abort());
        try {
          output.appendLine(`Downloading language server from ${url}`);
          const response = await fetch(url, { signal: controller.signal });
          if (!response.ok) {
            throw new Error(`HTTP ${response.status} ${response.statusText} for ${url}`);
          }
          const bytes = Buffer.from(await response.arrayBuffer());
          if (token.isCancellationRequested) {
            throw new Error('cancelled');
          }
          await fs.promises.mkdir(path.dirname(destination), { recursive: true });
          await fs.promises.writeFile(temporary, bytes);
          await fs.promises.rename(temporary, destination);
          if (process.platform !== 'win32') {
            await fs.promises.chmod(destination, 0o755);
          }
          progress.report({ message: `${bytes.length} bytes` });
          output.appendLine(`Language server saved to ${destination} (${bytes.length} bytes)`);
        } finally {
          cancellation.dispose();
        }
      }
    );
    return destination;
  } catch (error) {
    await fs.promises.rm(temporary, { force: true }).catch(() => undefined);
    const message = error instanceof Error ? error.message : String(error);
    output.appendLine(`Language server download failed: ${message}`);
    if (message !== 'cancelled') {
      void vscode.window.showErrorMessage(
        `Noctivue: language server download failed (${message}). ` +
          'Set noctivue.lsp.serverPath or noctivue.lsp.serverDownloadUrl.'
      );
    }
    return undefined;
  }
}
