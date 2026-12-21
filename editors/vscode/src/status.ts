// Status bar item for the language server state.
//
// Clicking it runs `noctivue.showOutput`, which is registered for the whole
// extension lifetime (also when the server is disabled), so the item is
// always actionable.
import * as vscode from 'vscode';

export type ServerStatus = 'starting' | 'running' | 'stopped';

const PRESENTATION: Record<ServerStatus, { icon: string; tooltip: string }> = {
  starting: { icon: '$(sync~spin)', tooltip: 'Noctivue language server is starting' },
  running: { icon: '$(check)', tooltip: 'Noctivue language server is running' },
  stopped: { icon: '$(circle-slash)', tooltip: 'Noctivue language server is stopped' }
};

export class StatusBar implements vscode.Disposable {
  private readonly item: vscode.StatusBarItem;
  private current: ServerStatus = 'stopped';

  constructor() {
    this.item = vscode.window.createStatusBarItem(
      'noctivue.status',
      vscode.StatusBarAlignment.Left,
      100
    );
    this.item.name = 'Noctivue';
    this.item.command = 'noctivue.showOutput';
    this.set('stopped');
  }

  /** The last status shown; read by the extension API for tests. */
  get state(): ServerStatus {
    return this.current;
  }

  set(status: ServerStatus): void {
    this.current = status;
    const { icon, tooltip } = PRESENTATION[status];
    this.item.text = `${icon} Noctivue`;
    this.item.tooltip = `${tooltip} - click to show the output`;
    this.item.show();
  }

  dispose(): void {
    this.item.dispose();
  }
}
