# Architecture

English | [日本語](ja/architecture.md)

How the code is put together, for those who change it. For what pawtrail does and why, see [design.md](design.md); for how to use it, the [README](../README.md).

## The whole

pawtrail is one Rust binary (`src/main.rs` calls `cli::run`). Its commands `lint`, `run` and `verify` are three lengths of one pipeline; `review`, `accept`, `prune` and `snapshot import` work on the snapshot and the last verify's `report.json`:

```mermaid
flowchart LR
  subgraph lint["lint"]
    L1["lint.rs / lint_rs.rs<br/>sinks"]
  end
  S["pawtrail.snap<br/>(accept, prune, snapshot import)"]
  subgraph run["run (lint, then)"]
    R1["run.rs<br/>strace → bwrap → the tests"]
    H["assets/hook.mjs<br/>in every Node.js process"]
  end
  subgraph out["output directory (--out)"]
    O1["strace.log"]
    O2["hook/*.jsonl"]
    O3["coverage/*.json"]
    O4["exit-code, tmpdir"]
  end
  subgraph verify["verify (run, then; or alone)"]
    V1["strace.rs, stack.rs, symbolize.rs<br/>read the records"]
    V2["coverage.rs, classify.rs<br/>coverage, classification"]
    V3["verify.rs, sites.rs, snapshot.rs<br/>findings and captures"]
    V4["report.rs + assets/report/<br/>report.md, comment.md, report.json, report.html"]
  end
  L1 --> R1
  R1 --> O1
  H --> O2
  H --> O3
  R1 --> O4
  O1 --> V1
  O2 --> V3
  O3 --> V2
  O4 --> V3
  L1 --> V3
  S --> V3
  V1 --> V3
  V2 --> V3
  V3 --> V4
```

- `lint` reads the sources and stops there.
- `run` deletes the output directory, starts the tests in the sandbox under strace, writes the records, and goes on to `verify`.
- `verify` reads the records of an earlier `run` again; nothing it does needs the sandbox. Changing `pawtrail.snap` or `pawtrail.json` and running `verify` shows the effect without running the tests again.
- `run --manifest` and `verify --manifest` then compare the new `manifest.json` with a given one (`manifest::compare`); `verify --manifest` with records made elsewhere (another root in `run.json`) or none checks the inputs only, without judging (docs/provenance.md).
- `accept` and `prune` change `pawtrail.snap` by the numbers in the last `report.json` (refused once the snapshot has changed since: `report.json` keeps its fingerprint), then go on to `verify`. `review` prints the differences of the last `report.json`. `snapshot import` carries the reasons of `// pawtrail:` annotations to the entries (once, when moving from annotations).

## Modules

| Module | Role | Uses |
|---|---|---|
| `cli` | The command line: options, the order of the steps, writing the reports, `review`, `accept`, `prune`, `snapshot import`, the exit code (0 passed, 1 problems or failures, 2 errors) | almost everything |
| `config` | `pawtrail.json`: what to lint, the command, `env`, `writable`, `vars`, `allow.tests`, `ignore`, `coverage`, `snapshot.generalize` | `patterns`, `snapshot` |
| `snapshot` | `pawtrail.snap`: the entries (site, kind, via, target, reason), reading and writing the file, which entry explains an operation, and generalizing a target into an entry's pattern | `patterns` |
| `manifest` | `manifest.json`: SHA-256 of the inputs, the records and the programs the tests ran (`run.json`), the result's digest by what does not vary from run to run, and how far to trust the run (`Trust`) | `snapshot`, `strace` |
| `sites` | The function a source line is in, by its qualified name (`file#Type::method`, `file#Class.method`, `file#outer/inner`, `<module>`), with oxc and syn: the key of the entries | `ast` |
| `patterns` | Target patterns (`*`, `**`, `host:port`, `unix:/path`, base names for `exec`) and the variables (`{tmp}`, `{home}`, ...) | |
| `lint` | The sinks of JavaScript and TypeScript (and the `// pawtrail:` annotations left from before the snapshot, read for `snapshot import`) | `ast`, `lint_rs` |
| `ast` | A flat syntax tree from oxc, shaped like the TypeScript compiler's (the first implementation used it; its results are `tests/golden/`) | |
| `lint_rs` | The same for Rust, with `syn`: the standard library's external operations, HTTP crates, loopholes, and what counts as test code | |
| `run` | Prepares the output directory (and refuses to delete anything else), builds the strace and bwrap command line, writes the hook, runs the tests | `config`, `strace` |
| `strace` | Parses `strace -f -y -k` into operations per process: threads folded into processes, children tied to parents, PIDs across namespaces, the stacks | |
| `stack` | Parses V8 stack traces into frames, and tells your code, dependencies (`node_modules/<pkg>`) and the runtime apart | |
| `symbolize` | Maps the stacks of strace `-k` (binary + offset) to source lines with the binary's line tables (DWARF, addr2line), and tells your code, crates and the standard library apart | `strace` |
| `coverage` | Line, function and branch coverage from V8's output (`NODE_V8_COVERAGE`), and the `// coverage: ignore` exclusions | |
| `classify` | The classification (high / check / low) of code that never ran and of exclusions, by the shape of the code | `ast`, `coverage` |
| `verify` | The check itself: joins the hook's records, strace's records, the snapshot and the policy into findings (`Finding`, the new operations numbered with the entry each would add) and the list of everything captured (`Capture`); the rules (`RULES`) | most of the above |
| `report` | `report.md`, `comment.md`, and the data and page of `report.html` | `verify`, `coverage`, `classify` |
| `lang` | The language of the reports and of the output (English, or Japanese with `--lang ja`) | |
| `util` | Helpers that behave like the Node.js functions the reports were first written with (paths, number formatting, string comparison), and hiding secrets in arguments (`redact`) | |

Two files in `assets/` are embedded in the binary with `include_str!`:

- `assets/hook.mjs`: the recording hook. Plain JavaScript, because it runs inside the Node.js processes under audit (`NODE_OPTIONS=--import=…`). It wraps the functions that make external operations, writes one JSON line per operation, and passes the test name to child processes in `PAWTRAIL_TEST`.
- `assets/report/report.js` and `report.css`: the page of `report.html`. It builds everything from the JSON embedded in the page, with `textContent` only (the data holds paths, test names and source code written by others), and uses no network.

## The output directory

`--out`, by default `<dir>/.pawtrail/`. `run` writes the records; `run` and `verify` write the reports (or `--report` does, elsewhere).

| File | Written by | Content |
|---|---|---|
| `.pawtrail-out` | `run` | The mark that lets `run` delete this directory next time |
| `strace.log` | strace, outside the sandbox | Every recorded syscall, with `-y` (paths of file descriptors) and, for Rust tools, `-k` (stacks) |
| `hook/hook-<pid>-<n>.jsonl` | the JS hook, inside the sandbox | One JSON object per line: `kind` (`start`, `fs.write`, `net`, `exec`, ...), `op`, `target`, `pid`, `test`, `stack`, `params` (arguments with secrets hidden), ... |
| `coverage/*.json` | V8, inside the sandbox | `NODE_V8_COVERAGE` output of every Node.js process |
| `probe/` | `run` | The recording self-check: its strace records, the JS hook's and V8's (see "Recording self-check" in the README) |
| `exit-code` | `run` | The exit code of the test command |
| `run.json` | `run`, after the tests | What only the run knows: the pawtrail that ran, the machine, the programs the tests ran with their SHA-256 |
| `manifest.json` | `run`, `verify` | What the result was made from, by SHA-256, the result's digest, how far to trust the run (also in `report.json`) |
| `tmpdir` | `run` | Where the sandbox's `TMPDIR` was (in the OS's temporary directory), so that `verify` can expand `{tmp}` and the next `run` can delete it |
| `report.md`, `comment.md`, `report.html` | `run`, `verify` | The reports, in the language of `--lang` |
| `report.json` | `run`, `verify` | `snapshot` (the fingerprint of the `pawtrail.snap` it was compared with), `summary`, `findings`, `entries` (the snapshot, with how often each entry was seen), `captures`, `coverage`. Identifiers (rule ids, settings) and English, whatever the language. `review`, `accept` and `prune` read it |

The records written inside the sandbox (`hook/`, `coverage/`) can be changed by the code under audit; `strace.log`, `exit-code` and `tmpdir` cannot. So the verdicts rest on strace's record, and the hook's records only add stacks and test names (see "Protecting the records" in the README).

## Inside `verify`

1. Read the records: strace's operations per process (`strace`), the hook's records (`read_hook_logs`), the coverage (`coverage`, then `classify`).
2. For each hook record: who made it (`Who`): the innermost frame outside the packages, mapped to its function (`sites`), with the package of the innermost frame as `via`; test code by its file. Then decide: `ignore`, a connection inside a call judged already (`fetch`), a follow-up of an earlier write (`rm -r`), `allow.tests` for test code, else an entry of the snapshot that explains it, or a new operation; and match it with the syscall behind it in strace's record. The matching uses indexes by process and target, so that it stays linear.
3. For each strace operation that no hook record explains: in a Rust process, who made it by its stack (`symbolize`); in a process with the hook, `<runtime>` (seen only by strace); in a process without the hook, the function that started the process (from the hook's record of the start or the spawn's stack), or `<command>`, with the program as `via`. Then the same decision.
4. Attempts the sandbox denied (`EROFS`, `ENETUNREACH`, ...), missing records, a failed test command, coverage floors and malformed exclusions become findings too.
5. Entries that explained nothing (unused entries), and untested external operation calls (sinks in functions with no entry of their kind; by coverage: never reached, or reached without a record), become reported-only findings.
6. Sort: findings by the order of `RULES`, then by site; number the new operations, then the unused entries; captures by failure, then by what allowed them. A new operation's entry has its target generalized (`snapshot::generalize`, with the prefixes of the run's `mkdtemp` calls).

## Where to change what

| To … | Change |
|---|---|
| recognize a new sink in JavaScript | `lint.rs` (the static sink), `assets/hook.mjs` (the runtime record), and `verify.rs` if the new kind needs its own matching with strace |
| recognize a new sink in Rust | `lint_rs.rs` |
| add a verdict | `RULES` in `verify.rs` (id, English, Japanese), where it is decided in `verify.rs`, and the verdict tables of both READMEs |
| change how a function is named in a site | `sites.rs`, and the table of sites in `docs/snapshots.md` (both languages) |
| change what an entry's target is made of | `generalize` in `snapshot.rs`, and "Targets" in `docs/snapshots.md` (both languages) |
| add or change a text of the reports | `report.rs` with `Lang::pick`, `assets/report/report.js` with `t(en, ja)`: always both languages |
| change the sandbox | `run.rs` (`sandbox_args`), and "How it works" and "Trust boundary" in both READMEs |

A new external operation in pawtrail's own code is a new entry of its own `pawtrail.snap`: the self-audit in CI (`pawtrail run .`) fails until it is accepted (`pawtrail accept`) and `pawtrail.snap` is committed with the change.

## Tests

Besides the unit and end-to-end tests (the README's "Implementation and tests"): property-based tests in `tests/properties.rs`, which compare the helpers that imitate Node.js with Node.js itself and check the invariants of `verify` on random runs, and fuzz targets in `fuzz/` for every input the code under audit or its author can shape. They found bugs the other tests had not: `**` in the middle of a pattern needed a directory, `dirname` differed from Node's on doubled slashes, findings with different details were merged, and UDP was not recorded.

## Coverage of pawtrail itself

- **Rust**: the `coverage` job in CI measures the Rust code with cargo-llvm-cov while the tests run (the sandbox tests included), puts the summary in the job summary, and fails under its floors (lines 95%, functions 93%; they were 96.0% and 94.2% when the floors were set). Locally: `cargo llvm-cov --release` (needs `cargo install cargo-llvm-cov` and `rustup component add llvm-tools-preview`).
- **Rust branches**: the `branch-coverage` job measures them on nightly Rust (`cargo +nightly llvm-cov --branch`), for information only (85.4% when last measured, no file under 76%). It counts the conditions of `if`, `while`, `&&` and `||`, not `match` arms; its lines and regions are counted differently from the stable job's.
- **The JS hook**: its own tests (`tests/hook/hook.test.mjs`) cover 99.2% of its lines, all its functions and 78.9% of its branches (V8). The `coverage` job computes it with pawtrail itself and puts it in the job summary. The property test `the_hook_masks_like_pawtrail` checks that the hook masks secrets exactly as `util::redact` does.
- **The self-audit's coverage** (in its report and pull request comment) is the V8 coverage of the JavaScript in `assets/` only: pawtrail does not measure Rust coverage of the tools it audits yet. `assets/report/report.js` runs in a browser, never in the tests, so that number stays low; it is not the coverage of pawtrail.
