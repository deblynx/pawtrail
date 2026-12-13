// Shapes of code for the classification (tests/golden.rs): each kind of statement the rules tell apart
import fs from 'node:fs';

const cache: Record<string, number> = {};

export function check(name: string, size: number): number {
  if (!name) {
    throw new Error('a name is needed');
  }
  if (size < 0) {
    throw new RangeError(`size ${size} is below 0`);
  }
  return size;
}

export function forget(name: string): void {
  delete cache[name];
}

export function nothing(): void {}

export async function save(dir: string, rows: string[]): Promise<number> {
  let n = 0;
  for (const r of rows) {
    if (!r) continue;
    n += 1;
    await Promise.resolve();
  }
  fs.writeFileSync(`${dir}/rows.txt`, rows.join('\n'));
  cache[dir] = n;
  return n;
}

export class Store {
  items = new Map<string, number>();
  add(k: string): void {
    this.items.set(k, (this.items.get(k) ?? 0) + 1);
  }
  get size(): number {
    return this.items.size;
  }
}
