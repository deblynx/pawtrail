# Checking external operations mechanically (design)

English | [日本語](ja/design.md)

A way to make sure, mechanically and not by human review alone, that a tool makes no unexpected external operations (file writes, network connections, started processes). For how to use it, see the [README](../README.md); for how the code is put together, [architecture.md](architecture.md).

![Three stages, static analysis, recording inside a sandbox, and verification, stop external operations, record them, and check them against the snapshot](images/pawtrail.svg)

## Ideas

- **The sandbox stops; the recording happens inside it.** Forbidding APIs by name (a denylist) is bypassed by wrappers and loopholes (`eval`, `require(variable)`, `process.binding`, ...). However many wrappers there are, everything ends in a syscall or a built-in of the runtime. That is where pawtrail stops and records.
- **What the tool does is a file reviewed like code.** A snapshot (`pawtrail.snap`) lists which function of the tool makes which external operation on which target. A run that does something the snapshot does not say fails; accepting it changes the snapshot, so the pull request's diff shows that an external operation was added, by which function. The tool's code carries nothing of pawtrail's ([snapshots.md](snapshots.md)).
- **Static analysis narrows the review; it does not guarantee anything.** The lint lists the places that may make external operations (sinks); the report shows the sinks of functions with no entry, code that may do what the tests never did.
- **Coverage is measured both by sink and by line.** pawtrail takes the line coverage of every process (child processes and workers included), and lists the sinks not reached with the lines before them. A floor for line coverage can be a condition in CI.

## ① The snapshot and static analysis (every pull request)

### The snapshot

`pawtrail.snap`, committed with the tool, says what the tool does, one entry per line:

```
{"site":"src/app.mts#save","kind":"fs.write","target":"{out}/**","reason":"writes the output file"}
```

| Field | Content |
|---|---|
| Site | The function of the tool, by its file and qualified name: the key is the function, not the line, so edits inside it change nothing. `<runtime>` for an operation no frame of the tool made, `<command>` for a process the tool did not start |
| Kind | `fs.write` (create, write, delete, rename, link), `net` (connect), `exec` (start a process), `worker` (start a Worker), `addon` (load a native addon), `dynamic` (loopholes) |
| Via | The package the operation started in, or the program of a process without the JS hook that the function started |
| Target pattern | Variables such as `{tmp}` (the temporary directory), `{home}` and `{node}` (the Node.js executable) are expanded. Names that mean something, such as `{repo}`, can be used too; their values in the tests are set in the settings (`vars`). `*` is one path segment, `**` any depth. For `net`, `host:port` (`127.0.0.1:*`, `github.com:443`) |
| Reason | Why, written by whoever accepted it |

The first snapshot is every operation the tests made (`pawtrail accept --all`); after that, each new operation is accepted, with a reason, or fixed. The targets of new entries are generalized so that what varies from run to run (temporary names, process ids, ports) does not change the snapshot.

### Static analysis

The lint lists the sinks: the writing functions of `node:fs`, `node:child_process`, `node:net`, `node:tls`, `node:http(s)`, `node:dgram`, `node:worker_threads`, `fetch`, `undici`, and the loopholes (`dynamic`: `eval`, `new Function`, `require(variable)`, `import(variable)`, `process.binding`, ...); for Rust, the standard library's operations, HTTP crates and raw system calls. A sink no test made and no entry covers is reported as an untested external operation call: code that may make an operation the tests never made.

### Dependencies

Inside dependencies, operations are judged per package and per function that called it (`via` in the entry): `undici` may connect when `fetchAll` calls it. For a thorough approach inside dependencies, LavaMoat (JavaScript) and cackle (cargo-acl, Rust) are tools built on the same idea.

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

The verification checks the two records of ② against the snapshot of ①.

| Verdict | Meaning |
|---|---|
| Failure | A new operation: no entry explains it (another function, kind, package or program, or a target outside the pattern); this includes operations seen only by strace (the JS hook was bypassed) |
| Failure | Test code outside `allow.tests` |
| Failure | The sandbox denied an attempt (a connection to the outside, for example) |
| Reported only | An entry no operation matched |
| Reported only | An untested external operation call (no test made it, and no entry covers it) |

The report gives "function, line, package, test name" for every operation, and numbers the new operations and the unused entries, which `pawtrail accept` and `pawtrail prune` take. Besides the failures, it lists **every capture, the allowed ones included**, next to the reason it was allowed (the snapshot, a setting). For how to review it, see "Reviewing the results" in the [README](../README.md#reviewing-the-results).

## In practice

`tests/fixtures/` in the repository holds examples shaped like Node.js tools, each with its snapshot (see the [README](../README.md#example-the-fixtures)). `bad` has three deliberate bad behaviors (a write into the home directory, a `fetch` to the outside that slips past the lint, and a snapshot too narrow for its write). All the tests pass, and the audit fails on every one of them, with the function and the test name.

On a real Node.js tool (17 source files and 93 tests, with a child process for rendering started with an empty environment), 14 annotations, the mechanism the snapshot replaced, brought the audit to zero failures. With four deliberate bad behaviors put in (a write into the home directory, a `fetch` to the outside that slips past the lint, a write from a child process with an empty environment, a connection from a child process without the hook), all the tests still passed, and the audit failed on all four. The annotations no test reached led to new tests, up to 100% of lines, functions and branches (which `coverage` in `pawtrail.json` can make a floor).

In CI (`.github/workflows/pawtrail.yml`), pawtrail audits itself (keeping the report as an artifact and commenting a summary on pull requests).

## Limitations

- **Only what the tests reach is recorded.** Behavior that depends on time or on the environment is invisible. The coverage of sinks shows the gaps; for targets that depend on the input, property-based testing or fuzzing helps.
- **The sandbox works per process.** Misuse within the allowed targets (sending more than intended to an allowed host, for example) cannot be stopped. Moving the parts that make external operations into a separate process with narrower allowances narrows it.
- **File reads are not recorded.** The tests can read the whole file system (and write only to the given directories). The sandbox stops writes outside the allowed places and connections to the outside; it does not stop putting what was read on standard output or into an allowed place.
- **It is not a mechanism for isolating untrusted code.** It is for finding unintended external operations of your own code. Do not audit untrusted code on a machine with secrets, or in a CI job that has been given secrets (the environment variables are inherited too).
- Matching strace with the JS hook is approximate (host names and IP addresses, the deletions of the children of an `rm -r`, ...). See the [README](../README.md) for details.
