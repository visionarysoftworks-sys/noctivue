// Activation wiring only: create the output channel, status bar, client and
// commands, then start the client. Failures are reported, never thrown.
import * as vscode from 'vscode';

import { NoctivueClient } from './client';
import { registerCommands } from './commands';
import { ServerStatus, StatusBar } from './status';

/**
 * What `activate` returns to other extensions and to the smoke tests: a
 * read-only view of the language-client lifecycle, never the client itself.
 */
export interface NoctivueApi {
  /** Current language-client state: starting, running or stopped. */
  clientState(): ServerStatus;
}

let client: NoctivueClient | undefined;

export async function activate(context: vscode.ExtensionContext): Promise<NoctivueApi> {
  const output = vscode.window.createOutputChannel('Noctivue Language Server', { log: true });
  context.subscriptions.push(output);

  const status = new StatusBar();
  context.subscriptions.push(status);

  const activeClient = new NoctivueClient(context, output, status);
  client = activeClient;
  context.subscriptions.push(activeClient);
  context.subscriptions.push(...registerCommands(activeClient, output));

  try {
    await activeClient.start();
  } catch (error) {
    // start() already reports; this is the last-resort guard that activation
    // never rejects.
    output.appendLine(
      `Noctivue activation error: ${error instanceof Error ? error.message : String(error)}`
    );
  }

  return {
    clientState: () => activeClient.state()
  };
}

export async function deactivate(): Promise<void> {
  const active = client;
  client = undefined;
  if (active) {
    await active.stop();
  }
}
