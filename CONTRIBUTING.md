# Contributing

## Setup

You need Linux, Rust (the version is pinned in `rust-toolchain.toml`; rustup installs it), Node.js 22 or later for the tests whose fixtures are Node.js tools, and bubblewrap and strace for the tests that run the sandbox (see "Requirements" in the README).

```bash
cargo fmt --check
cargo clippy --all-targets --locked -- -D warnings
PAWTRAIL_REQUIRE_SANDBOX=1 cargo test --release --locked
cargo build --release --locked
./target/release/pawtrail lint .
./target/release/pawtrail run .   # pawtrail audits itself
```

Enable the repository's git hooks once: `git config core.hooksPath .githooks` (`commit-msg` refuses a message that links a Claude Code session).

Without bubblewrap or strace, the tests that run the sandbox skip themselves, saying so. `PAWTRAIL_REQUIRE_SANDBOX=1` turns the skip into a failure; CI sets it.

The coverage of the Rust code, as the `coverage` job in CI measures it:

```bash
cargo install cargo-llvm-cov --locked && rustup component add llvm-tools-preview   # once
cargo llvm-cov --release --summary-only --fail-under-lines 95 --fail-under-functions 93
# branches, on nightly Rust (rustup toolchain install nightly --component llvm-tools-preview)
cargo +nightly llvm-cov --branch --release --summary-only
```

When a change lowers the coverage below the floors, add tests rather than lowering the floors. When it rises well above them, raise them in `.github/workflows/pawtrail.yml` (and in `docs/architecture.md`).

## Tests

| Tests | What they cover |
|---|---|
| `tests/units.rs` | Patterns, stacks, strace (recording from outside the sandbox, mapping PID namespaces), lint (including what counts as Rust test code), hiding secrets, coverage, classification, HTML, the pull request comment |
| `tests/verify.rs` | Every verification rule against a snapshot (sites, `via`, `<runtime>` and `<command>`, the generalized entries, the numbers), matching with strace (resolving links and `..`), coverage that could not be measured, hiding secrets in the JS hook's arguments, and real sandbox audits of the fixtures |
| `tests/cli.rs` | Preparing a run (whether the output directory and the previous temporary directory may be deleted), options without values, the arguments of bwrap and strace, `verify` failing without records or with broken ones, `--manifest`, and the loop of a snapshot: `verify`, `review`, `accept` (`--as`, `--reason`), `prune`, numbers refused once the snapshot has changed |
| `tests/hook.rs`, `tests/hook/hook.test.mjs` | The JS hook's own tests, in Node under the hook: every wrapped function (fs by path, URL, Buffer and descriptor; net, tls, fetch, dgram; child processes; workers; addons), the targets, secrets kept out of the records, the test names, one record per call |
| `tests/properties.rs` | Property-based tests (proptest): the path, number, URL and string helpers against Node.js itself on thousands of generated inputs; path patterns against a separate model of the documented globs; strace strings, stack frames and line ranges parse back; no secret survives masking; lint on generated programs; `verify` on random runs (deterministic, failures and captures agree, no secret in the reports, and nothing new once every new operation's entry is accepted) |
| `tests/golden.rs` | The lint and the classification of every JavaScript and TypeScript file of `assets/` and `tests/` (`tests/classify/shapes.mts` holds the shapes the others lack), against `tests/golden/` |
| `fuzz/` | Fuzz targets (cargo-fuzz, nightly): strace's output (as text, and generated from its grammar, parsed back to exactly what was generated), masking, the JavaScript and Rust lint, patterns, stack traces, V8 coverage, hook records with strace, the reports, `pawtrail.json`. A minute per target on every pull request, an hour every week (`.github/workflows/fuzz.yml`) |

### Property-based tests and fuzzing

`tests/properties.rs` runs with `cargo test` (proptest). The tests that compare with Node.js skip themselves without it. When a property fails, proptest shrinks the input and records its seed in `tests/properties.proptest-regressions`: commit that file, so the case is tried first from then on.

Fuzzing needs nightly Rust and cargo-fuzz:

```bash
rustup toolchain install nightly && cargo install cargo-fuzz --locked
cd fuzz && cargo +nightly fuzz list
./run.sh 60 4          # every target for 60 seconds, 4 at a time (seeds/ -> corpus/; crashes in artifacts/<target>/)
cargo +nightly fuzz run strace corpus/strace       # one target, until stopped
cargo +nightly fuzz tmin strace artifacts/strace/crash-...   # the smallest input that still crashes
```

`strace_grammar` does not mutate text: it generates syscalls from strace's grammar, prints them as strace does, and checks that the parser gives back exactly what was generated. When strace's output gains a form pawtrail reads, add it to that grammar too.

A crash is a test to add: put the minimized input in a unit or property test, fix the code, and keep the input in `fuzz/seeds/<target>/` when it is a useful starting point. In the `lint_rs` target every line number is 0: proc-macro2 turns source locations off under `cfg(fuzzing)`.

### Mutation testing

[docs/mutation-testing.md](docs/mutation-testing.md) is the method: how to run cargo-mutants (`scripts/mutants.sh` on a machine of its own), and what to do with each mutant the tests miss. CI does not run it (a run takes hours): run it on the lines a change touches before its pull request.

[docs/architecture.md](docs/architecture.md) describes the modules, the files a run writes, and where to change what.

## Making a change

- Code, comments, messages and tests are in English. The documentation is in English with a Japanese version (`README.ja.md`, `docs/ja/`): change both in the same pull request. Write the English, then translate the documents it changed with `scripts/translate-ja.py <files>` (Gemini, from the English alone, with the terms of `scripts/ja-terms.tsv`), and adjust the Japanese once at the end of the pull request: anchors into other documents, the tool's Japanese output in examples, terms the table lacks (add them to it).

- The reports and the terminal output come in English (the default) and Japanese (`--lang ja`). A new text needs both: `Lang::pick` in Rust (`src/lang.rs`), `t(en, ja)` in the report page (`assets/report/report.js`). `report.json` holds identifiers and English only.
- A change to behavior needs a test.
- A new external operation in pawtrail's own code is a new entry of its `pawtrail.snap`: the self-audit in CI (`pawtrail run .`) fails until it is accepted. Run the self-audit ([docs/reference.md](docs/reference.md#pawtrail-audits-itself)), read the new operations (`pawtrail review`), accept them with a reason (`pawtrail accept <n> --reason <text>`), and commit `pawtrail.snap` with the change.
- `tests/golden/` holds the expected output of the lint, the classification, verify and the reports. If a change to them is intended, rewrite them with `PAWTRAIL_UPDATE_GOLDEN=1 cargo test --release` and explain the difference in the pull request.
- Describe what changed in `CHANGELOG.md` under `[Unreleased]`.
- Branch names start with a type: `feat/`, `fix/`, `hotfix/`, `docs/`, `refactor/`, `test/`, `perf/`, `build/`, `ci/`, `chore/` or `release/`. GitHub refuses to create other branches (the ruleset in `.github/rulesets/branch-names.json`; `scripts/apply-rulesets.sh` applies it, with admin rights).
