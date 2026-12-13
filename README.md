# pawtrail

English | [日本語](README.ja.md)

pawtrail runs the tests of a Node.js or Rust tool on Linux in a sandbox, records the file writes, network connections and started processes it observes, and checks them against an approved snapshot of what the tool does, `pawtrail.snap`, committed with the tool: which function makes which operation on which target. A difference is shown for review and accepted on the command line, so that an unintended external operation is found in code review. It needs no change to the tool's code.

It sees only what the tests make the tool do, and does not record file reads; matching its two records is approximate in places, and it is not a sandbox for running untrusted code ([Limitations](#limitations), [Trust boundary](#trust-boundary)).

```console
$ pawtrail run tests/fixtures/good
lint: 1 file(s), 1 external operation call(s), 0 problem(s)
  (the output of the tests)
# pawtrail results

**No failures**

- Records: 2 from the JS hook, 3 from strace (2 processes, 1 of them with the JS hook)
- Snapshot: 2 entries, 2 of them used in this run; external operation calls: 1
- Line coverage (all processes): 100.0% (4 / 4 lines)
- Functions: 100.0% (1 / 1), branches: - (0 / 0)
```

When the tests make an operation the snapshot does not explain, pawtrail reports it as new, numbered, with the function and line it came from, the entry that would explain it, the targets and the test names, and exits with 1, even though every test passed.

```
$ pawtrail run tests/fixtures/bad
New operations (failures: no entry of pawtrail.snap explains them): 3

| # | Site | Kind | Via | Entry target | Targets (examples) | Test (examples) | Count |
| 1 | `src/app.mts#save` (src/app.mts:6) | fs.write |  | `{tmp}/bad-*/a.txt` | {tmp}/bad-577b2y/a.txt | saves into a temporary directory | 1 |
| 2 | `src/app.mts#sneaky` (src/app.mts:11) | fs.write |  | `{home}/.pawtrail-fixture-leak` | {home}/.pawtrail-fixture-leak | does something sneaky | 1 |
| 3 | `src/app.mts#sneaky` (src/app.mts:14) | net |  | `192.0.2.1:80` | 192.0.2.1:80 | does something sneaky | 1 |

Unused entries (reported only: the tests did not reach them, or the tool no longer does this): 1

| # | Site | Kind | Via | Target | Reason |
| 4 | `src/app.mts#save` | fs.write |  | `{out}/only-here/**` | writes the output file |

| Verdict | Kind | Operation | Target | Origin | Via | Process | Test | Count |
| An attempt the sandbox denied (EROFS) | fs.write | openat | {home}/.pawtrail-fixture-leak | src/app.mts#sneaky |  | node test/check.mts | does something sneaky | 1 |
| An attempt the sandbox denied (ENETUNREACH) | net | connect | 192.0.2.1:80 | src/app.mts#sneaky |  | node test/check.mts | does something sneaky | 1 |
```

`pawtrail review` lists the same in the terminal, grouped by function; `pawtrail accept 1 --reason "…"` would add the first one to the snapshot, if it were intended.

The reports and this output are in English by default; `--lang ja` gives them in Japanese.

These outputs come from the examples in `tests/fixtures/` ([docs/reference.md](docs/reference.md#the-fixtures)).

## Install

You need:

- Linux, and Rust 1.97 or later to build. To audit a Node.js tool, its Node.js (the recording hook is plain JavaScript loaded with `--import`).
- `bwrap` (bubblewrap, with user namespaces available) and `strace`. On Debian or Ubuntu: `sudo apt-get install bubblewrap strace`.

Ubuntu 24.04 restricts unprivileged user namespaces with AppArmor, so bwrap does not work out of the box. `sudo sysctl -w kernel.apparmor_restrict_unprivileged_userns=0` lifts the restriction, but **for the whole machine**: every other program gets user namespaces back too, which widens what an exploit of a kernel bug can reach (the setting goes back on reboot). On a machine you use every day, prefer an AppArmor profile that allows only `bwrap`. On a disposable machine such as a CI runner, lifting it is fine.

There is no release yet; build from source:

```bash
cargo install --git https://github.com/deblynx/pawtrail.git --locked pawtrail   # ~/.cargo/bin/pawtrail
```

In a clone, `cargo build --release` gives `target/release/pawtrail`: one binary, with the recording hook and the report
page embedded.

## Getting started

1. Write `pawtrail.json` next to the tool: the sources, the test code and the test command
   ([the settings](docs/reference.md#pawtrailjson)).

   ```json
   { "sources": ["src"], "tests": ["test"], "command": ["node", "--test"] }
   ```

2. `pawtrail run` runs the tests in the sandbox. The first time, every operation is new.
3. `pawtrail accept --all` writes them to `pawtrail.snap`. Read it as you would read a diff, narrow the targets that are
   too wide, give the entries reasons, and commit it.
4. In CI, `pawtrail run` fails on any operation the snapshot does not explain. A new operation is fixed, or accepted
   (`pawtrail accept <n> --reason …`), and the pull request's diff shows the entry it adds.

## Commands

| Command | What it does |
|---|---|
| `lint [dir] [--json]` | Lists the external operation calls in the source (the sinks). No sandbox |
| `run [dir]` | `lint`, then runs the tests in the sandbox, records them, and checks the records against the snapshot |
| `verify [dir]` | Checks the records of the last `run` again (after a change to the snapshot or the settings). Records that are not those the run left are judged broken, a failure |
| `review [dir]` | Lists the differences the last `verify` found: numbered, grouped by function (with its signature), with the targets, the tests and the line |
| `accept <n>… [dir] [--as <pattern>] [--reason <text>]` | Adds the numbered new operations to `pawtrail.snap`, then verifies again. `--as` gives the entry a wider target pattern (it must match every target seen), `--reason` says why. `--all` accepts every new operation |
| `prune <n>… [dir]` | Removes the numbered unused entries from `pawtrail.snap`, then verifies again. `--all` removes every one |

- `dir` is the directory of `pawtrail.json` (by default the current directory).
- `--out <dir>`: where the records and the reports go (by default `<dir>/.pawtrail/`). `--report <dir>`: the reports only.
- `run` and `verify` with `--manifest <file>` compare the result with that `manifest.json`
  ([docs/provenance.md](docs/provenance.md)).
- `--lang <en|ja>` (or `PAWTRAIL_LANG=ja`): the language of the reports and of the terminal output.
- `pawtrail --version` prints the version.
- Exit codes: 0 no failures, 1 failures, 2 errors. With `--manifest`, 0 means the result was reproduced and 1 that it was not, whatever the result is: a reproduced result with failures exits with 0, so check the result too.

The numbers come from the last `verify`, and are the same in the terminal, `report.html` and the pull request comment.
`accept`, `prune` and `review` refuse them once `pawtrail.snap` has changed since that verify. `accept` and `prune`
change `pawtrail.snap` only when the records of the run are there and whole.

## The snapshot

`pawtrail.snap`, next to `pawtrail.json`, says what the tool does: one entry per line, as JSON, sorted, so that a change
is a line added or removed in a diff.

```
{"pawtrail-snapshot":1}
{"site":"<command>","kind":"exec","via":"node","target":"{node}","reason":"node --test runs the test file in a process of its own"}
{"site":"src/app.mts#save","kind":"fs.write","target":"{out}/**","reason":"writes the output file"}
```

An operation is explained by an entry with the same function (`site`), kind and `via` (the package or program it went
through), whose target pattern matches. The key is the function, not the line: edits inside a function do not change
the snapshot. Test code is not in it (its operations are judged by `allow.tests` in `pawtrail.json`). Fields, patterns
and how targets are generalized: [docs/snapshots.md](docs/snapshots.md).

## Reviewing the results

`run` and `verify` write `report.html`, `report.md`, `report.json`, `comment.md` (for a pull request) and
`manifest.json` (what the result was made from, by SHA-256, and how far to trust the run). What each holds:
[docs/reference.md](docs/reference.md#reports).

Review in this order:

1. **`pawtrail.snap` and `pawtrail.json` in the pull request's diff.** A line added to `pawtrail.snap` is a function that now makes an external operation; a line removed, one that does not any more. For a new entry: is it needed, is the target narrow, is the reason sound?
2. **The differences and the other failures.** A new operation: fix the code, or, if it is intended, accept it (`pawtrail accept <n> --reason …`), which adds the entry that step 1 then reviews. An unused entry: the tests do not reach it, or the code does not do it (`pawtrail prune <n>`).
3. **"The tool" in the list of every capture.** What actually happened, next to the reason it was allowed. Watch the rows that a broad pattern lets through (`*`, `**`).
4. **The untested external operation calls, and the coverage.** Look at the calls not reached and the lines before them that did not run, and decide whether to add tests.

## Trust boundary

pawtrail is for checking that **your own** tool's code makes no unintended external operations. It is not an isolation environment for running untrusted code (code that may be malware) safely.

- The tests can read the whole file system, the home directory included (they can write only in their temporary directory and the places `pawtrail.json` allows: [how it works](docs/reference.md#how-it-works)), so that they can read the toolchains, packages and configuration they depend on.
- The tests inherit the environment variables of the process that started pawtrail.
- So do not use it to audit untrusted code on a machine that holds secrets (cloud credentials, SSH keys, tokens). In CI, give the audit job no secrets.
- The sandbox stops writing outside the allowed places and connecting to the network outside the loopback. It does not promise to stop secrets from leaving: the tests can put what they read on standard output and standard error (kept in CI's logs), into the allowed places (the temporary directory, `writable`, the coverage and the JS hook's records), or to a server on the loopback.

To report a vulnerability, see [SECURITY.md](SECURITY.md).

## Limitations

- Only what the tests reach is recorded. The unused entries and the untested external operation calls show the gaps.
- The lint reads one file at a time, without types. A module passed as an argument, `globalThis[a computed name]` and the like are invisible to it; the records of the run make up for that.
- The JS hook can be bypassed. Matching with strace finds that as "seen only by strace".
- Matching strace with the hook is approximate: host names and IP addresses are matched by port, and the children of `rm -r` and `mkdtemp` by path prefix.
- The sandbox works per process. Misuse within what is allowed cannot be stopped.
- For Rust tools, source lines outside the directory under audit (line tables of other programs, path dependencies in a parent directory) are not taken for the tool's code. An operation with only such frames is judged as one of a process without the hook.
- Coverage and test names for Rust tools, and recording file reads, are not supported yet.

## Documentation

- [docs/design.md](docs/design.md): the design and the reasoning behind it
- [docs/snapshots.md](docs/snapshots.md): the snapshot
- [docs/reference.md](docs/reference.md): the settings, the verdicts, the reports, how it records, Rust tools
- [docs/provenance.md](docs/provenance.md): checking a result again
- [docs/architecture.md](docs/architecture.md): how the code is put together
- [CONTRIBUTING.md](CONTRIBUTING.md): building, testing, making a change

## License

Apache License 2.0. See [LICENSE](LICENSE) and [NOTICE](NOTICE).
