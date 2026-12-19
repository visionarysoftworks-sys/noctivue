// Activation wiring only: create the output channel, status bar, client and
// commands, then start the client. Failures are reported, never thrown.
import * as vscode from 'vscode';

import { NoctivueClient } from './client';
import { registerCommands } from './commands';
import { StatusBar } from './status';

let client: NoctivueClient | undefined;

export async function activate(context: vscode.ExtensionContext): Promise<void> {
  const output = vscode.window.createOutputChannel('Noctivue Language Server', { log: true });
  context.subscriptions.push(output);

  const status = new StatusBar();
  context.subscriptions.push(status);

  client = new NoctivueClient(context, output, status);
  context.subscriptions.push(client);
  context.subscriptions.push(...registerCommands(client, output));

  try {
    await client.start();
  } catch (error) {
    // start() already reports; this is the last-resort guard that activation
    // never rejects.
    output.appendLine(
      `Noctivue activation error: ${error instanceof Error ? error.message : String(error)}`
    );
  }
}

export async function deactivate(): Promise<void> {
  const active = client;
  client = undefined;
  if (active) {
    await active.stop();
  }
}
