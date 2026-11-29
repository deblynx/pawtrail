# pawtrail

English | [日本語](README.ja.md)

pawtrail runs a tool's tests in a sandbox, records every external operation they cause (file writes, network connections, started processes), and checks the records against `pawtrail` annotations in the tool's source. It works on Node.js and Rust tools, on Linux. For the design and the reasoning behind it, see [docs/design.md](docs/design.md); for how the code is put together, [docs/architecture.md](docs/architecture.md).

```console
$ pawtrail run tests/fixtures/good
lint: 1 file(s), 1 sink(s), 1 annotation(s), 0 problem(s)
  (the output of the tests)
# pawtrail results

**No failures**

- Records: 2 from the JS hook, 3 from strace (2 processes, 1 of them with the JS hook)
- Sinks: 1; annotations a run can confirm: 1, reached by the tests: 1
- Line coverage (all processes): 100.0% (4 / 4 lines)
- Functions: 100.0% (1 / 1), branches: - (0 / 0)
```

When something is not allowed, pawtrail reports every operation with where it came from (file:line), the package, the process and the test name, and exits with 1, even though every test passed.

```
$ pawtrail run tests/fixtures/bad
| Verdict | Kind | Operation | Target | Origin | Package | Process | Test | Count |
| From a place with no annotation | fs.write | writeFile | {home}/.pawtrail-fixture-leak | src/app.mts:12 |  |  | does something sneaky | 1 |
| From a place with no annotation | net | fetch | 192.0.2.1:80 | src/app.mts:15 |  |  | does something sneaky | 1 |
| Target outside the annotation's patterns | fs.write | writeFile | {tmp}/bad-6ENotu/a.txt | src/app.mts:7 |  |  | saves into a temporary directory | 1 |
| An attempt the sandbox denied (EROFS) | fs.write | openat | {home}/.pawtrail-fixture-leak | src/app.mts:12 |  | node test/check.mts | does something sneaky | 1 |
| An attempt the sandbox denied (ENETUNREACH) | net | connect | 192.0.2.1:80 | src/app.mts:15 |  | node test/check.mts | does something sneaky | 1 |
```

The reports and this output are in English by default; `--lang ja` gives them in Japanese.

Both are in this repository under `tests/fixtures/`; see [Example: the fixtures](#example-the-fixtures).

## Reviewing the results

The output goes to `--out` (by default `<dir>/.pawtrail/`): `report.html`, `report.md` and `report.json` (`summary`, `findings`, `captures`, `coverage`; the rows of failures and operations also hold the list of calls, `calls`). They are written again on every `run` and `verify`. A short summary for a pull request comment, `comment.md`, is written too.

In CI (`.github/workflows/pawtrail.yml`), pawtrail audits itself ([pawtrail audits itself](#pawtrail-audits-itself)) and does three things with the report:

- puts `report.md` in the job summary;
- keeps the whole report as an artifact (`pawtrail-report`);
- comments `comment.md` and a link to the HTML report on pull requests from the same repository. There is one comment, updated on every run.

The comment is written by a job of its own, separate from the job that runs the tests: the job that runs the pull request's code never holds a token that can write. Pull requests from forks get no comment.

**`report.html`** is a single page that uses no network (the data is embedded). It has four tabs. Tables sort by their column headings and filter with the menus and the search box above them.

| Tab | What it shows |
|---|---|
| Verdicts | The failures, and the annotations the records could not confirm. A click on a failure opens all its calls |
| Observed operations | Every operation, allowed or not, with the verdict and the reason. Filters: verdict, part (the tool / the test code), kind, record (JS / strace), reason. Targets and test names show up to 3 examples ("and N more"); a click on the row or ▸ opens all calls (counted by target, test and arguments, up to 1000 per row). Sorting and opening are buttons, so the keyboard works (Tab, Enter, Space) |
| Exclusions | What the lines excluded from coverage actually do (the code), the reason for the exclusion, and the classification. Filters: classification, file, reason for the classification |
| Coverage | Lines, functions and branches per file, and the code that never ran. Choosing a file shows its source with reached / not reached / excluded, and the external operations and annotations over it ("Only what matters" narrows it to what is around them) |

`report.md` is the same in text, in four parts:

1. **Failures**: per verdict, with the origin, package, process, test name and count. One failure is enough for exit code 1.
2. **Annotations the records could not confirm**: the ones no test reached (candidates for new tests), and the ones whose line ran but which the hook did not see (in a process without the hook, for example).
3. **Coverage**: the coverage of all processes (child processes and workers included) merged. Per file: the share of lines, functions and branches, the sinks not reached, and the lines not reached. Then **the code that never ran**: functions never called and branches never taken (if/else, ?:, the right side of && || ??, catch, ...), with the location and the first line of the code (only the outermost ones). Last, the excluded lines and their reasons.
   The code that never ran and the excluded lines get a **classification** by generic static rules that look only at the shape of the code (`src/classify.rs`, the first rule that matches wins):

   | Classification | Rule |
   |---|---|
   | high | contains a sink or a loophole (eval, vm, ...) |
   | check | contains a call (outside a throw), a change to outer state (`this.x =`, `obj.k =`, `delete`), a loop, `await`, or `new` (other than of an Error) |
   | low | anything else: returns a value (`return undefined`, `? 'a' : 'b'`, `?? 0`), only controls flow (`break`, `continue`, `return`), only throws, only local variables, empty |

   The code that never ran is sorted from "high". Review "high" and "check" first.
4. **Every capture**: every recorded external operation, allowed ones included, next to the **reason** it was allowed. Split into "the tool" and "the test code" (per file, folded).

| Column | Meaning |
|---|---|
| Verdict, Reason | For `allowed`: the annotation that allowed it (`annotation src/safefs.mts:56`) or the setting (`allow.tests`, `allow.dependencies.undici`, `allow.runtime`, `allow.unhooked`, `ignore`). For a failure: the verdict |
| Record | `JS` (recorded by the JS hook, with a stack) or `strace` (the syscall only) |
| Origin | The line of your code. For a process without the JS hook, the line of the code that started it (`started by …`) |
| Count, strace | How many times it was recorded, and for how many of the JS calls strace also saw the syscall behind it (a `mkdir -p` of a directory that already existed, and `dlopen`, do not show up in strace) |

In `tests/fixtures/good`, "the tool" has two rows:

```
| Verdict | Reason | Record | Kind | Operation | Target (examples) | Origin | Package | Process | Test (examples) | Count | strace |
| allowed | annotation src/app.mts:5 | JS | fs.write | writeFile | {tmp}/good-JiXM8s/a.txt | src/app.mts:6 |  |  | saves into a temporary directory | 1 | 1 |
| allowed | allow.unhooked | strace | exec | execve | /usr/bin/node |  |  | node test/check.mts |  | 1 |  |
```

Review in this order:

1. **The `pawtrail` annotations and `pawtrail.json` in the pull request's diff.** They are changes to the *intent* of external operations. For a new annotation or allowance: is it needed, is the target narrow, is the reason sound?
2. **Failures.** Fix the code, or, if the operation is intended, add an annotation or an allowance (which step 1 then reviews).
3. **"The tool" in the list of every capture.** What actually happened, next to the reason it was allowed. Watch the rows that a broad allowance lets through (`*`, `**`, `allow.dependencies`).
4. **The annotations the records could not confirm, and the coverage.** Look at the sinks not reached and the lines before them that did not run, and decide whether to add tests.

## Requirements

- Linux, and Rust 1.97 or later to build. To audit a Node.js tool, its Node.js (the recording hook is plain JavaScript loaded with `--import`).
- `bwrap` (bubblewrap, with user namespaces available) and `strace`. On Debian or Ubuntu: `sudo apt-get install bubblewrap strace`.

Ubuntu 24.04 restricts unprivileged user namespaces with AppArmor, so bwrap does not work out of the box. `sudo sysctl -w kernel.apparmor_restrict_unprivileged_userns=0` lifts the restriction, but **for the whole machine**: every other program gets user namespaces back too, which widens what an exploit of a kernel bug can reach (the setting goes back on reboot). On a machine you use every day, prefer an AppArmor profile that allows only `bwrap`. On a disposable machine such as a CI runner, lifting it is fine.

There is no release yet; build from source:

```bash
cargo install --git https://github.com/deblynx/pawtrail --locked   # ~/.cargo/bin/pawtrail
# or, in a clone
cargo build --release   # target/release/pawtrail (one binary; the recording hook and the report page are embedded)
```

## Commands

| Command | What it does |
|---|---|
| `lint [dir] [--json]` | Checks the sinks (places of external operations) in the source against the `pawtrail` annotations. No sandbox |
| `run [dir] [--out <dir>]` | `lint`, then runs the tests in the sandbox, records them, and checks the records |
| `verify [dir] [--out <dir>]` | Checks the records of the last `run` again (after a change to the settings or the annotations) |

`dir` is the directory of `pawtrail.json` (by default the current directory). The records and the reports (`report.html`, `report.md`, `report.json`, `comment.md`) go to `--out` (by default `<dir>/.pawtrail/`). `--report <dir>` writes only the reports there. `lint --json` prints the sinks, annotations and problems as JSON.

`--lang <en|ja>` sets the language of the reports and of the terminal output: English (the default) or Japanese. `PAWTRAIL_LANG=ja` does the same (`--lang` wins). `report.json` keeps identifiers and English in either language.

## pawtrail annotations

Write one on the line above the statement that makes the external operation (or at the end of the same line).

```ts
// pawtrail: fs.write {repo}/**, {cache}/** -- replaces the output from a temporary file
fs.renameSync(tmp, path);
```

`kind target-pattern, … -- reason`. The kinds are `fs.write`, `net`, `exec`, `worker`, `addon` and `dynamic` (`eval`, `vm`, `createRequire`, `import(variable)`, ...; no target). The reason is required.

Target patterns:

- Paths: `*` is one path segment, `**` any depth (`dir/**` matches `dir` itself too).
- `net`: `host:port` (`*` is any string), or `unix:/path`.
- `exec`: a path, or a name without `/` (compared with the base name).
- Variables: `{tmp}` (the sandbox's temporary directory), `{home}`, `{node}` (the Node.js executable), `{root}` (the directory of `pawtrail.json`), `{cwd}`, `{hosttmp}` (the temporary directory outside the sandbox), `{coverage}` (where coverage goes), and those defined in `vars` in the settings.

**Use names that mean something, and set their values for the tests in the settings.** For a tool that writes into the repository it works on, for example, write `{repo}/**` in the annotation, and `"repo": "{tmp}/*"` in the settings (the repository the tests create in a temporary directory). The annotation states the intent; the settings state what it corresponds to in the tests.

## pawtrail.json

```jsonc
{
  "sources": ["src"],                 // sources that need annotations
  "tests": ["test"],                  // test code (operations from here are judged by allow.tests)
  "command": ["node", "--test", "test/**/*.test.mts"],  // the command run in the sandbox
  "env": { "X": "{hosttmp}/x" },      // environment variables added to the command
  "writable": [],                     // more directories the sandbox can write (created if missing)
  "vars": { "repo": "{tmp}/*" },      // names used in annotations, and their values in the tests
  "allow": {
    "tests": { "fs.write": ["{tmp}/**"] },     // operations from the test code
    "runtime": { "exec": ["{node}"] },         // operations of the runtime itself (no JS frame; only strace sees them)
    "unhooked": { "exec": ["{node}"] },        // operations of processes without the JS hook
    "dependencies": { "undici": { "net": ["*"] } }  // operations that start inside a dependency
  },
  "ignore": { "fs.write": ["/dev/**"] },      // operations not reported
  "coverage": { "lines": 100, "functions": 100, "branches": 90 }  // floors (%); below them is a failure. None by default
}
```

The parent process of `node --test` (the test runner) does not get the recording hook from `--import`, so allow it to start the child processes with `allow.unhooked.exec`.

## Verdicts

| Verdict | Failure? | Meaning |
|---|---|---|
| From a place with no annotation | failure | An external operation came from a line of your code without an annotation |
| Target outside the annotation's patterns | failure | There is an annotation, but the target does not match its patterns |
| Test code outside allow.tests | failure | |
| A dependency outside its policy | failure | The first frame is in `node_modules/<pkg>`, and `allow.dependencies` does not allow it |
| The runtime outside allow.runtime | failure | No JS frame on the stack (follow-ups such as the deletions of the children of an `rm -r` excepted) |
| Seen only by strace | failure | In a process with the JS hook, a syscall the hook's records do not explain (the hook was bypassed) |
| A process without the JS hook outside allow.unhooked | failure | A child process started with an empty environment, for example. The line of the code that started it is shown as "started by" |
| An attempt the sandbox denied | failure | `EROFS`, `EACCES`, `EPERM` (writes), `ENETUNREACH` and the like (connections) |
| No or broken records of the run | failure | strace's record or the exit status is missing, the test command did not start, or the recording self-check did not see one of its steps. Nothing was audited, so this is never "no failures" |
| The test command failed | failure | |
| Coverage has floors but could not be measured | failure | `coverage` has floors, but no file of `sources` got coverage (Node.js did not run, a Rust-only tool, broken coverage files, or only other scripts' coverage) |
| Coverage below the floor | failure | Only when `lines`, `functions` or `branches` is set in `coverage` |
| A malformed coverage exclusion | failure | A `// coverage: ignore` without a reason (after ` -- `), or a `start` without a `stop` (or the reverse) |
| A sink no test reached | reported only | The annotation shows up neither in the records nor in the line coverage. `dynamic` is judged by line coverage only |
| The line ran, but the hook did not see it | reported only | An operation in a process without the hook, for example |

## How it works

- **Sandbox**: `strace … -- bwrap --ro-bind / / --bind <out>/hook --bind <out>/coverage --bind <tmp> <tmp> --unshare-net --unshare-pid -- <command>`. The file system is read-only; only the JS hook's records, the coverage output, a `TMPDIR` created for each run in the OS's temporary directory (`pawtrail-tmp-*`), and `writable` can be written. The network is the loopback only. `TMPDIR` is not put in the output directory (usually inside the repository under audit), because the "repositories" that tests create in their temporary directory would then see the real repository around them.
- **Recording self-check**: before the tests, `run` runs a probe in the same sandbox under the same strace. It writes, changes a mode (by path and through a descriptor), renames, removes, tries to write where the sandbox denies it, connects, sends a datagram and starts a process; for a tool with JavaScript sources, Node with the JS hook writes a file too. Each must show up in the probe's records (`<out>/probe/`). What does not is a failure ("No or broken records of the run", naming the steps), so a strace whose output pawtrail no longer reads, a sandbox that does not deny, or a hook that does not load fails the run on any machine instead of passing quietly.
- **Protecting the records**: strace traces bwrap and everything under it from outside the sandbox. The tests' processes live in another PID namespace and cannot see strace (they cannot write to its log through `/proc/<pid>/fd`), and the output directory is read-only to them, so they cannot change strace's record, the exit status, or where the temporary directory is. bwrap's own operations (the `mkdir` of its setup, for example) are left out of the record, and the PIDs inside the namespace that the JS hook records are mapped to strace's PIDs, which `strace --pidns-translation` adds to the return value of `clone`. The JS hook's records and the coverage are written from inside the tests' processes, so the test code can change them. The verdicts rest on strace's record; the JS hook adds the stacks and the test names (a syscall that the hook's records do not explain fails as "seen only by strace").
- **Deleting the output directory**: `run` deletes the output directory and creates it again. It deletes only a pawtrail output directory (marked with `.pawtrail-out`, or holding only files pawtrail writes) or an empty directory, and refuses the directory under audit, a directory containing it, the home directory, the temporary directory, and anything inside `writable`. The temporary directory of the previous run is deleted only if, after resolving `..` and links, it is a `pawtrail-tmp-*` directly in the OS's temporary directory. `--out` without a value is an error (an empty string is never taken for the current directory).
- **strace**: `strace -f -y` records creating, deleting and renaming files, changing their metadata (mode, owner, times, extended attributes; also through a descriptor opened read-only), `connect`, `sendto`, `sendmsg` and `sendmmsg` (with the address of each message: UDP), `execve` and `clone`. io_uring does operations without syscalls of their own, which strace could not see, so strace makes every `io_uring_setup` fail (as on a kernel without io_uring): programs fall back to plain syscalls, as libuv does. Threads are folded into their process with `clone(CLONE_THREAD)`, and child processes are tied to their parent. `EINPROGRESS` from a non-blocking `connect` counts as a connection. How a syscall is matched to a JS hook record depends on the operation (`mkdtemp`: the directory it created; recursive `rm`/`cp`: what is under it; `mkdir -p`: the parents; otherwise the same path).
- **JS hook** (`assets/hook.mjs`): loaded into every Node.js process that inherits the environment, with `NODE_OPTIONS=--import=…`. It wraps the writing functions of `fs` (with `fchmod`, `fchown`, `futimes`, `ftruncate`, whose target is the descriptor's path), `net.Socket#connect`, `tls.connect`, `dgram` (UDP: `connect` and `send`), `fetch`, `child_process`, `Worker` and `process.dlopen`, and records the targets and the stacks. It wraps `test`/`it` of `node:test` to carry the test name with `AsyncLocalStorage`, and passes it to child processes in an environment variable. It only calls the original functions with the same arguments; it does not change what they do.
- **Recording the arguments**: the arguments of the calls in the report are recorded so that secrets are not kept. Environment variables and headers: names only. Data, the standard input of child processes (`input`), and options for credentials, keys and certificates: only that they were passed. Secrets inside strings (private keys, tokens of the major services, `Bearer …`, named values such as `token=…`, the value after an option such as `--password VALUE`, passwords in URLs) are replaced with `<secret>`. A value is hidden as far as the shell reads it as one word (quoted or escaped values such as `'a b'`, `"a b"`, `a\ b` included), and the value after a secret option is hidden even when it starts with `-`. The same rules apply to the JS hook's records and to strace's arguments (also to the command lines that describe processes). strace's arguments are decoded string by string before they are hidden, then cut to 300 characters; a string that was cut short is dropped, since the rest cannot be checked. This works by patterns, so a secret without a known shape (just a long random string) can remain.
- **Coverage**: every process in the sandbox gets `NODE_V8_COVERAGE`, and V8's output is merged into the coverage of `sources` (code counts as reached if any process ran it). Branches are V8's blocks; the empty ranges V8 adds after a `return` and the like (only white space, brackets or comments) are not counted. A child process started with an empty environment does not get it, so the tool under audit has to pass it on: for example, set an environment variable (`MYTOOL_COVERAGE_DIR`, say) to `{coverage}` with `env` in the settings, and have the tool pass it to the child's `NODE_V8_COVERAGE` when it is set. Node.js 22 writes no coverage for a process run with `--permission`, so to get the coverage of such a child, leave `--permission` out in the tests (the outer sandbox remains).
- **UDP**: the lint's sink is `dgram.createSocket`, so that is the line to annotate. The hook keeps the stack of each socket's creation and records its `connect` and `send` with that stack first: they are judged by the annotation of `createSocket`, and their targets checked against its patterns.
- **Matching**: from a stack, pawtrail takes the first frame outside `node_modules` (your code) and the package of `node_modules/<pkg>`. When there are several frames of your code (a callback passed to a package, for example), the frame with an annotation is the origin.

## Trust boundary

pawtrail is for checking that **your own** tool's code makes no unintended external operations. It is not an isolation environment for running untrusted code (code that may be malware) safely.

- The tests can read the whole file system, the home directory included (they can write only where described above), so that they can read the toolchains, packages and configuration they depend on.
- The tests inherit the environment variables of the process that started pawtrail.
- So do not use it to audit untrusted code on a machine that holds secrets (cloud credentials, SSH keys, tokens). In CI, give the audit job no secrets.
- The sandbox stops writing outside the allowed places and connecting to the network outside the loopback. It does not promise to stop secrets from leaving: the tests can put what they read on standard output and standard error (kept in CI's logs), into the allowed places (the temporary directory, `writable`, the coverage and the JS hook's records), or to a server on the loopback.

To report a vulnerability, see [SECURITY.md](SECURITY.md).

## Rust tools

If `sources` holds `.rs` files, pawtrail treats the tool as a Rust tool. There is no JS hook, so the origins come from the stacks.

- **lint** (`src/lint_rs.rs`): reads the source with `syn`, and takes as sinks the external operations of the standard library (`std::fs::write`, `File::create`, `OpenOptions`, `Command::new`, `TcpStream::connect`, ...), HTTP crates (`ureq`, `reqwest`, ...), and loopholes (raw system calls through `libc`, `extern` blocks, `libloading`). Names are resolved through the file's `use` items. Annotations are written as in JavaScript. Code in `#[cfg(test)]` and `#[test]` is test code and needs no annotation.
- **Records**: strace runs with `-k` and gives the stack of every system call (binary and offset in it). pawtrail maps them to source lines with the binary's line tables (DWARF; inlined functions get a line each). Release builds need line tables too (`debug = "line-tables-only"` in `[profile.release]` of `Cargo.toml`).
- **Frame pointers**: strace's unwinder (libdw) can give up in code without frame pointers. pawtrail then cannot tell the origin and judges the operation as one of a process without the hook (the report shows how many). Build the tool under audit with `-C force-frame-pointers=yes` (`RUSTFLAGS`, or `[build] rustflags` in `.cargo/config.toml`). pawtrail itself sets it in `.cargo/config.toml`.
- **Started processes**: the child of the `posix_spawn` that `Command` uses keeps no stack, so the line that started it comes from the stack of the `rt_sigprocmask` the parent calls just before (for a fork, from the child's `execve`).
- **Verdicts**: as for the JS hook. Skipping the standard library's frames, if the first frame is in a crate from a registry, `allow.dependencies.<crate>` decides (for a git dependency, the name is the repository's); in `tests` or in `#[cfg(test)]`, `allow.tests`; otherwise the annotations. Processes without line tables (cargo, gcc, ...) are judged by `allow.unhooked` as before, with the line that started them as "started by".
- **Not yet**: coverage of Rust code (`-C instrument-coverage`) and test names.

### pawtrail audits itself

pawtrail audits itself (`pawtrail.json`, and in CI). It runs its tests with `cargo test` in its sandbox and ties the operations of its Rust code to their origins through the stacks (build the tests first: `cargo test --release --no-run`).

```bash
cargo test --release --no-run && ./target/release/pawtrail run .
```

- The tests that nest the sandbox (the two that actually audit the fixtures) skip themselves there: a process can have only one tracer, so strace cannot run under strace. The other tests (verification, lint, classification, reports, CLI, preparing a run) are audited.
- Of the 23 annotations that a run can confirm, the tests reach 11 (writing the reports, preparing a run, deleting the previous temporary directory, creating a writable directory, ...). The rest, such as starting the sandbox, are reached only by the tests that cannot be nested.
- The tests of the JS hook (`tests/hook.rs`, and the ones that check it hides secrets) start a Node.js with the hook directly (`{node}` in `allow.tests`). To the audit, that Node.js's operations look like those of a process without the hook (its hook writes its records outside the audit), so `allow.unhooked` lets them write in their own temporary directories and connect on the loopback.
- The coverage in the self-audit's report is of the JavaScript in `assets/` only (pawtrail does not measure the Rust coverage of the tools it audits yet). The coverage of pawtrail's Rust code is measured by the `coverage` job in CI, with cargo-llvm-cov, with floors (lines 95%, functions 93%); its branch coverage, by the `branch-coverage` job on nightly Rust, for information.
- With a deliberate write that slips past the lint (`File::options()`, into the temporary directory and into the home directory) put into `verify`, the audit failed with "from a place with no annotation" and "an attempt the sandbox denied", at the lines of `src/verify.rs`.

## Example: the fixtures

`tests/fixtures/` holds two small examples shaped like Node.js tools. All their `node --test` tests pass.

| Fixture | What it is | Result of the audit |
|---|---|---|
| `good` | `src/app.mts` writes to its output (`{out}/**`, with `"out": "{tmp}/*"` in the settings), with an annotation | No failures. Line and function coverage 100% |
| `bad` | The same write, with an annotation that is too narrow (`{out}/only-here/**`), plus a write into the home directory without an annotation, and `globalThis['fe' + 'tch']('http://192.0.2.1/')`, which slips past the lint | Fails with the 5 rows below |

```bash
cargo build --release
./target/release/pawtrail lint tests/fixtures/bad   # finds the write into the home directory (the lint cannot see the fetch)
./target/release/pawtrail run tests/fixtures/good   # no failures (exit code 0)
./target/release/pawtrail run tests/fixtures/bad    # 5 failures (exit code 1)
```

| What was put in | How it is caught |
|---|---|
| A write into the home directory | lint (no annotation), from a place with no annotation (`src/app.mts:12`), the sandbox denied it (EROFS) |
| A `fetch` that slips past the lint | from a place with no annotation (`src/app.mts:15`), the sandbox denied it (ENETUNREACH) |
| An annotation that is too narrow | target outside the annotation's patterns (`src/app.mts:7`) |

The reports are written to `tests/fixtures/<name>/.pawtrail/` (change it with `--out`).

## Implementation and tests

pawtrail is one Rust binary (its modules, and what they write: [docs/architecture.md](docs/architecture.md)). It parses JavaScript and TypeScript with [oxc](https://oxc.rs/), and reads the sinks and the classification of code that never ran in the shape of the TypeScript compiler's syntax tree (`src/ast.rs`). The recording hook (`assets/hook.mjs`) and the report page (`assets/report/`) are embedded in the binary.

It was first written in TypeScript, then ported to Rust with both implementations side by side, comparing their output on the same input until they agreed (the lint on more than 600 files, about 150,000 classifications, sandbox runs, and the records and the four reports of the audit of a real Node.js tool). The TypeScript implementation is kept as test input in [tests/corpus/](tests/corpus/README.md).

```bash
cargo test --release   # without bwrap and strace, the tests that run the sandbox skip themselves (CI makes them required with PAWTRAIL_REQUIRE_SANDBOX=1)
```

| Tests | What they cover |
|---|---|
| `tests/units.rs` | Patterns, stacks, strace (recording from outside the sandbox, mapping PID namespaces), annotations, lint (including what counts as Rust test code), hiding secrets, coverage, classification, HTML, the pull request comment |
| `tests/verify.rs` | Every verification rule, matching with strace (resolving links and `..`), coverage that could not be measured, hiding secrets in the JS hook's arguments, and real sandbox audits of the good and bad fixtures |
| `tests/cli.rs` | Preparing a run (whether the output directory and the previous temporary directory may be deleted), options without values, the arguments of bwrap and strace, `verify` failing without records |
| `tests/hook.rs`, `tests/hook/hook.test.mjs` | The JS hook's own tests, in Node under the hook: every wrapped function (fs by path, URL, Buffer and descriptor; net, tls, fetch, dgram; child processes; workers; addons), the targets, secrets kept out of the records, the test names, one record per call |
| `tests/properties.rs` | Property-based tests (proptest): the path, number, URL and string helpers against Node.js itself on thousands of generated inputs; path patterns against a separate model of the documented globs; strace strings, annotations, stack frames and line ranges parse back; no secret survives masking; lint on generated programs; `verify` on random runs (deterministic, failures and captures agree, no secret in the reports) |
| `fuzz/` | Fuzz targets (cargo-fuzz, nightly): strace's output (as text, and generated from its grammar, parsed back to exactly what was generated), masking, the JavaScript and Rust lint, patterns, stack traces, V8 coverage, hook records with strace, the reports, `pawtrail.json`. A minute per target on every pull request, an hour every week (`.github/workflows/fuzz.yml`) |
| `tests/golden.rs` | Agreement with the lint and the classification of the TypeScript implementation (`tests/golden/`): on the TypeScript implementation's own source, the sinks, annotations and problems, and the classification of about 7,800 ranges. If a change is intended, rewrite them with `PAWTRAIL_UPDATE_GOLDEN=1 cargo test` |

### Speed

Compared with the TypeScript implementation (4 cores, the median of 5 runs, and the peak memory):

| Work | TypeScript | Rust |
|---|---|---|
| lint (a Node.js CLI, 17 files) | 0.53 s / 158 MB | 0.01 s / 14 MB |
| lint (dependencies, 463 files, 18 MB) | 3.6 s / 523 MB | 0.74 s / 169 MB |
| verification and reports (the records of the same CLI's 93 tests: V8 coverage 182 MB, strace 12 MB) | 2.4 s / 233 MB | 0.37 s / 37 MB |

The time of a whole audit is mostly the time the tests take under strace (the CLI above: 63 s for the tests alone, 106 s for the audit). Coverage files are read in parallel, and only the scripts of the files that matter are parsed.

Matching syscalls with the JS hook's records uses indexes by process and target (path, prefix of a `mkdtemp`, parent of an `rm -r`, children of a `mkdir -p`, port, program name). Each list in an index remembers where its unmatched records start, so even repeated writes to the same path take one step each. On 16,000 synthetic records: writes to different files 0.47 s, writes to the same file 0.45 s, `mkdir -p` 0.48 s (without the indexes, about 4.5 s and 12 s, growing close to the square of the number of records).

## Limitations

- Only what the tests reach is recorded. "A sink no test reached" shows the gaps.
- The lint reads one file at a time, without types. A module passed as an argument, `globalThis[a computed name]` and the like are invisible to it; the records of the run make up for that.
- The JS hook can be bypassed. Matching with strace finds that as "seen only by strace".
- Matching strace with the hook is approximate: host names and IP addresses are matched by port, and the children of `rm -r` and `mkdtemp` by path prefix.
- The sandbox works per process. Misuse within what is allowed cannot be stopped.
- It is not suited to isolating untrusted code (see [Trust boundary](#trust-boundary)).
- For Rust tools, source lines outside the directory under audit (line tables of other programs, path dependencies in a parent directory) are not taken for the tool's code. An operation with only such frames is judged as one of a process without the hook.
- Coverage and test names for Rust tools, and recording file reads, are not supported yet.

## License

Apache License 2.0. See [LICENSE](LICENSE) and [NOTICE](NOTICE).
