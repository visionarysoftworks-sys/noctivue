// Contributed commands. Registered for the extension's whole lifetime so
// `noctivue.showOutput` also works while the server is disabled or stopped.
import * as vscode from 'vscode';

import { NoctivueClient } from './client';

export function registerCommands(
  client: NoctivueClient,
  output: vscode.OutputChannel
): vscode.Disposable[] {
  return [
    vscode.commands.registerCommand('noctivue.restartServer', () => client.restart()),
    vscode.commands.registerCommand('noctivue.showOutput', () => output.show())
  ];
}
