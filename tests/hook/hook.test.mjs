// The JS hook's own tests: run under the hook (node --import=assets/hook.mjs, by tests/hook.rs), each test calls the
// wrapped functions and checks what the hook recorded, and that the wrappers change nothing for the caller.
import assert from 'node:assert/strict';
import childProcess from 'node:child_process';
import dgram from 'node:dgram';
import fs from 'node:fs';
import http from 'node:http';
import net from 'node:net';
import os from 'node:os';
import path from 'node:path';
import tls from 'node:tls';
import { test } from 'node:test';
import { Worker } from 'node:worker_threads';

const logDir = process.env.PAWTRAIL_LOG_DIR;
const tmp = fs.mkdtempSync(path.join(os.tmpdir(), 'hooktest-'));

/** The records of this process, in order */
function records() {
  return fs
    .readdirSync(logDir)
    .filter((f) => f.startsWith(`hook-${process.pid}-`))
    .flatMap((f) => fs.readFileSync(path.join(logDir, f), 'utf8').split('\n').filter(Boolean).map((l) => JSON.parse(l)));
}
/** The records made while fn runs */
async function recordedBy(fn) {
  const before = records().length;
  await fn();
  return records().slice(before);
}
const ops = (rs) => rs.map((r) => `${r.kind} ${r.op} ${r.target}`);
const refused = () => new Promise((resolve) => setTimeout(resolve, 50));

test('fs: every writing function, by path, URL, Buffer and descriptor; reads and read-only opens are not recorded', async () => {
  const f = path.join(tmp, 'a.txt');
  const rs = await recordedBy(async () => {
    assert.equal(fs.writeFileSync(f, 'x'), undefined);
    fs.appendFileSync(new URL(`file://${f}`), 'y');
    await fs.promises.writeFile(Buffer.from(path.join(tmp, 'b.txt')), 'z');
    fs.mkdirSync(path.join(tmp, 'd'));
    fs.renameSync(path.join(tmp, 'b.txt'), path.join(tmp, 'c.txt'));
    fs.copyFileSync(f, path.join(tmp, 'e.txt'));
    fs.symlinkSync(f, path.join(tmp, 'l'));
    fs.chmodSync(f, 0o644);
    fs.utimesSync(f, new Date(0), new Date(0));
    fs.readFileSync(f);
    fs.closeSync(fs.openSync(f, 'r'));
    fs.closeSync(fs.openSync(path.join(tmp, 'w.txt'), 'w'));
    fs.closeSync(fs.openSync(path.join(tmp, 'n.txt'), fs.constants.O_WRONLY | fs.constants.O_CREAT));
    const fd = fs.openSync(f, 'r');
    fs.fchmodSync(fd, 0o600);
    fs.closeSync(fd);
    await new Promise((resolve) => fs.createWriteStream(path.join(tmp, 's.txt')).end('s', resolve));
    fs.rmSync(path.join(tmp, 'd'), { recursive: true });
  });
  assert.deepEqual(ops(rs), [
    `fs.write writeFile ${f}`,
    `fs.write appendFile ${f}`,
    `fs.write writeFile ${tmp}/b.txt`,
    `fs.write mkdir ${tmp}/d`,
    `fs.write rename ${tmp}/c.txt`,
    `fs.write copyFile ${tmp}/e.txt`,
    `fs.write symlink ${tmp}/l`,
    `fs.write chmod ${f}`,
    `fs.write utimes ${f}`,
    `fs.write open ${tmp}/w.txt`,
    `fs.write open ${tmp}/n.txt`,
    `fs.write fchmod ${f}`,
    `fs.write createWriteStream ${tmp}/s.txt`,
    // the stream opens its file later, outside the call: verify takes it for a follow-up of the call
    `fs.write open ${tmp}/s.txt`,
    `fs.write rm ${tmp}/d`,
  ]);
  assert.equal(rs.find((r) => r.op === 'rename').from, `${tmp}/b.txt`);
  // the data written is not recorded, its size is not either: only the options
  assert.ok(!JSON.stringify(rs[0].params ?? []).includes('"x"'), JSON.stringify(rs[0]));
});

test('net, tls, fetch: the target of each form; a connection inside fetch carries the fetch call', async () => {
  const rs = await recordedBy(async () => {
    net.connect({ host: '127.0.0.1', port: 9 }).on('error', () => {});
    net.connect(9, '127.0.0.1').on('error', () => {});
    net.connect(9).on('error', () => {});
    net.createConnection(path.join(tmp, 'no.sock')).on('error', () => {});
    tls.connect({ host: '127.0.0.1', port: 9 }).on('error', () => {});
    await refused();
    // (port 9 is one the Fetch standard refuses outright: a local server instead)
    const server = http.createServer((_q, a) => a.end('ok'));
    await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve));
    const port = server.address().port;
    try {
      assert.equal(await (await fetch(`http://127.0.0.1:${port}/x`)).text(), 'ok');
    } finally {
      server.closeAllConnections();
      server.close();
    }
  });
  const targets = rs.filter((r) => r.kind === 'net').map((r) => `${r.op} ${r.target}`);
  for (const t of ['connect 127.0.0.1:9', 'connect localhost:9', `connect unix:${tmp}/no.sock`, 'tls.connect 127.0.0.1:9']) {
    assert.ok(targets.includes(t), `${t} in ${targets}`);
  }
  assert.ok(rs.some((r) => r.op === 'fetch' && /^127\.0\.0\.1:\d+$/.test(r.target)), 'the fetch');
  const inside = rs.find((r) => r.op === 'connect' && r.via?.op === 'fetch');
  assert.ok(inside, 'the connection of the fetch knows the fetch');
  // tls.connect opens its socket with net's connect inside: one record, not two
  assert.equal(rs.filter((r) => r.op === 'connect' && r.target === '127.0.0.1:9').length, 2);
});

test('dgram: sends name their address, connects too; a connected socket sends where it connected', async () => {
  const rs = await recordedBy(async () => {
    const s = dgram.createSocket('udp4');
    await new Promise((resolve) => s.send('x', 9, '127.0.0.1', resolve));
    await new Promise((resolve) => s.send(Buffer.from('xyz'), 0, 1, 9, '127.0.0.1', resolve));
    s.close();
    const c = dgram.createSocket('udp4');
    await new Promise((resolve) => c.connect(9, '127.0.0.1', resolve));
    await new Promise((resolve) => c.send('y', resolve));
    c.close();
  });
  assert.deepEqual(
    rs.filter((r) => r.kind === 'net').map((r) => `${r.op} ${r.target}`),
    ['dgram.send 127.0.0.1:9', 'dgram.send 127.0.0.1:9', 'dgram.connect 127.0.0.1:9'],
  );
  // judged where the socket was created: that line is first on the stack
  assert.match(rs[0].stack.split('\n')[0], /hook\.test\.mjs:\d+/);
});

test('child processes: the program, the arguments with secrets masked, the options described', async () => {
  const rs = await recordedBy(async () => {
    const r = childProcess.spawnSync('true', ['--password', 'hunter2', '--x'], { env: { ...process.env, API_TOKEN: 'abc' }, input: 'secret-stdin' });
    assert.equal(r.status, 0, 'the wrapper changes nothing');
    childProcess.execSync('true --token abcdef');
    childProcess.execFileSync('true', []);
    await new Promise((resolve) => childProcess.exec('true', resolve));
  });
  const spawned = rs.find((r) => r.op === 'spawnSync');
  assert.deepEqual(spawned.args, ['--password', '<secret>', '--x']);
  const text = JSON.stringify(rs);
  for (const secret of ['hunter2', 'abc"', 'secret-stdin', 'abcdef']) assert.ok(!text.includes(secret), `${secret} in ${text}`);
  assert.deepEqual(
    rs.filter((r) => r.kind === 'exec').map((r) => `${r.op} ${r.target}`),
    ['spawnSync true', 'execSync true', 'execFileSync true', 'exec true'],
  );
});

test('the test name reaches child processes that inherit the environment', () => {
  const out = childProcess.execFileSync(process.execPath, ['-e', 'process.stdout.write(process.env.PAWTRAIL_TEST ?? "")'], { encoding: 'utf8' });
  assert.equal(out, 'the test name reaches child processes that inherit the environment');
  const rs = records().filter((r) => r.op === 'execFileSync' && r.target === process.execPath);
  assert.equal(rs.at(-1).test, 'the test name reaches child processes that inherit the environment');
});

test('workers and native addons', async () => {
  const rs = await recordedBy(async () => {
    const w = new Worker('1', { eval: true });
    await new Promise((resolve) => w.on('exit', resolve));
    assert.throws(() => process.dlopen({ exports: {} }, path.join(tmp, 'none.node')));
  });
  assert.deepEqual(ops(rs).filter((o) => !o.startsWith('exec')), ['worker Worker <eval>', `addon dlopen ${tmp}/none.node`]);
});

test('every record names the test it ran in', () => {
  fs.writeFileSync(path.join(tmp, 't.txt'), 't');
  assert.equal(records().at(-1).test, 'every record names the test it ran in');
});

test('options are described without their secrets: headers by name, credentials and data only as given', async () => {
  const server = http.createServer((_q, a) => a.end('ok'));
  await new Promise((resolve) => server.listen(0, '127.0.0.1', resolve));
  const url = `http://127.0.0.1:${server.address().port}/x`;
  // (a relative path under a directory that can be written: the current one may be read-only, as in a sandbox)
  const cwd = process.cwd();
  process.chdir(tmp);
  const rs = await recordedBy(async () => {
    await fetch(url, { headers: { authorization: 'Bearer abcdefghijkl', 'x-plain': 'PLAIN-HEADER-VALUE' } });
    await fetch(new URL(url), { headers: new Headers({ cookie: 'c=SECRETCOOKIE' }), body: 'DATA-BODY', method: 'POST' });
    fs.writeFileSync('relative-hooktest.txt', 'x', { encoding: 'utf8', mode: 0o600 });
    fs.rmSync('relative-hooktest.txt');
    new Worker(new URL('data:text/javascript,1')).terminate();
    net.connect(path.join(tmp, 'other.sock')).on('error', () => {});
    childProcess.spawnSync('true', [], { env: { A: '1', B: '2' }, password: 'PW-1', nested: { deep: { deeper: { deepest: 1 } } }, list: [1, 'two'] });
  }).finally(() => {
    process.chdir(cwd);
    server.closeAllConnections();
    server.close();
  });
  const text = JSON.stringify(rs);
  for (const secret of ['abcdefghijkl', 'SECRETCOOKIE', 'DATA-BODY', 'PLAIN-HEADER-VALUE', 'PW-1']) assert.ok(!text.includes(secret), `${secret} in ${text}`);
  const fetched = rs.filter((r) => r.op === 'fetch');
  assert.deepEqual(fetched[0].params[1].headers, ['authorization', 'x-plain']);
  assert.deepEqual(fetched[1].params[1].headers, ['cookie']);
  assert.equal(rs.find((r) => r.op === 'writeFile').target, `${tmp}/relative-hooktest.txt`);
  assert.ok(rs.some((r) => r.kind === 'worker' && r.target.startsWith('text/javascript')), ops(rs).join('\n'));
  assert.ok(rs.some((r) => r.target === `unix:${tmp}/other.sock`));
  const spawned = rs.find((r) => r.op === 'spawnSync');
  assert.equal(spawned.params[1].env, '<2 variables>');
  assert.equal(spawned.params[1].password, '<4 characters>');
  assert.equal(spawned.params[1].nested.deep.deeper, '<…>');
});
