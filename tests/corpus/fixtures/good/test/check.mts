import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { test } from 'node:test';
import { save } from '../src/app.mts';

test('saves into a temporary directory', () => {
  const d = fs.mkdtempSync(path.join(os.tmpdir(), 'good-'));
  save(d, 'a.txt', 'x');
});
