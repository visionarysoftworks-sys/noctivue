// Typed access to the `noctivue` settings section.
//
// Two shapes exist on purpose:
// - `NoctivueSettings` is what the extension itself consumes (server path,
//   download URL, trace level, ...).
// - `ServerSettings` is exactly what the language server parses from
//   `initializationOptions` and `workspace/configuration` (see
//   `WorkspaceInitOptions::parse` in noctivue-lsp/src/workspace.rs). Keys
//   outside that set are ignored by the server, so the extension never
//   sends any.
import * as vscode from 'vscode';

export const CONFIG_SECTION = 'noctivue';

export type TraceLevel = 'off' | 'messages' | 'verbose';

/** The settings the extension consumes directly. */
export interface NoctivueSettings {
  /** Gate for starting the language server at all. */
  readonly lspEnabled: boolean;
  /** Explicit server binary path; empty means auto-discovery. */
  readonly serverPath: string;
  /** Download URL template (`{version}`, `{platform}`, `{exe}`). */
  readonly serverDownloadUrl: string;
  /** Client-side LSP trace level. */
  readonly traceServer: TraceLevel;
  /** Workspace index + workspace diagnostics toggle. */
  readonly workspaceDiagnosticsEnabled: boolean;
  /** File cap for one workspace scan. */
  readonly workspaceMaxFiles: number;
  /** Extra scan excludes. */
  readonly workspaceExclude: readonly string[];
}

/**
 * The settings object the language server parses. Every key here is read by
 * `WorkspaceInitOptions::parse`; nothing else is sent.
 */
export interface ServerSettings {
  workspaceFeatures: boolean;
  workspaceDiagnostics: boolean;
  workspaceMaxFiles: number;
  workspaceExclude: string[];
}

/** Read and normalize the current settings. Never throws. */
export function readSettings(): NoctivueSettings {
  const config = vscode.workspace.getConfiguration(CONFIG_SECTION);
  const trace = config.get<string>('trace.server', 'off');
  const maxFiles = config.get<number>('diagnostics.workspace.maxFiles', 500);
  const exclude = config.get<string[]>('diagnostics.workspace.exclude', []);
  return {
    lspEnabled: config.get<boolean>('lsp.enabled', true),
    serverPath: config.get<string>('lsp.serverPath', '').trim(),
    serverDownloadUrl: config.get<string>('lsp.serverDownloadUrl', '').trim(),
    traceServer: trace === 'messages' || trace === 'verbose' ? trace : 'off',
    workspaceDiagnosticsEnabled: config.get<boolean>('diagnostics.workspace.enabled', true),
    workspaceMaxFiles:
      typeof maxFiles === 'number' && Number.isFinite(maxFiles) && maxFiles >= 1
        ? Math.floor(maxFiles)
        : 500,
    workspaceExclude: Array.isArray(exclude)
      ? exclude.filter((entry): entry is string => typeof entry === 'string')
      : []
  };
}

/**
 * Map extension settings onto the server's configuration keys.
 *
 * The one workspace toggle drives both server gates: `workspaceFeatures`
 * (index build) and `workspaceDiagnostics` (the per-request
 * `workspace/diagnostic` gate). The server documents them separately because
 * one applies at build time and the other immediately, but from the user's
 * side they are one "workspace analysis" switch.
 */
export function toServerSettings(settings: NoctivueSettings): ServerSettings {
  return {
    workspaceFeatures: settings.workspaceDiagnosticsEnabled,
    workspaceDiagnostics: settings.workspaceDiagnosticsEnabled,
    workspaceMaxFiles: settings.workspaceMaxFiles,
    workspaceExclude: [...settings.workspaceExclude]
  };
}

/** Subscribe to changes under the `noctivue` section. */
export function onDidChangeSettings(
  listener: (event: vscode.ConfigurationChangeEvent) => void
): vscode.Disposable {
  return vscode.workspace.onDidChangeConfiguration((event) => {
    if (event.affectsConfiguration(CONFIG_SECTION)) {
      listener(event);
    }
  });
}
