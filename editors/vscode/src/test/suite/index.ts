// Mocha entry point, as the standard VS Code extension template: collect the
// compiled *.test.js files under out/test/suite and run them with the tdd UI.
import * as fs from 'fs';
import * as path from 'path';
import Mocha from 'mocha';

function collectTests(directory: string, into: string[]): void {
  for (const entry of fs.readdirSync(directory, { withFileTypes: true })) {
    const full = path.join(directory, entry.name);
    if (entry.isDirectory()) {
      collectTests(full, into);
    } else if (entry.name.endsWith('.test.js')) {
      into.push(full);
    }
  }
}

export async function run(): Promise<void> {
  const mocha = new Mocha({ ui: 'tdd', color: true, timeout: 60000 });
  const files: string[] = [];
  collectTests(path.resolve(__dirname), files);
  for (const file of files) {
    mocha.addFile(file);
  }

  await new Promise<void>((resolve, reject) => {
    mocha.run((failures) =>
      failures > 0 ? reject(new Error(`${failures} test(s) failed.`)) : resolve()
    );
  });
}
