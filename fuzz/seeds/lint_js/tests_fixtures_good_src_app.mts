import fs from 'node:fs';
import path from 'node:path';

export function save(dir: string, name: string, text: string): void {
  fs.writeFileSync(path.join(dir, name), text);
}
