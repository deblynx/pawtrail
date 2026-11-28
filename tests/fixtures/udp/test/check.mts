import { test } from 'node:test';
import { ping, pingConnected } from '../src/app.mts';

test('local ping', async () => {
  await ping(9, '127.0.0.1');
});

test('outside ping', async () => {
  await ping(9, '192.0.2.9');
});

test('outside ping, connected', async () => {
  await pingConnected(9, '192.0.2.10');
});
