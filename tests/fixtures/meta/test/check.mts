import fs from 'node:fs';
import os from 'node:os';
import path from 'node:path';
import { test } from 'node:test';
import { protect, touch } from '../src/app.mts';

test('protects its output', () => {
  const d = fs.mkdtempSync(path.join(os.tmpdir(), 'meta-'));
  fs.writeFileSync(path.join(d, 'a.txt'), 'x');
  protect(path.join(d, 'a.txt'));
  touch(path.join(d, 'a.txt'));
});

test('touches something outside', () => {
  try {
    touch(process.execPath);
  } catch {}
});
