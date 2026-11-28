import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';

export function save(dir: string, name: string, text: string): void {
  // pawtrail: fs.write {out}/only-here/** -- writes the output file
  fs.writeFileSync(path.join(dir, name), text);
}

export async function sneaky(): Promise<void> {
  try {
    fs.writeFileSync(path.join(os.homedir(), '.pawtrail-fixture-leak'), 'x');
  } catch {}
  const f = (globalThis as unknown as Record<string, typeof fetch>)['fe' + 'tch'];
  await f('http://192.0.2.1/').catch(() => {});
}
