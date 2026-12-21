// Language client lifecycle.
//
// One LanguageClient for two languages (`noctivue`, `nestpkg`): the server is
// a single process that routes nestpkg files by their fixed filenames.
//
// Settings wiring:
// - `initializationOptions` and `workspace/configuration` answers carry
//   exactly the keys the server parses (`workspaceFeatures`,
//   `workspaceDiagnostics`, `workspaceMaxFiles`, `workspaceExclude`).
// - `synchronize.configurationSection` makes the client notify the server
//   (`workspace/didChangeConfiguration`) when any `noctivue.*` setting
//   changes; the server then re-pulls configuration through the middleware.
// - `noctivue.lsp.enabled` starts/stops the client; `noctivue.lsp.serverPath`
//   restarts it (re-resolving the binary); `noctivue.trace.server` updates the
//   client trace live.
//
// Every method resolves; nothing throws into activation or a command.
import * as vscode from 'vscode';
import {
  LanguageClient,
  LanguageClientOptions,
  ServerOptions,
  State,
  Trace,
  TransportKind
} from 'vscode-languageclient/node';

import {
  NoctivueSettings,
  TraceLevel,
  onDidChangeSettings,
  readSettings,
  toServerSettings
} from './config';
import { resolveServer } from './server';
import { ServerStatus, StatusBar } from './status';

/** Both languages, file and untitled schemes. */
const DOCUMENT_SELECTOR: Array<{ scheme: string; language: string }> = [
  { scheme: 'file', language: 'noctivue' },
  { scheme: 'untitled', language: 'noctivue' },
  { scheme: 'file', language: 'nestpkg' },
  { scheme: 'untitled', language: 'nestpkg' }
];

/** The same set the server registers dynamically (noctivue-lsp/src/server.rs). */
const WATCHED_FILES = ['**/*.nv', '**/*.nvpm', '**/nestpkg.lock', '**/nestpkg.workspace'];

function traceFor(level: TraceLevel): Trace {
  switch (level) {
    case 'messages':
      return Trace.Messages;
    case 'verbose':
      return Trace.Verbose;
    default:
      return Trace.Off;
  }
}

function describeError(error: unknown): string {
  return error instanceof Error ? error.message : String(error);
}

export class NoctivueClient implements vscode.Disposable {
  private client: LanguageClient | undefined;
  private stateSubscription: vscode.Disposable | undefined;
  private readonly disposables: vscode.Disposable[] = [];
  /** Serializes start/stop/restart so settings changes cannot interleave. */
  private queue: Promise<void> = Promise.resolve();

  constructor(
    private readonly context: vscode.ExtensionContext,
    private readonly output: vscode.LogOutputChannel,
    private readonly status: StatusBar
  ) {
    this.disposables.push(onDidChangeSettings((event) => void this.onSettingsChanged(event)));
  }

  /** Current server state (the same value the status bar shows). */
  state(): ServerStatus {
    return this.status.state;
  }

  start(): Promise<void> {
    return this.enqueue(() => this.startNow());
  }

  stop(): Promise<void> {
    return this.enqueue(() => this.stopNow());
  }

  /** Stop, re-resolve the server binary, start again. */
  restart(): Promise<void> {
    return this.enqueue(async () => {
      await this.stopNow();
      await this.startNow();
    });
  }

  dispose(): void {
    for (const disposable of this.disposables.splice(0)) {
      disposable.dispose();
    }
    this.stateSubscription?.dispose();
    this.stateSubscription = undefined;
  }

  private enqueue(action: () => Promise<void>): Promise<void> {
    this.queue = this.queue.then(action, action);
    return this.queue;
  }

  private async startNow(): Promise<void> {
    if (this.client) {
      return;
    }
    const settings = readSettings();
    if (!settings.lspEnabled) {
      this.status.set('stopped');
      return;
    }
    this.status.set('starting');
    let client: LanguageClient | undefined;
    try {
      const resolution = await resolveServer(this.context, settings, this.output);
      // The user may have disabled the server while the prompt was open.
      if (!resolution || !readSettings().lspEnabled) {
        this.status.set('stopped');
        return;
      }
      this.output.appendLine(
        `Starting language server (${resolution.source}): ${resolution.command}`
      );
      client = this.createClient(resolution.command, settings);
      this.client = client;
      this.wireState(client);
      await client.start();
    } catch (error) {
      this.client = undefined;
      this.stateSubscription?.dispose();
      this.stateSubscription = undefined;
      if (client) {
        // A half-started client must not keep a process around.
        await client.stop().catch(() => undefined);
      }
      this.status.set('stopped');
      const message = describeError(error);
      this.output.appendLine(`Language server failed to start: ${message}`);
      void vscode.window.showErrorMessage(`Noctivue language server failed to start: ${message}`);
      return;
    }
    try {
      await client.setTrace(traceFor(readSettings().traceServer));
    } catch (error) {
      this.output.appendLine(`Setting the trace level failed: ${describeError(error)}`);
    }
  }

  private async stopNow(): Promise<void> {
    const client = this.client;
    this.client = undefined;
    this.stateSubscription?.dispose();
    this.stateSubscription = undefined;
    if (!client) {
      this.status.set('stopped');
      return;
    }
    try {
      await client.stop();
    } catch (error) {
      this.output.appendLine(`Stopping the language server failed: ${describeError(error)}`);
    }
    this.status.set('stopped');
  }

  private wireState(client: LanguageClient): void {
    this.stateSubscription = client.onDidChangeState(({ newState }) => {
      if (newState === State.Running) {
        this.status.set('running');
      } else if (newState === State.Starting) {
        this.status.set('starting');
      } else {
        this.status.set('stopped');
      }
    });
  }

  private async onSettingsChanged(event: vscode.ConfigurationChangeEvent): Promise<void> {
    const settings = readSettings();
    if (event.affectsConfiguration('noctivue.lsp.enabled')) {
      if (settings.lspEnabled) {
        await this.start();
      } else {
        await this.stop();
      }
      return;
    }
    if (event.affectsConfiguration('noctivue.lsp.serverPath')) {
      if (settings.lspEnabled) {
        await this.restart();
      }
      return;
    }
    if (event.affectsConfiguration('noctivue.trace.server') && this.client) {
      try {
        await this.client.setTrace(traceFor(settings.traceServer));
      } catch (error) {
        this.output.appendLine(`Updating the trace level failed: ${describeError(error)}`);
      }
    }
    // Workspace-diagnostics settings need no code here: the configuration
    // section sync sends didChangeConfiguration and the server re-pulls the
    // section through the middleware below.
  }

  private createClient(command: string, settings: NoctivueSettings): LanguageClient {
    const serverOptions: ServerOptions = {
      run: { command, transport: TransportKind.stdio },
      debug: { command, transport: TransportKind.stdio }
    };
    const clientOptions: LanguageClientOptions = {
      documentSelector: DOCUMENT_SELECTOR,
      outputChannel: this.output,
      traceOutputChannel: this.output,
      synchronize: {
        fileEvents: WATCHED_FILES.map((glob) =>
          vscode.workspace.createFileSystemWatcher(glob)
        ),
        configurationSection: 'noctivue'
      },
      initializationOptions: toServerSettings(settings),
      middleware: {
        workspace: {
          // The server asks for the `noctivue` section and applies the whole
          // object it gets back. Answer with exactly the keys it parses; any
          // other requested section falls through to the default handler.
          configuration: async (params, token, next) => {
            const needsFallback = params.items.some((item) => item.section !== 'noctivue');
            const fallback = needsFallback ? await next(params, token) : [];
            const serverSettings = toServerSettings(readSettings());
            return params.items.map((item, index) => {
              if (item.section === 'noctivue') {
                return serverSettings;
              }
              return Array.isArray(fallback) ? fallback[index] : undefined;
            });
          }
        }
      }
    };
    return new LanguageClient(
      'noctivue',
      'Noctivue Language Server',
      serverOptions,
      clientOptions
    );
  }
}
