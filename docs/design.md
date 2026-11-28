# Checking external operations mechanically (design)

English | [日本語](ja/design.md)

A way to make sure, mechanically and not by human review alone, that a tool makes no unexpected external operations (file writes, network connections, started processes). For how to use it, see the [README](../README.md); for how the code is put together, [architecture.md](architecture.md).

![Three stages, static analysis, recording inside a sandbox, and verification, stop external operations, record them, and check them against the annotations](images/pawtrail.svg)

## Ideas

- **The sandbox stops; the recording happens inside it.** Forbidding APIs by name (a denylist) is bypassed by wrappers and loopholes (`eval`, `require(variable)`, `process.binding`, ...). However many wrappers there are, everything ends in a syscall or a built-in of the runtime. That is where pawtrail stops and records.
- **Static analysis narrows the review; it does not guarantee anything.** The places that make external operations (sinks) get annotations. Annotations show up in the pull request's diff, so the review sees that external operations were added.
- **Coverage is measured both by sink and by line.** Did the tests reach every annotated sink (does it show up in the records)? pawtrail also takes the line coverage of every process (child processes and workers included), and lists the sinks not reached with the lines before them. A floor for line coverage can be a condition in CI.

## ① Static analysis (every pull request)

### pawtrail annotations

Write one on the line above the line that makes the external operation (or at the end of the same line).

```ts
// pawtrail: fs.write {tmp}/**, {cwd}/** -- replaces the output from a temporary file
fs.renameSync(tmp, dest);
```

| Part | Content |
|---|---|
| Kind | `fs.write` (create, write, delete, rename, link), `net` (connect), `exec` (start a process), `worker` (start a Worker), `addon` (load a native addon), `dynamic` (loopholes: `eval`, `new Function`, `require(variable)`, `import(variable)`, `process.binding`, ...) |
| Target patterns | Separated by `,`. Variables such as `{tmp}` (the temporary directory), `{home}` and `{node}` (the Node.js executable) are expanded. Names that mean something, such as `{repo}`, can be used too; their values in the tests are set in the settings (`vars`). `*` is one path segment, `**` any depth. For `net`, `host:port` (`127.0.0.1:*`, `github.com:443`) |
| Reason | After `--`. Required |

The lint fails on:

- a sink without an annotation (the writing functions of `node:fs`, `node:child_process`, `node:net`, `node:tls`, `node:http(s)`, `node:dgram`, `node:worker_threads`, `fetch`, `undici`);
- an annotation without a reason, or without a sink (so that old allowances do not stay behind);
- a loophole (`dynamic`) without an annotation.

### Dependencies

Inside dependencies, operations are allowed per package, not per line (`allow.dependencies` in `pawtrail.json`). Example: `undici` may use `net`. For a thorough approach, LavaMoat (JavaScript) and cackle (cargo-acl, Rust) are tools built on the same idea.

## ② Running the tests (recording inside the sandbox)

Layers, from the outside in:

| Layer | Role | Means |
|---|---|---|
| Sandbox | Stops | Network: `bwrap --unshare-net` (only the loopback is left; mock servers on the loopback work). Files: `bwrap` makes the root read-only, and only the given directories are writable |
| strace | Records (catches what the hook misses) | `strace -f` records the syscalls of the whole process tree (creating and deleting files, connections, `execve`, `clone`). It traces the tests' processes from outside the sandbox, which lives in another PID namespace, so the test code cannot change the record |
| JS hook | Records (finds the cause) | `NODE_OPTIONS=--import=<hook>` wraps `fs`, `net`, `tls`, `dgram`, `child_process`, `worker_threads` and `fetch`, and records the target, the stack, the package and the test name |

- From the stack, the JS hook takes "the first line of your own code" and "the package name of `node_modules/<pkg>/`". The test name comes from wrapping `test` of `node:test`, carried with `AsyncLocalStorage`.
- **The JS hook can be bypassed** (`process.binding`, native addons, child processes with an empty environment). So its records are compared with strace's, and "operations only strace saw" are failures.
- A child process that does not inherit the environment (for example, one started with `env: {}`) gets no JS hook. Only strace sees it.
- Rust tools have no JS hook. strace's `-k` gives the stacks, and the binary's line tables map them back to source lines, which become the origins (no coverage yet). pawtrail audits itself this way.

## ③ Verification (CI)

The verification checks the annotations and dependency allowances of ① against the two records of ②.

| Verdict | Meaning |
|---|---|
| Failure | An external operation came from a place without an annotation |
| Failure | The target was outside the annotation's patterns |
| Failure | A dependency made an operation of a kind it is not allowed |
| Failure | Some operation was seen only by strace (the JS hook was bypassed) |
| Failure | The sandbox denied an attempt (a connection to the outside, for example) |
| Reported only | A sink no test reached |

The report gives "file:line, package, test name" for every operation. Besides the failures, it lists **every capture, the allowed ones included**, next to the reason it was allowed (which annotation, which setting). For how to review it, see "Reviewing the results" in the [README](../README.md#reviewing-the-results).

## In practice

`tests/fixtures/` in the repository holds two examples shaped like Node.js tools (see the [README](../README.md#example-the-fixtures)). `bad` has three deliberate bad behaviors (a write into the home directory without an annotation, a `fetch` to the outside that slips past the lint, and an annotation too narrow for its target). All the tests pass, and the audit fails on every one of them, with the origin and the test name.

On a real Node.js tool (17 source files and 93 tests, with a child process for rendering started with an empty environment), 14 annotations brought the audit to zero failures. With four deliberate bad behaviors put in (a write into the home directory, a `fetch` to the outside that slips past the lint, a write from a child process with an empty environment, a connection from a child process without the hook), all the tests still passed, and the audit failed on all four. The annotations no test reached led to new tests, up to 100% of lines, functions and branches (which `coverage` in `pawtrail.json` can make a floor).

In CI (`.github/workflows/pawtrail.yml`), pawtrail audits itself (keeping the report as an artifact and commenting a summary on pull requests).

## Limitations

- **Only what the tests reach is recorded.** Behavior that depends on time or on the environment is invisible. The coverage of sinks shows the gaps; for targets that depend on the input, property-based testing or fuzzing helps.
- **The sandbox works per process.** Misuse within the allowed targets (sending more than intended to an allowed host, for example) cannot be stopped. Moving the parts that make external operations into a separate process with narrower allowances narrows it.
- **File reads are not annotated.** The tests can read the whole file system (and write only to the given directories). The sandbox stops writes outside the allowed places and connections to the outside; it does not stop putting what was read on standard output or into an allowed place.
- **It is not a mechanism for isolating untrusted code.** It is for finding unintended external operations of your own code. Do not audit untrusted code on a machine with secrets, or in a CI job that has been given secrets (the environment variables are inherited too).
- Matching strace with the JS hook is approximate (host names and IP addresses, the deletions of the children of an `rm -r`, ...). See the [README](../README.md) for details.
