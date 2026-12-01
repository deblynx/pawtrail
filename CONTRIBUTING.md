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

Without bubblewrap or strace, the tests that run the sandbox skip themselves, saying so. `PAWTRAIL_REQUIRE_SANDBOX=1` turns the skip into a failure; CI sets it.

The coverage of the Rust code, as the `coverage` job in CI measures it:

```bash
cargo install cargo-llvm-cov --locked && rustup component add llvm-tools-preview   # once
cargo llvm-cov --release --summary-only --fail-under-lines 95 --fail-under-functions 93
# branches, on nightly Rust (rustup toolchain install nightly --component llvm-tools-preview)
cargo +nightly llvm-cov --branch --release --summary-only
```

When a change lowers the coverage below the floors, add tests rather than lowering the floors. When it rises well above them, raise them in `.github/workflows/pawtrail.yml` (and in `docs/architecture.md`).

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

[docs/mutation-testing.md](docs/mutation-testing.md) is the method: how to run cargo-mutants (`scripts/mutants.sh` on a machine of its own), and what to do with each mutant the tests miss. A pull request's CI runs it on the lines it changes.

[docs/architecture.md](docs/architecture.md) describes the modules, the files a run writes, and where to change what.

## Making a change

- Code, comments, messages and tests are in English. The documentation is in English with a Japanese version (`README.ja.md`, `docs/ja/`): change both in the same pull request. Write the English, then translate the documents it changed with `scripts/translate-ja.py <files>` (Gemini, from the English alone, with the terms of `scripts/ja-terms.tsv`), and adjust the Japanese once at the end of the pull request: anchors into other documents, the tool's Japanese output in examples, terms the table lacks (add them to it).

- The reports and the terminal output come in English (the default) and Japanese (`--lang ja`). A new text needs both: `Lang::pick` in Rust (`src/lang.rs`), `t(en, ja)` in the report page (`assets/report/report.js`). `report.json` holds identifiers and English only.
- A change to behavior needs a test.
- A new external operation in pawtrail's own code is a new entry of its `pawtrail.snap`: the self-audit in CI (`pawtrail run .`) fails until it is accepted. Run the self-audit (README, "pawtrail audits itself"), read the new operations (`pawtrail review`), accept them with a reason (`pawtrail accept <n> --reason <text>`), and commit `pawtrail.snap` with the change.
- `tests/golden/` holds the results of the TypeScript implementation that pawtrail was ported from (`tests/corpus/README.md`). If a change to the lint or the classification is intended, rewrite them with `PAWTRAIL_UPDATE_GOLDEN=1 cargo test --release --test golden` and explain the difference in the pull request.
- Describe what changed in `CHANGELOG.md` under `[Unreleased]`.
