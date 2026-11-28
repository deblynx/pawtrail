import fs from 'node:fs';
import path from 'node:path';

export function save(dir: string, name: string, text: string): void {
  // pawtrail: fs.write {out}/** -- writes the output file
  fs.writeFileSync(path.join(dir, name), text);
}
