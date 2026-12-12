# pawtrail

English | [日本語](README.ja.md)

pawtrail runs a tool's tests in a sandbox, records every external operation they cause (file writes, network connections, started processes), and checks the records against a snapshot of what the tool does, `pawtrail.snap`, committed with the tool: which function makes which operation on which target. A difference is shown for review, and accepted on the command line. It works on Node.js and Rust tools, on Linux, and needs no change to the tool's code. For the design and the reasoning behind it, see [docs/design.md](docs/design.md) and [docs/snapshots.md](docs/snapshots.md); for how the code is put together, [docs/architecture.md](docs/architecture.md).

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

Both are in this repository under `tests/fixtures/`; see [Example: the fixtures](#example-the-fixtures).

## Reviewing the results

The output goes to `--out` (by default `<dir>/.pawtrail/`): `report.html`, `report.md` and `report.json` (`snapshot`, `summary`, `findings`, `entries`, `captures`, `coverage`, `manifest`; the rows of failures and operations also hold the list of calls, `calls`). They are written again on every `run`, `verify`, `accept` and `prune`. A short summary for a pull request comment, `comment.md`, is written too.

`manifest.json` says what the result was made from, by SHA-256: the pawtrail that ran and the one that verified (version, commit, binary, embedded hook), the machine (system, kernel, strace, bwrap, Node), the inputs (`pawtrail.json`, `pawtrail.snap`, the sources and the test code), the programs the tests ran (hashed right after the tests, from `run.json`, which `run` writes with the records), the records, and the result: a digest of what does not vary from run to run (the verdicts by function, kind, `via` and entry target, the entries seen, whether it passed), so that two runs of the same code give the same digest when they do the same. How to check a result with it, from CI or by running the tests again: [docs/provenance.md](docs/provenance.md). With it comes how far to trust the run: the recording self-check, the coverage, how many of the tool's operations were tied to a function (not `<runtime>` or `<command>`), the processes with and without the JS hook, the entries seen. Both are at the top of `report.md`, in the comment and in the "Trust" tab.

In CI (`.github/workflows/pawtrail.yml`), pawtrail audits itself ([pawtrail audits itself](#pawtrail-audits-itself)) and does four things with the report:

- puts `report.md` in the job summary;
- keeps the whole report, `manifest.json` and the records as an artifact (`pawtrail-report`; the records are not masked, so a workflow that copies this one keeps secrets out of its tests' arguments or keeps only the reports);
- signs `manifest.json` with GitHub's artifact attestations, in a job of its own ([docs/provenance.md](docs/provenance.md));
- comments `comment.md` and a link to the HTML report on pull requests from the same repository. There is one comment, updated on every run.

The comment is written by a job of its own, separate from the job that runs the tests: the job that runs the pull request's code never holds a token that can write. Pull requests from forks get no comment.

**`report.html`** is a single page that uses no network (the data is embedded); it only shows, the snapshot is changed in the terminal. It has seven tabs. Tables sort by their column headings and filter with the menus and the search box above them.

| Tab | What it shows |
|---|---|
| Differences | The new operations (numbered, with the function, its signature on hover, the line, the entry each would add, the targets and the tests; a click opens all its calls), and the unused entries |
| Other verdicts | The other failures, and the untested external operation calls |
| Snapshot | Every entry of `pawtrail.snap`, with how many operations of the run it explained |
| Trust | How far to trust the run, and the hashes of `manifest.json` (inputs, records, programs, what the result digest is made of) |
| Observed operations | Every operation, allowed or not, with the verdict and the reason. Filters: verdict, part (the tool / the test code), kind, record (JS / strace), reason. Targets and test names show up to 3 examples ("and N more"); a click on the row or ▸ opens all calls (counted by target, test and arguments, up to 1000 per row). Sorting and opening are buttons, so the keyboard works (Tab, Enter, Space) |
| Exclusions | What the lines excluded from coverage actually do (the code), the reason for the exclusion, and the classification. Filters: classification, file, reason for the classification |
| Coverage | Lines, functions and branches per file, and the code that never ran. Choosing a file shows its source with reached / not reached / excluded, and the external operations over it ("Only what matters" narrows it to what is around them) |

`report.md` is the same in text:

0. **How far to trust this run**: the self-check, the coverage, where the operations came from, the processes, the snapshot, the machine, the programs, and the digests of the records, the inputs and the result.
1. **Differences from the snapshot**: the new operations (failures) and the unused entries (reported only), numbered, with the commands that accept or remove them.
2. **Other failures**: per verdict, with the origin, `via` (package or program), process, test name and count. One failure is enough for exit code 1.
3. **Untested external operation calls**: calls in the code that may make an external operation, which no test made and no entry covers: never reached (candidates for new tests), or reached without the operation happening (in a process without the hook, for example).
3. **Coverage**: the coverage of all processes (child processes and workers included) merged. Per file: the share of lines, functions and branches, the sinks not reached, and the lines not reached. Then **the code that never ran**: functions never called and branches never taken (if/else, ?:, the right side of && || ??, catch, ...), with the location and the first line of the code (only the outermost ones). Last, the excluded lines and their reasons.
   The code that never ran and the excluded lines get a **classification** by generic static rules that look only at the shape of the code (`src/classify.rs`, the first rule that matches wins):

   | Classification | Rule |
   |---|---|
   | high | contains a sink or a loophole (eval, vm, ...) |
   | check | contains a call (outside a throw), a change to outer state (`this.x =`, `obj.k =`, `delete`), a loop, `await`, or `new` (other than of an Error) |
   | low | anything else: returns a value (`return undefined`, `? 'a' : 'b'`, `?? 0`), only controls flow (`break`, `continue`, `return`), only throws, only local variables, empty |

   The code that never ran is sorted from "high". Review "high" and "check" first.
4. **The snapshot**: every entry, with how many operations of the run it explained.
5. **Every capture**: every recorded external operation, allowed ones included, next to the **reason** it was allowed. Split into "the tool" and "the test code" (per file, folded).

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

Review in this order:

1. **`pawtrail.snap` and `pawtrail.json` in the pull request's diff.** A line added to `pawtrail.snap` is a function that now makes an external operation; a line removed, one that no longer does. For a new entry: is it needed, is the target narrow, is the reason sound?
2. **The differences and the other failures.** A new operation: fix the code, or, if it is intended, accept it (`pawtrail accept <n> --reason …`), which adds the entry that step 1 then reviews. An unused entry: the tests no longer reach it, or the code no longer does it (`pawtrail prune <n>`).
3. **"The tool" in the list of every capture.** What actually happened, next to the reason it was allowed. Watch the rows that a broad pattern lets through (`*`, `**`).
4. **The untested external operation calls, and the coverage.** Look at the calls not reached and the lines before them that did not run, and decide whether to add tests.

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
| `lint [dir] [--json]` | Lists the external operation calls in the source (the sinks). No sandbox |
| `run [dir] [--out <dir>]` | `lint`, then runs the tests in the sandbox, records them, and checks the records against the snapshot |
| `verify [dir] [--out <dir>]` | Checks the records of the last `run` again (after a change to the snapshot or the settings), by the paths the run had (`run.json`), so records moved elsewhere (a downloaded artifact) are judged the same. Records that are no longer those the run left (`run.json` keeps their hashes: a log cut short, a file lost) are judged broken, a failure, and so are records without a whole `run.json` (missing, cut short, or without the hashes). Without any record in `--out` (no `strace.log` or `exit-code`: no `run` yet), or with records made in another directory than this one, it writes nothing and stops with exit code 2, saying why ([docs/provenance.md](docs/provenance.md)) |
| `run`, `verify` with `--manifest <file>` | Then compares with that `manifest.json`: `verify` checks, without running anything, that the records and the inputs are the manifest's and that they give the same result; `run` runs the tests again and checks that the same inputs give the same result. The exit code says whether the result is reproduced (0) or not (1). The manifest compared with is never written over: `verify` on its directory (`--out` or `--report` where it is) prints the result without writing the reports there (give `--report <dir>` for them), and `run` refuses with exit code 2 a manifest in its output directory (which it clears) or where it would write its own; see [docs/provenance.md](docs/provenance.md) |
| `review [dir]` | Lists the differences the last `verify` found: numbered, grouped by function (with its signature), with the targets, the tests and the line |
| `accept <n>… [dir] [--as <pattern>] [--reason <text>]` | Adds the numbered new operations to `pawtrail.snap`, then verifies again (it changes `pawtrail.snap` only once the records of the run were read whole and verified against it: a record missing or broken, such as a JS hook log cut short or a recording self-check that saw nothing, leaves it as it was, exit code 2; a failure that remains, such as the tests' own exit code, does not; nor when the records changed since the last verify, whose numbers are of the records it judged). `--as` gives the entry a wider target pattern (it must match every target seen), `--reason` says why. `--all` accepts every new operation (a tool's first snapshot) |
| `prune <n>… [dir]` | Removes the numbered unused entries from `pawtrail.snap`, then verifies again (only with the records there and whole, like `accept`). `--all` removes every one |
| `snapshot import [dir]` | Carries the reasons written in `// pawtrail:` comments in the code to the entries of their functions, and lists the comments no entry came from |

`dir` is the directory of `pawtrail.json` (by default the current directory). The records and the reports (`report.html`, `report.md`, `report.json`, `comment.md`) go to `--out` (by default `<dir>/.pawtrail/`). `--report <dir>` writes only the reports there (`review`, `accept` and `prune` read `report.json` from there). `lint --json` prints the external operation calls as JSON (`--json` is for `lint` only: the other commands refuse it with exit code 2). `pawtrail --version` prints the version.

The numbers come from the last `verify`, and are the same in the terminal, `report.html` and the pull request comment. `accept`, `prune` and `review` refuse them once `pawtrail.snap` has changed since that verify (run `pawtrail verify` for new ones).

`--lang <en|ja>` sets the language of the reports and of the terminal output: English (the default) or Japanese. `PAWTRAIL_LANG=ja` does the same (`--lang` wins). `report.json` keeps identifiers and English in either language.

## The snapshot

`pawtrail.snap`, next to `pawtrail.json`, says what the tool does: one entry per line, as JSON, sorted, so that a change is a line added or removed in a diff.

```
{"pawtrail-snapshot":1}
{"site":"<command>","kind":"exec","via":"node","target":"{node}","reason":"node --test runs the test file in a process of its own"}
{"site":"src/app.mts#save","kind":"fs.write","target":"{out}/**","reason":"writes the output file"}
```

| Field | What |
|---|---|
| `site` | The function of the tool that made the operation: the file and the function's qualified name (`src/run.rs#hook_dir`, `src/report.rs#Report::render`, `src/app.mts#Store.flush`, `src/app.mts#main/load`; a closure belongs to the function around it; `#<module>` for code outside every function). `<runtime>` for an operation with no frame of the tool (the runtime's own, or seen only by strace), `<command>` for a process the tool's code did not start |
| `kind` | `fs.write` (create, write, delete, rename, link, change metadata), `net` (connect, send), `exec` (start a process), `worker`, `addon` (load a native addon), `dynamic` |
| `via` | The package the operation started in (`undici`), or the program of a process without the JS hook that the site started (`git`). None when the site made it itself |
| `target` | A target pattern |
| `reason` | Why, written by whoever accepted it (optional) |

An operation is explained by an entry with the same site, kind and `via`, whose pattern matches the target. The key is the function, not the line: edits inside a function do not change the snapshot. Test code is not in it (its operations are judged by `allow.tests`).

Target patterns:

- Paths: `*` is one path segment, `?` one character, `**` any depth (`dir/**` matches `dir` itself too).
- `net`: `host:port` (`*` is any string), or `unix:/path`.
- `exec`: a path, or a name without `/` (compared with the base name).
- Variables: `{tmp}` (the sandbox's temporary directory), `{home}`, `{node}` (the Node.js executable), `{root}` (the directory of `pawtrail.json`), `{cwd}`, `{hosttmp}` (the temporary directory outside the sandbox), `{coverage}` (where coverage goes), and those defined in `vars` in the settings.

When `accept` adds an entry, its target is made from the targets seen: the variables put back, a program's absolute path made its name, and what varies from run to run made `*` (the random part of a `mkdtemp` directory, other random names that mix letters and digits, times, process ids, ephemeral ports). What only the tool knows goes in `snapshot.generalize` in the settings. **Use names that mean something**: for a tool that writes into the repository it works on, `"repo": "{tmp}/*"` in `vars`, and `{repo}/**` in the entry (`accept <n> --as '{repo}/**'`, or by editing the file). The entry states the intent; the settings state what it corresponds to in the tests.

The first snapshot of a tool: run the tests, then `pawtrail accept --all`, and read `pawtrail.snap` as you would read a diff. The details are in [docs/snapshots.md](docs/snapshots.md).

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

The parent process of `node --test` (the test runner) does not get the recording hook from `--import`: the child processes it starts are an entry of `<command>` with `via` `node` (`exec {node}`).


## Verdicts

| Verdict | Failure? | Meaning |
|---|---|---|
| A new operation | failure | No entry of the snapshot explains it: another function, kind, package or program, or a target outside the entry's pattern. That includes an operation of the runtime with no frame of your code (`<runtime>`; follow-ups such as the deletions of the children of an `rm -r` excepted), a syscall that strace saw in a process with the JS hook but no record of the hook explains (the hook was bypassed: "seen only by strace"), and an operation of a process without the JS hook (a child started with an empty environment, for example; put to the function that started it, with "started by") |
| Test code outside allow.tests | failure | |
| An attempt the sandbox denied | failure | `EROFS`, `EACCES`, `EPERM` (writes), `ENETUNREACH` and the like (connections) |
| No or broken records of the run | failure | strace's record or the exit status is missing, the test command did not start, or the recording self-check did not see one of its steps. Nothing was audited, so this is never "no failures" |
| The test command failed | failure | |
| Coverage has floors but could not be measured | failure | `coverage` has floors, but no file of `sources` got coverage (Node.js did not run, a Rust-only tool, broken coverage files, or only other scripts' coverage) |
| Coverage below the floor | failure | Only when `lines`, `functions` or `branches` is set in `coverage` |
| A malformed coverage exclusion | failure | A `// coverage: ignore` without a reason (after ` -- `), or a `start` without a `stop` (or the reverse) |
| An entry no operation matched | reported only | The tests did not reach it this time, or the code no longer does it (`pawtrail prune`) |
| An untested external operation call: no test reached the line | reported only | The call's line did not run. `dynamic` is judged by line coverage only |
| An untested external operation call: the line ran, but the operation did not happen | reported only | An operation in a process without the hook, for example, or a call that made none |

## How it works

- **Sandbox**: `strace … -- bwrap --ro-bind / / --bind <out>/hook --bind <out>/coverage --bind <tmp> <tmp> --unshare-net --unshare-pid -- <command>`. The file system is read-only; only the JS hook's records, the coverage output, a `TMPDIR` created for each run in the OS's temporary directory (`pawtrail-tmp-*`), and `writable` can be written. The network is the loopback only. `TMPDIR` is not put in the output directory (usually inside the repository under audit), because the "repositories" that tests create in their temporary directory would then see the real repository around them.
- **Recording self-check**: before the tests, `run` runs a probe in the same sandbox under the same strace. It writes, changes a mode (by path and through a descriptor), renames, removes, tries to write where the sandbox denies it, connects, sends a datagram and starts a process; for a tool with JavaScript sources, Node with the JS hook writes a file too. Each must show up in the probe's records (`<out>/probe/`). What does not is a failure ("No or broken records of the run", naming the steps), so a strace whose output pawtrail no longer reads, a sandbox that does not deny, or a hook that does not load fails the run on any machine instead of passing quietly.
- **Protecting the records**: strace traces bwrap and everything under it from outside the sandbox. The tests' processes live in another PID namespace and cannot see strace (they cannot write to its log through `/proc/<pid>/fd`), and the output directory is read-only to them, so they cannot change strace's record, the exit status, or where the temporary directory is. bwrap's own operations (the `mkdir` of its setup, for example) are left out of the record, and the PIDs inside the namespace that the JS hook records are mapped to strace's PIDs, which `strace --pidns-translation` adds to the return value of `clone`. The JS hook's records and the coverage are written from inside the tests' processes, so the test code can change them. The verdicts rest on strace's record; the JS hook adds the stacks and the test names (a syscall that the hook's records do not explain fails as "seen only by strace").
- **Deleting the output directory**: `run` deletes the output directory and creates it again. It deletes only a directory `run` made its own (marked with `.pawtrail-out`, which only `run` writes) or an empty directory: a non-empty directory without the mark is refused and left as it is, whatever its files are called (another tool's `coverage/` looks like pawtrail's). It also refuses the directory under audit, a directory containing it, the home directory, the temporary directory, and anything inside `writable`. The temporary directory of the previous run is deleted only if, after resolving `..` and links, it is a `pawtrail-tmp-*` directly in the OS's temporary directory. `--out` without a value is an error (an empty string is never taken for the current directory).
- **strace**: `strace -f -y` records creating, deleting and renaming files, changing their metadata (mode, owner, times, extended attributes; also through a descriptor opened read-only), `connect`, `sendto`, `sendmsg` and `sendmmsg` (with the address of each message: UDP), `execve` and `clone`. io_uring does operations without syscalls of their own, which strace could not see, so strace makes every `io_uring_setup` fail (as on a kernel without io_uring): programs fall back to plain syscalls, as libuv does. Threads are folded into their process with `clone(CLONE_THREAD)`, and child processes are tied to their parent. `EINPROGRESS` from a non-blocking `connect` counts as a connection. How a syscall is matched to a JS hook record depends on the operation (`mkdtemp`: the directory it created; recursive `rm`/`cp`: what is under it; `mkdir -p`: the parents; otherwise the same path).
- **JS hook** (`assets/hook.mjs`): loaded into every Node.js process that inherits the environment, with `NODE_OPTIONS=--import=…`. It wraps the writing functions of `fs` (with `fchmod`, `fchown`, `futimes`, `ftruncate`, whose target is the descriptor's path), `net.Socket#connect`, `tls.connect`, `dgram` (UDP: `connect` and `send`), `fetch`, `child_process`, `Worker` and `process.dlopen`, and records the targets and the stacks. It wraps `test`/`it` of `node:test` to carry the test name with `AsyncLocalStorage`, and passes it to child processes in an environment variable. It only calls the original functions with the same arguments; it does not change what they do.
- **Recording the arguments**: the arguments of the calls in the report are recorded so that secrets are not kept. Environment variables and headers: names only. Data, the standard input of child processes (`input`), and options for credentials, keys and certificates: only that they were passed. Secrets inside strings (private keys, tokens of the major services, `Bearer …`, named values such as `token=…`, the value after an option such as `--password VALUE`, passwords in URLs) are replaced with `<secret>`. A value is hidden as far as the shell reads it as one word (quoted or escaped values such as `'a b'`, `"a b"`, `a\ b` included), and the value after a secret option is hidden even when it starts with `-`. The same rules apply to the JS hook's records and to strace's arguments (also to the command lines that describe processes). strace's arguments are decoded string by string before they are hidden, then cut to 300 characters; a string that was cut short is dropped, since the rest cannot be checked. The test command in `manifest.json` and the reports is masked the same way, and compared by the hash of the command as configured. This works by patterns, so a secret without a known shape (just a long random string) can remain. The records themselves (`strace.log`, `hook/`, `coverage/`) are what the processes did, not masked: share the reports, not the records (a public repository's workflow artifacts can be downloaded by anyone).
- **Coverage**: every process in the sandbox gets `NODE_V8_COVERAGE`, and V8's output is merged into the coverage of `sources` (code counts as reached if any process ran it). Branches are V8's blocks; the empty ranges V8 adds after a `return` and the like (only white space, brackets or comments) are not counted. A child process started with an empty environment does not get it, so the tool under audit has to pass it on: for example, set an environment variable (`MYTOOL_COVERAGE_DIR`, say) to `{coverage}` with `env` in the settings, and have the tool pass it to the child's `NODE_V8_COVERAGE` when it is set. Node.js 22 writes no coverage for a process run with `--permission`, so to get the coverage of such a child, leave `--permission` out in the tests (the outer sandbox remains).
- **UDP**: the hook keeps the stack of each socket's creation and records its `connect` and `send` with that stack first: they are the operations of the function that created the socket.
- **Sites**: from a stack, pawtrail takes the innermost frame outside `node_modules` (your code, or the test code) and the package of the innermost frame (`node_modules/<pkg>`, or a crate). A callback of yours that a package calls is the site; a test's callback makes the operation the test's. The frame's line is mapped to the function around it by parsing the file (`src/sites.rs`, with oxc and syn).

## Trust boundary

pawtrail is for checking that **your own** tool's code makes no unintended external operations. It is not an isolation environment for running untrusted code (code that may be malware) safely.

- The tests can read the whole file system, the home directory included (they can write only where described above), so that they can read the toolchains, packages and configuration they depend on.
- The tests inherit the environment variables of the process that started pawtrail.
- So do not use it to audit untrusted code on a machine that holds secrets (cloud credentials, SSH keys, tokens). In CI, give the audit job no secrets.
- The sandbox stops writing outside the allowed places and connecting to the network outside the loopback. It does not promise to stop secrets from leaving: the tests can put what they read on standard output and standard error (kept in CI's logs), into the allowed places (the temporary directory, `writable`, the coverage and the JS hook's records), or to a server on the loopback.

To report a vulnerability, see [SECURITY.md](SECURITY.md).

## Rust tools

If `sources` holds `.rs` files, pawtrail treats the tool as a Rust tool. There is no JS hook, so the origins come from the stacks.

- **lint** (`src/lint_rs.rs`): reads the source with `syn`, and takes as sinks the external operations of the standard library (`std::fs::write`, `File::create`, `OpenOptions`, `Command::new`, `TcpStream::connect`, ...), HTTP crates (`ureq`, `reqwest`, ...), and loopholes (raw system calls through `libc`, `extern` blocks, `libloading`). Names are resolved through the file's `use` items. Code in `#[cfg(test)]` and `#[test]` is test code.
- **Records**: strace runs with `-k` and gives the stack of every system call (binary and offset in it). pawtrail maps them to source lines with the binary's line tables (DWARF; inlined functions get a line each). Release builds need line tables too (`debug = "line-tables-only"` in `[profile.release]` of `Cargo.toml`).
- **Frame pointers**: strace's unwinder (libdw) can give up in code without frame pointers. pawtrail then cannot tell the origin and judges the operation as one of a process without the hook (the report shows how many). Build the tool under audit with `-C force-frame-pointers=yes` (`RUSTFLAGS`, or `[build] rustflags` in `.cargo/config.toml`). pawtrail itself sets it in `.cargo/config.toml`.
- **Started processes**: the child of the `posix_spawn` that `Command` uses keeps no stack, so the line that started it comes from the stack of the `rt_sigprocmask` the parent calls just before (for a fork, from the child's `execve`). Where the kernel or a container's seccomp has no `clone3`, glibc tries it, gets `ENOSYS` and falls back to `clone`: the failed `clone3` started nothing, and its stack does not take the place of the `rt_sigprocmask`'s. A process that no line of the tool started directly is put to the code that started the process that started it, up the tree (a test starts bwrap, and bwrap the process that makes its mount points).
- **Verdicts**: as for the JS hook. Skipping the standard library's frames, the site is the innermost frame of the tool's code, and `via` the crate of the innermost frame if it is in one (for a git dependency, the name is the repository's); in `tests` or in `#[cfg(test)]`, `allow.tests`. Processes without line tables (cargo, gcc, ...) are put to the code that started them, with the program as `via`, or to `<command>`.
- **Build the tests right before the run** (`cargo test --no-run` with the same profile and options as the test command, then `pawtrail run`). Otherwise cargo does more than run the tests, inside the sandbox, and it shows up as new operations at `<command>`: after a change to the sources or the tests, it compiles (`rustc`, `cc`, the linker: tens or hundreds of operations); after another cargo command on the same `target` (`cargo clippy`, for example), it asks `rustc` for its version again and writes `target/.rustc_info.json`. Do not accept them: build, then run again.
- **Not yet**: coverage of Rust code (`-C instrument-coverage`) and test names.

### pawtrail audits itself

pawtrail audits itself (`pawtrail.json`, and in CI). It runs its tests with `cargo test` in its sandbox and ties the operations of its Rust code to their origins through the stacks (build the tests right before: `cargo test --release --no-run`; see [Rust tools](#rust-tools)).

```bash
cargo test --release --no-run && ./target/release/pawtrail run .
```

- The tests that nest the sandbox (the two that actually audit the fixtures) skip themselves there before starting anything, even with `PAWTRAIL_REQUIRE_SANDBOX` set: a process can have only one tracer, so strace cannot run under strace. The other tests (verification, lint, classification, reports, CLI, preparing a run) are audited.
- Its snapshot (`pawtrail.snap`, 14 entries) is what the tests make pawtrail do: preparing a run, writing the reports and the snapshot, removing the previous temporary directory (with `rm`), creating a writable directory, and what cargo does to run the tests (`<command>`, via `cargo`). Starting the sandbox and the recording self-check are reached only by the tests that cannot be nested: they are not in the snapshot, and the report lists their sinks as untested external operation calls.
- The tests of the JS hook (`tests/hook.rs`, and the ones that check it hides secrets) start a Node.js with the hook directly. To the audit, that Node.js's operations look like those of a process without the hook (its hook writes its records outside the audit), so they are put to the test that started it, and `allow.tests` lets them write in the temporary directory, start `true` and `sh`, and connect on the loopback (`127.0.0.1`, and `::1`: Node tries both for `localhost` where `/etc/hosts` has both).
- The directories the tests give pawtrail are variables of its `pawtrail.json`: `{out}` (given with `--out` and `--report`; the tests make them as `{tmp}/pawtrail-out-*`) and `{project}` (a project with its `pawtrail.json` and `pawtrail.snap`). So the entries say `{out}/**` and `{project}/pawtrail.snap`, not `**`.
- pawtrail's own `mkdtemp` (Rust) names its directories with 6 random letters and digits: a rule of `snapshot.generalize` makes them `*`. The tests' temporary directories end in a run of digits, which the built-in rules make `*`.
- The coverage in the self-audit's report is of the JavaScript in `assets/` only (pawtrail does not measure the Rust coverage of the tools it audits yet). The coverage of pawtrail's Rust code is measured by the `coverage` job in CI, with cargo-llvm-cov, with floors (lines 95%, functions 93%); its branch coverage, by the `branch-coverage` job on nightly Rust, for information.

## Example: the fixtures

`tests/fixtures/` holds small examples shaped like Node.js tools, each with its `pawtrail.snap`. All their `node --test` tests pass.

| Fixture | What it is | Result of the audit |
|---|---|---|
| `good` | `src/app.mts` writes to its output; its snapshot says `save` writes `{out}/**` (with `"out": "{tmp}/*"` in the settings) | No failures. Line and function coverage 100% |
| `bad` | The same write, with a snapshot that is too narrow (`{out}/only-here/**`), plus a write into the home directory, and `globalThis['fe' + 'tch']('http://192.0.2.1/')`, which slips past the lint | Fails: the 3 new operations and the 2 denied attempts above |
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

## Implementation and tests

pawtrail is one Rust binary (its modules, and what they write: [docs/architecture.md](docs/architecture.md)). It parses JavaScript and TypeScript with [oxc](https://oxc.rs/), and reads the sinks and the classification of code that never ran in the shape of the TypeScript compiler's syntax tree (`src/ast.rs`). The recording hook (`assets/hook.mjs`) and the report page (`assets/report/`) are embedded in the binary.

It was first written in TypeScript, then ported to Rust with both implementations side by side, comparing their output on the same input until they agreed (the lint on more than 600 files, about 150,000 classifications, sandbox runs, and the records and the four reports of the audit of a real Node.js tool). The TypeScript implementation is kept as test input in [tests/corpus/](tests/corpus/README.md).

```bash
cargo test --release   # without bwrap and strace, the tests that run the sandbox skip themselves (CI makes them required with PAWTRAIL_REQUIRE_SANDBOX=1)
```

| Tests | What they cover |
|---|---|
| `tests/units.rs` | Patterns, stacks, strace (recording from outside the sandbox, mapping PID namespaces), lint (including what counts as Rust test code, and the `// pawtrail:` comments it reads), hiding secrets, coverage, classification, HTML, the pull request comment |
| `tests/verify.rs` | Every verification rule against a snapshot (sites, `via`, `<runtime>` and `<command>`, the generalized entries, the numbers), matching with strace (resolving links and `..`), coverage that could not be measured, hiding secrets in the JS hook's arguments, and real sandbox audits of the fixtures |
| `tests/cli.rs` | Preparing a run (whether the output directory and the previous temporary directory may be deleted), options without values, the arguments of bwrap and strace, `verify` failing without records, and the loop of a snapshot: `verify`, `review`, `accept` (`--as`, `--reason`), `prune`, `snapshot import`, numbers refused once the snapshot has changed |
| `tests/hook.rs`, `tests/hook/hook.test.mjs` | The JS hook's own tests, in Node under the hook: every wrapped function (fs by path, URL, Buffer and descriptor; net, tls, fetch, dgram; child processes; workers; addons), the targets, secrets kept out of the records, the test names, one record per call |
| `tests/properties.rs` | Property-based tests (proptest): the path, number, URL and string helpers against Node.js itself on thousands of generated inputs; path patterns against a separate model of the documented globs; strace strings, annotations, stack frames and line ranges parse back; no secret survives masking; lint on generated programs; `verify` on random runs (deterministic, failures and captures agree, no secret in the reports, and nothing new once every new operation's entry is accepted) |
| `fuzz/` | Fuzz targets (cargo-fuzz, nightly): strace's output (as text, and generated from its grammar, parsed back to exactly what was generated), masking, the JavaScript and Rust lint, patterns, stack traces, V8 coverage, hook records with strace, the reports, `pawtrail.json`. A minute per target on every pull request, an hour every week (`.github/workflows/fuzz.yml`) |
| `tests/golden.rs` | Agreement with the lint and the classification of the TypeScript implementation (`tests/golden/`): on the TypeScript implementation's own source, the sinks and annotations, and the classification of about 7,800 ranges. If a change is intended, rewrite them with `PAWTRAIL_UPDATE_GOLDEN=1 cargo test` |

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

- Only what the tests reach is recorded. The unused entries and the untested external operation calls show the gaps.
- The lint reads one file at a time, without types. A module passed as an argument, `globalThis[a computed name]` and the like are invisible to it; the records of the run make up for that.
- The JS hook can be bypassed. Matching with strace finds that as "seen only by strace".
- Matching strace with the hook is approximate: host names and IP addresses are matched by port, and the children of `rm -r` and `mkdtemp` by path prefix.
- The sandbox works per process. Misuse within what is allowed cannot be stopped.
- It is not suited to isolating untrusted code (see [Trust boundary](#trust-boundary)).
- For Rust tools, source lines outside the directory under audit (line tables of other programs, path dependencies in a parent directory) are not taken for the tool's code. An operation with only such frames is judged as one of a process without the hook.
- Coverage and test names for Rust tools, and recording file reads, are not supported yet.

## License

Apache License 2.0. See [LICENSE](LICENSE) and [NOTICE](NOTICE).
