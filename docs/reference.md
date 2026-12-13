# Reference

English | [日本語](ja/reference.md)

The settings, the verdicts, the reports, and how pawtrail records and judges. For how to use it, see the
[README](../README.md); for the snapshot, [snapshots.md](snapshots.md); for checking a result again,
[provenance.md](provenance.md).

## pawtrail.json

```jsonc
{
  "sources": ["src"],                 // the tool's sources (lint, coverage, and the functions of the sites)
  "tests": ["test"],                  // test code (operations from here are judged by allow.tests)
  "command": ["node", "--test", "test/**/*.test.mts"],  // the command run in the sandbox
  "env": { "X": "{hosttmp}/x" },      // environment variables added to the command
  "writable": [],                     // more directories the sandbox can write (created if missing)
  "vars": { "repo": "{tmp}/*" },      // names used in patterns, and their values in the tests
  "allow": {
    "tests": { "fs.write": ["{tmp}/**"] }     // operations from the test code
  },
  "snapshot": {
    "generalize": [["/cache/[0-9a-f]+$", "/cache/*"]]  // the tool's own rules for the targets of new entries: a regex and its replacement
  },
  "ignore": { "fs.write": ["/dev/**"] },      // operations not reported
  "coverage": { "lines": 100, "functions": 100, "branches": 90 }  // floors (%); below them is a failure. None by default
}
```

The parent process of `node --test` (the test runner) does not get the recording hook from `--import`: the child
processes it starts are an entry of `<command>` with `via` `node` (`exec {node}`).

## Verdicts

| Verdict | Failure? | Meaning |
|---|---|---|
| A new operation | failure | No entry of the snapshot explains it: another function, kind, package or program, or a target outside the entry's pattern. That includes an operation of the runtime with no frame of your code (`<runtime>`; follow-ups such as the deletions of the children of an `rm -r` excepted), a syscall that strace saw in a process with the JS hook but no record of the hook explains (the hook was bypassed: "seen only by strace"), and an operation of a process without the JS hook (a child started with an empty environment, for example; put to the function that started it, with "started by") |
| Test code outside allow.tests | failure | |
| An attempt the sandbox denied | failure | `EROFS`, `EACCES`, `EPERM` (writes), `ENETUNREACH` and the like (connections) |
| No or broken records of the run | failure | strace's record or the exit status is missing, the test command did not start, the recording self-check did not see one of its steps, or the records are not those the run left (`run.json` keeps their hashes: a log cut short, a file lost; a `run.json` missing, cut short or without the hashes counts too). Nothing was audited, so this is never "no failures" |
| The test command failed | failure | |
| Coverage has floors but could not be measured | failure | `coverage` has floors, but no file of `sources` got coverage (Node.js did not run, a Rust-only tool, broken coverage files, or only other scripts' coverage) |
| Coverage below the floor | failure | Only when `lines`, `functions` or `branches` is set in `coverage` |
| A malformed coverage exclusion | failure | A `// coverage: ignore` without a reason (after ` -- `), or a `start` without a `stop` (or the reverse) |
| An entry no operation matched | reported only | The tests did not reach it this time, or the code does not do it (`pawtrail prune`) |
| An untested external operation call: no test reached the line | reported only | The call's line did not run. `dynamic` is judged by line coverage only |
| An untested external operation call: the line ran, but the operation did not happen | reported only | An operation in a process without the hook, for example, or a call that made none |

## Reports

The output goes to `--out` (by default `<dir>/.pawtrail/`): `report.html`, `report.md` and `report.json` (`snapshot`,
`summary`, `findings`, `entries`, `captures`, `coverage`, `manifest`; the rows of failures and operations also hold the
list of calls, `calls`), and a short summary for a pull request comment, `comment.md`. They are written again on every
`run`, `verify`, `accept` and `prune`. `--report <dir>` writes them elsewhere.

`manifest.json` says what the result was made from, by SHA-256, and how far to trust the run: the recording self-check,
the coverage, how many of the tool's operations were tied to a function (not `<runtime>` or `<command>`), the processes
with and without the JS hook, the entries seen. Both are at the top of `report.md`, in the comment and in the "Trust"
tab ([provenance.md](provenance.md)).

### report.html

A single page that uses no network (the data is embedded); it only shows, the snapshot is changed in the terminal. Tables
sort by their column headings and filter with the menus and the search box above them.

| Tab | What it shows |
|---|---|
| Differences | The new operations (numbered, with the function, its signature on hover, the line, the entry each would add, the targets and the tests; a click opens all its calls), and the unused entries |
| Other verdicts | The other failures, and the untested external operation calls |
| Snapshot | Every entry of `pawtrail.snap`, with how many operations of the run it explained |
| Trust | How far to trust the run, and the hashes of `manifest.json` (inputs, records, programs, what the result digest is made of) |
| Observed operations | Every operation, allowed or not, with the verdict and the reason. Filters: verdict, part (the tool / the test code), kind, record (JS / strace), reason. Targets and test names show up to 3 examples ("and N more"); a click on the row or ▸ opens all calls (counted by target, test and arguments, up to 1000 per row). Sorting and opening are buttons, so the keyboard works (Tab, Enter, Space) |
| Exclusions | What the lines excluded from coverage actually do (the code), the reason for the exclusion, and the classification. Filters: classification, file, reason for the classification |
| Coverage | Lines, functions and branches per file, and the code that never ran. Choosing a file shows its source with reached / not reached / excluded, and the external operations over it ("Only what matters" narrows it to what is around them) |

### report.md

The same in text:

0. **How far to trust this run**: the self-check, the coverage, where the operations came from, the processes, the snapshot, the machine, the programs, and the digests of the records, the inputs and the result.
1. **Differences from the snapshot**: the new operations (failures) and the unused entries (reported only), numbered, with the commands that accept or remove them.
2. **Other failures**: per verdict, with the origin, `via` (package or program), process, test name and count. One failure is enough for exit code 1.
3. **Untested external operation calls**: calls in the code that may make an external operation, which no test made and no entry covers: never reached (candidates for new tests), or reached without the operation happening (in a process without the hook, for example).
4. **Coverage**: the coverage of all processes (child processes and workers included) merged. Per file: the share of lines, functions and branches, the sinks not reached, and the lines not reached. Then **the code that never ran**: functions never called and branches never taken (if/else, ?:, the right side of && || ??, catch, ...), with the location and the first line of the code (only the outermost ones). Last, the excluded lines and their reasons.
5. **The snapshot**: every entry, with how many operations of the run it explained.
6. **Every capture**: every recorded external operation, allowed ones included, next to the **reason** it was allowed. Split into "the tool" and "the test code" (per file, folded).

The code that never ran and the excluded lines get a **classification** by generic static rules that look only at the
shape of the code (`src/classify.rs`, the first rule that matches wins). The code that never ran is sorted from "high";
review "high" and "check" first.

| Classification | Rule |
|---|---|
| high | contains a sink or a loophole (eval, vm, ...) |
| check | contains a call (outside a throw), a change to outer state (`this.x =`, `obj.k =`, `delete`), a loop, `await`, or `new` (other than of an Error) |
| low | anything else: returns a value (`return undefined`, `? 'a' : 'b'`, `?? 0`), only controls flow (`break`, `continue`, `return`), only throws, only local variables, empty |

The columns of the captures:

| Column | Meaning |
|---|---|
| Verdict, Reason | For `allowed`: `pawtrail.snap` (an entry explained it), or the setting (`allow.tests`, `ignore`), or a follow-up of an earlier operation. For a failure: the verdict |
| Record | `JS` (recorded by the JS hook, with a stack) or `strace` (the syscall only) |
| Origin | The function of your code (`file#function`), with the line; `<runtime>` (no frame of your code), `<command>` (a process your code did not start); the file, for test code. For a process without the JS hook, the line of the code that started it too |
| Via | The package the operation started in, or the program of a process without the JS hook |
| Count, strace | How many times it was recorded, and for how many of the JS calls strace also saw the syscall behind it (a `mkdir -p` of a directory that already existed, and `dlopen`, do not show up in strace) |

In `tests/fixtures/good`, "the tool" has two rows:

```
| Verdict | Reason | Record | Kind | Operation | Target (examples) | Origin | Via | Process | Test (examples) | Count | strace |
| allowed | pawtrail.snap | strace | exec | execve | /usr/bin/node | <command> | node | node test/check.mts |  | 1 |  |
| allowed | pawtrail.snap | JS | fs.write | writeFile | {tmp}/good-3Qwl7k/a.txt | src/app.mts#save |  |  | saves into a temporary directory | 1 | 1 |
```

### In CI

In this repository's CI (`.github/workflows/pawtrail.yml`), pawtrail audits itself and does four things with the report:

- puts `report.md` in the job summary;
- keeps the whole report, `manifest.json` and the records as an artifact (`pawtrail-report`; the records are not masked, so a workflow that copies this one keeps secrets out of its tests' arguments or keeps only the reports);
- signs `manifest.json` with GitHub's artifact attestations, in a job of its own, in a public repository ([provenance.md](provenance.md));
- comments `comment.md` and a link to the HTML report on pull requests from the same repository. There is one comment, updated on every run.

The comment is written by a job of its own, separate from the job that runs the tests: the job that runs the pull
request's code never holds a token that can write. Pull requests from forks get no comment.

## How it works

- **Sandbox**: `strace … -- bwrap --ro-bind / / --bind <out>/hook --bind <out>/coverage --bind <tmp> <tmp> --unshare-net --unshare-pid -- <command>`. The file system is read-only; only the JS hook's records, the coverage output, a `TMPDIR` created for each run in the OS's temporary directory (`pawtrail-tmp-*`), and `writable` can be written. The network is the loopback only. `TMPDIR` is not put in the output directory (usually inside the repository under audit), because the "repositories" that tests create in their temporary directory would then see the real repository around them.
- **Recording self-check**: before the tests, `run` runs a probe in the same sandbox under the same strace. It writes, changes a mode (by path and through a descriptor), renames, removes, tries to write where the sandbox denies it, connects, sends a datagram and starts a process; for a tool with JavaScript sources, Node with the JS hook writes a file too. Each must show up in the probe's records (`<out>/probe/`). What does not is a failure ("No or broken records of the run", naming the steps), so a strace whose output pawtrail cannot read, a sandbox that does not deny, or a hook that does not load fails the run on any machine instead of passing quietly.
- **Protecting the records**: strace traces bwrap and everything under it from outside the sandbox. The tests' processes live in another PID namespace and cannot see strace (they cannot write to its log through `/proc/<pid>/fd`), and the output directory is read-only to them, so they cannot change strace's record, the exit status, or where the temporary directory is. bwrap's own operations (the `mkdir` of its setup, for example) are left out of the record, and the PIDs inside the namespace that the JS hook records are mapped to strace's PIDs, which `strace --pidns-translation` adds to the return value of `clone`. The JS hook's records and the coverage are written from inside the tests' processes, so the test code can change them. The verdicts rest on strace's record; the JS hook adds the stacks and the test names (a syscall that the hook's records do not explain fails as "seen only by strace").
- **Deleting the output directory**: `run` deletes the output directory and creates it again. It deletes only a directory `run` made its own (marked with `.pawtrail-out`, which only `run` writes) or an empty directory: a non-empty directory without the mark is refused and left as it is, whatever its files are called (another tool's `coverage/` looks like pawtrail's). It also refuses the directory under audit, a directory containing it, the home directory, the temporary directory, and anything inside `writable`. The temporary directory of the previous run is deleted only if, after resolving `..` and links, it is a `pawtrail-tmp-*` directly in the OS's temporary directory. `--out` without a value is an error (an empty string is never taken for the current directory).
- **strace**: `strace -f -y` records creating, deleting and renaming files, changing their metadata (mode, owner, times, extended attributes; also through a descriptor opened read-only), `connect`, `sendto`, `sendmsg` and `sendmmsg` (with the address of each message: UDP), `execve` and `clone`. io_uring does operations without syscalls of their own, which strace could not see, so strace makes every `io_uring_setup` fail (as on a kernel without io_uring): programs fall back to plain syscalls, as libuv does. Threads are folded into their process with `clone(CLONE_THREAD)`, and child processes are tied to their parent. `EINPROGRESS` from a non-blocking `connect` counts as a connection. How a syscall is matched to a JS hook record depends on the operation (`mkdtemp`: the directory it created; recursive `rm`/`cp`: what is under it; `mkdir -p`: the parents; otherwise the same path).
- **JS hook** (`assets/hook.mjs`): loaded into every Node.js process that inherits the environment, with `NODE_OPTIONS=--import=…`. It wraps the writing functions of `fs` (with `fchmod`, `fchown`, `futimes`, `ftruncate`, whose target is the descriptor's path), `net.Socket#connect`, `tls.connect`, `dgram` (UDP: `connect` and `send`), `fetch`, `child_process`, `Worker` and `process.dlopen`, and records the targets and the stacks. It wraps `test`/`it` of `node:test` to carry the test name with `AsyncLocalStorage`, and passes it to child processes in an environment variable. It only calls the original functions with the same arguments; it does not change what they do.
- **Recording the arguments**: the arguments of the calls in the report are recorded so that secrets are not kept. Environment variables and headers: names only. Data, the standard input of child processes (`input`), and options for credentials, keys and certificates: only that they were passed. Secrets inside strings (private keys, tokens of the major services, `Bearer …`, named values such as `token=…`, the value after an option such as `--password VALUE`, passwords in URLs) are replaced with `<secret>`. A value is hidden as far as the shell reads it as one word (quoted or escaped values such as `'a b'`, `"a b"`, `a\ b` included), and the value after a secret option is hidden even when it starts with `-`. The same rules apply to the JS hook's records and to strace's arguments (also to the command lines that describe processes). strace's arguments are decoded string by string before they are hidden, then cut to 300 characters; a string that was cut short is dropped, since the rest cannot be checked. The test command in `manifest.json` and the reports is masked the same way, and compared by the hash of the command as configured. This works by patterns, so a secret without a known shape (just a long random string) can remain. The records themselves (`strace.log`, `hook/`, `coverage/`) are what the processes did, not masked: share the reports, not the records (a public repository's workflow artifacts can be downloaded by anyone).
- **Coverage**: every process in the sandbox gets `NODE_V8_COVERAGE`, and V8's output is merged into the coverage of `sources` (code counts as reached if any process ran it). Branches are V8's blocks; the empty ranges V8 adds after a `return` and the like (only white space, brackets or comments) are not counted. A child process started with an empty environment does not get it, so the tool under audit has to pass it on: for example, set an environment variable (`MYTOOL_COVERAGE_DIR`, say) to `{coverage}` with `env` in the settings, and have the tool pass it to the child's `NODE_V8_COVERAGE` when it is set. Node.js 22 writes no coverage for a process run with `--permission`, so to get the coverage of such a child, leave `--permission` out in the tests (the outer sandbox remains).
- **UDP**: the hook keeps the stack of each socket's creation and records its `connect` and `send` with that stack first: they are the operations of the function that created the socket.
- **Sites**: from a stack, pawtrail takes the innermost frame outside `node_modules` (your code, or the test code) and the package of the innermost frame (`node_modules/<pkg>`, or a crate). A callback of yours that a package calls is the site; a test's callback makes the operation the test's. The frame's line is mapped to the function around it by parsing the file (`src/sites.rs`, with oxc and syn).

## Rust tools

If `sources` holds `.rs` files, pawtrail treats the tool as a Rust tool. There is no JS hook, so the origins come from
the stacks.

- **lint** (`src/lint_rs.rs`): reads the source with `syn`, and takes as sinks the external operations of the standard library (`std::fs::write`, `File::create`, `OpenOptions`, `Command::new`, `TcpStream::connect`, ...), HTTP crates (`ureq`, `reqwest`, ...), and loopholes (raw system calls through `libc`, `extern` blocks, `libloading`). Names are resolved through the file's `use` items. Code in `#[cfg(test)]` and `#[test]` is test code.
- **Records**: strace runs with `-k` and gives the stack of every system call (binary and offset in it). pawtrail maps them to source lines with the binary's line tables (DWARF; inlined functions get a line each). Release builds need line tables too (`debug = "line-tables-only"` in `[profile.release]` of `Cargo.toml`).
- **Frame pointers**: strace's unwinder (libdw) can give up in code without frame pointers. pawtrail then cannot tell the origin and judges the operation as one of a process without the hook (the report shows how many). Build the tool under audit with `-C force-frame-pointers=yes` (`RUSTFLAGS`, or `[build] rustflags` in `.cargo/config.toml`). pawtrail itself sets it in `.cargo/config.toml`.
- **Started processes**: the child of the `posix_spawn` that `Command` uses keeps no stack, so the line that started it comes from the stack of the `rt_sigprocmask` the parent calls just before (for a fork, from the child's `execve`). Where the kernel or a container's seccomp has no `clone3`, glibc tries it, gets `ENOSYS` and falls back to `clone`: the failed `clone3` started nothing, and its stack does not take the place of the `rt_sigprocmask`'s. A process that no line of the tool started directly is put to the code that started the process that started it, up the tree (a test starts bwrap, and bwrap the process that makes its mount points).
- **Verdicts**: as for the JS hook. Skipping the standard library's frames, the site is the innermost frame of the tool's code, and `via` the crate of the innermost frame if it is in one (for a git dependency, the name is the repository's); in `tests` or in `#[cfg(test)]`, `allow.tests`. Processes without line tables (cargo, gcc, ...) are put to the code that started them, with the program as `via`, or to `<command>`.
- **Build the tests right before the run** (`cargo test --no-run` with the same profile and options as the test command, then `pawtrail run`). Otherwise cargo does more than run the tests, inside the sandbox, and it shows up as new operations at `<command>`: after a change to the sources or the tests, it compiles (`rustc`, `cc`, the linker: tens or hundreds of operations); after another cargo command on the same `target` (`cargo clippy`, for example), it asks `rustc` for its version again and writes `target/.rustc_info.json`. Do not accept them: build, then run again.
- **Not supported**: coverage of Rust code (`-C instrument-coverage`) and test names.

### pawtrail audits itself

pawtrail audits itself (`pawtrail.json`, and in CI). It runs its tests with `cargo test` in its sandbox and ties the
operations of its Rust code to their origins through the stacks.

```bash
cargo test --release --no-run && ./target/release/pawtrail run .
```

- The tests that nest the sandbox (the two that actually audit the fixtures) skip themselves there before starting anything, even with `PAWTRAIL_REQUIRE_SANDBOX` set: a process can have only one tracer, so strace cannot run under strace. The other tests (verification, lint, classification, reports, CLI, preparing a run) are audited.
- Its snapshot (`pawtrail.snap`) is what the tests make pawtrail do: preparing a run, writing the reports and the snapshot, removing the previous temporary directory (with `rm`), creating a writable directory, and what cargo does to run the tests (`<command>`, via `cargo`). Starting the sandbox and the recording self-check are reached only by the tests that cannot be nested: they are not in the snapshot, and the report lists their sinks as untested external operation calls.
- The tests of the JS hook (`tests/hook.rs`, and the ones that check it hides secrets) start a Node.js with the hook directly. To the audit, that Node.js's operations look like those of a process without the hook (its hook writes its records outside the audit), so they are put to the test that started it, and `allow.tests` lets them write in the temporary directory, start `true` and `sh`, and connect on the loopback (`127.0.0.1`, and `::1`: Node tries both for `localhost` where `/etc/hosts` has both).
- The directories the tests give pawtrail are variables of its `pawtrail.json`: `{out}` (given with `--out` and `--report`; the tests make them as `{tmp}/pawtrail-out-*`) and `{project}` (a project with its `pawtrail.json` and `pawtrail.snap`). So the entries say `{out}/**` and `{project}/pawtrail.snap`, not `**`.
- pawtrail's own `mkdtemp` (Rust) names its directories with 6 random letters and digits: a rule of `snapshot.generalize` makes them `*`. The tests' temporary directories end in a run of digits, which the built-in rules make `*`.
- The coverage in the self-audit's report is of the JavaScript in `assets/` only (pawtrail does not measure the Rust coverage of the tools it audits). The coverage of pawtrail's Rust code is measured by the `coverage` job in CI ([architecture.md](architecture.md#coverage-of-pawtrail-itself)).

## The fixtures

`tests/fixtures/` holds small examples shaped like Node.js tools, each with its `pawtrail.snap`. All their `node --test`
tests pass.

| Fixture | What it is | Result of the audit |
|---|---|---|
| `good` | `src/app.mts` writes to its output; its snapshot says `save` writes `{out}/**` (with `"out": "{tmp}/*"` in the settings) | No failures. Line and function coverage 100% |
| `bad` | The same write, with a snapshot that is too narrow (`{out}/only-here/**`), plus a write into the home directory, and `globalThis['fe' + 'tch']('http://192.0.2.1/')`, which slips past the lint | Fails: 3 new operations and 2 denied attempts |
| `meta`, `udp` | Metadata changes (a mode through a descriptor opened read-only, times) and UDP sends | Each fails on its deliberate operations outside the snapshot, which the sandbox denies too |

```bash
cargo build --release
./target/release/pawtrail lint tests/fixtures/bad   # the external operation calls (the lint cannot see the fetch)
./target/release/pawtrail run tests/fixtures/good   # no failures (exit code 0)
./target/release/pawtrail run tests/fixtures/bad    # 5 failures (exit code 1)
```

| What was put in | How it is caught |
|---|---|
| A write into the home directory | a new operation of `src/app.mts#sneaky`; the sandbox denied it (EROFS) |
| A `fetch` that slips past the lint | a new operation of `src/app.mts#sneaky`; the sandbox denied it (ENETUNREACH) |
| A snapshot that is too narrow | a new operation of `src/app.mts#save` (`{tmp}/bad-*/a.txt`), and its unused entry |

The reports are written to `tests/fixtures/<name>/.pawtrail/` (change it with `--out`).
