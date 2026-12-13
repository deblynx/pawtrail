import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { test } from 'node:test';
import { save, sneaky } from '../src/app.mts';

test('saves into a temporary directory', () => {
  const d = fs.mkdtempSync(path.join(os.tmpdir(), 'bad-'));
  save(d, 'a.txt', 'x');
});

test('does something sneaky', async () => {
  await sneaky();
});
