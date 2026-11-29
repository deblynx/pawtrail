# Mutation testing

English | [日本語](ja/mutation-testing.md)

Coverage says which code the tests *ran*. Mutation testing says which code the tests *check*: it changes the code one small step at a time (a `<` into `<=`, an `&&` into `||`, a function's body into `return Default::default()`), runs the tests on each change (a *mutant*), and reports the mutants no test noticed. A mutant that survives is a behavior the tests would let break unnoticed.

pawtrail uses [cargo-mutants](https://mutants.rs/). This document is the method: how to run it, how to read the results, and what to do with each surviving mutant.

## Setup

```bash
cargo install cargo-mutants --locked   # the version CI uses is in .github/workflows/mutants.yml
```

The repository holds what a run needs:

| Where | What |
|---|---|
| `Cargo.toml`, `[profile.mutants]` | The build profile of the mutants: not optimized (measured: a run takes 38% less than at opt-level 1; builds take half the time, tests a third more), with the line tables that one test needs (it maps the test binary's own addresses back to source lines) |
| `.cargo/mutants.toml` | cargo-mutants' settings: that profile, and the mutants left out on purpose, each with its reason (see "Equivalent mutants") |
| `PAWTRAIL_PROPTEST_CASES` | Fewer cases for the property tests (`200` is enough: a mutant they catch is caught in their first cases) |
| `PAWTRAIL_REQUIRE_SANDBOX=1` | The sandboxed tests must run, not skip: without them, every mutant of the sandbox's code would survive |

## Running

```bash
export PAWTRAIL_REQUIRE_SANDBOX=1 PAWTRAIL_PROPTEST_CASES=200
cargo mutants -j 2                         # the whole crate (about 1,650 mutants: two hours on 4 cores)
cargo mutants -j 2 --file src/verify.rs    # one file
cargo mutants -j 2 --re 'patterns::matches' # the mutants whose description matches
git diff main... -- src > pr.diff && cargo mutants --in-diff pr.diff   # only the lines a change touched
cargo mutants -j 2 --iterate               # again, skipping the mutants caught last time (after writing tests)
```

- **Run on a fixed tree.** cargo-mutants copies the source tree for each job, and a job can start after the run did: a run in a tree being edited tests some mutants on other code (here, tests whose golden files did not exist yet failed, and their mutants were counted as caught). Take a snapshot that nothing edits: `git worktree add --detach /tmp/pt-mutants HEAD`, and run there.
- **Split a long run.** `--shard k/n` runs the k-th of n parts; the weekly CI job runs four shards in parallel.
- **Leave the machine to it.** Other builds and tests on the same cores slow it down by half or more.
- `-j` is the number of mutants built and tested at once; each build uses several cores. `-j 2` suits 4 cores.

### On a machine of its own

A mutant is pawtrail with one of its checks broken, and pawtrail removes directories: the `--out` directory, the earlier
run's temporary directory. Its checks are double (where the directory is, and pawtrail's mark in it), so one mutant
cannot make it remove any directory; the sandbox's own settings are strings, which mutants do not change. Still, run it
where a mistake costs nothing:

- **Not as root**, as a user of its own, on a machine (or VM) without personal files or credentials.
- **The tests give pawtrail only throwaway directories** to clear, never the repository or `/`: `/` and the home are
  checked with `check_out_dir`, which removes nothing. Keep it so when writing tests.

`scripts/mutants.sh` runs it that way: it refuses to run as root (unless `MUTANTS_ALLOW_ROOT=1`, in a throwaway container or VM),
checks that bwrap can make a sandbox, strace and Node 22 are there, looks at what the machine has free and limits the
run's memory to it (below), picks the number of jobs from the idle cores (a quarter of them) and that limit (4 GB a
job), raises the tests' timeout floor (a loaded machine is slower than the unmutated run alone, and a timeout counts as
caught), and writes the machine, the plan, the versions and the commit to `mutants.out/machine.txt`.

```bash
scripts/mutants.sh --check                  # first: what the machine has free, the limit and the jobs it would take
scripts/mutants.sh                          # the whole crate
scripts/mutants.sh --file src/verify.rs     # the arguments go to cargo mutants
JOBS=16 OUT_DIR=/data scripts/mutants.sh    # another number of jobs; results in /data/mutants.out
```

Each job takes about 1.1 GB of disk for its copy of the tree and its build.

### Memory

The timeout bounds how long a mutant runs, not how much memory it takes. A mutant that stops a loop from advancing
(`i += 1` into `i *= 1`) while the loop adds to a vector takes memory until the timeout.

- **Write loops that cannot fail to advance.** A loop over an iterator (`for`, `while let Some(x) = it.next()`) has no
  index for a mutant to stop; pawtrail's loops that add while they run are written so.
- **Run under a memory limit.** `scripts/mutants.sh` reads, before it starts, what the machine has: the memory free
  (`MemAvailable`), swap in use, the load, the other users and what they use now, their login sessions. The run gets
  what is free less a reserve for the system and the others (an eighth of the memory, at least 8 GB); with less than
  one job's 4 GB it does not start. It keeps the limit with a cgroup where systemd makes one for the user
  (`systemd-run --user --scope -p MemoryMax=… -p MemorySwapMax=0`, checked by reading the limit back inside a trial
  scope), else with a watchdog that stops the run's largest process whenever the run as a whole goes over it. Either
  way a runaway mutant is stopped alone (its tests fail: it counts as caught), and `machine.txt` says how many were.
  `MUTANTS_MEMORY_LIMIT=96G` sets another limit; `--check` shows the plan without running.

## Reading the results

`mutants.out/` holds `caught.txt`, `missed.txt`, `timeout.txt`, `unviable.txt` and a log for each mutant.

| Outcome | Meaning |
|---|---|
| caught | A test failed: the tests check this |
| missed | Every test passed: the change went unnoticed. The list to work through |
| timeout | The tests took far longer than unmutated (usually a loop that no longer ends): counted as caught, but look at it if it is many |
| unviable | The mutant does not compile: says nothing about the tests |

The **mutation score** is caught ÷ (caught + missed). It is a trend to follow, not a target to reach: some survivors are right to survive (below).

## What to do with a surviving mutant

Take them one by one, most important code first (`verify`, `patterns`, `strace`, the masking in `util`, `run`), and put each in one of these classes:

| Class | How to tell | What to do |
|---|---|---|
| **Missing test** | The mutant changes something observable that no test asserts | Write the test that fails on the mutant. Check it does: `cargo mutants --re '<the mutant's description>'` |
| **Weak oracle** | A test reaches the code but asserts too little (a count instead of the values, "no failure" instead of which verdict) | Make the assertion exact, or add a property |
| **Equivalent mutant** | The mutant cannot change any observable result (`x < 0.0` into `x <= 0.0` where `0.0` gives the same output either way; a cache bound changed into "clear every time") | Record it in `.cargo/mutants.toml` (`exclude_re`), with the reason in a comment |
| **Untestable here** | Observable only in a situation the tests cannot make (a random file name colliding, a tool missing from the machine) | Record it with the reason, as above; keep the list short |
| **Dead code** | The mutant replaces a function with nothing and nothing changes, because nothing calls it | Remove the code |
| **Real bug** | Writing the test shows the code itself is wrong | Fix the code, keep the test |

Before recording a mutant as equivalent, ask whether the code it changes is needed: a condition that cannot change a
result is a condition to remove (in pawtrail: a check repeated just after it, a special case that the general one
already gives, an argument list's length that valid code always has). Then the mutant is gone, not excluded.

Exclusions name the file and the function, not the line (lines move): when the code that needs one is inside a large
function, put it in a function of its own, named for what it does (`skip_confirmed`, `earlier`), and exclude that.

Rules of thumb:

- A test written for a mutant must describe a behavior, not the mutant. "A unix: pattern does not match another socket" is a test; "`&&` is not `||`" is not.
- One test usually kills several mutants. Group them by the behavior they change before writing anything.
- Never weaken a test or skip one to make a mutant pass.
- **Compare whole outputs.** Most survivors were in code a test ran but did not look at: a test that compares a few
  fields lets every other field go. The results of `verify` and the reports are compared whole with files in
  `tests/golden/` (`PAWTRAIL_UPDATE_GOLDEN=1` writes them; read the difference before committing it).
- **A survivor on one machine only** is a test that depends on its environment: the test of the earlier temporary
  directory built a path from TMPDIR's parent, which existed only when TMPDIR was one level deep. A test that needs a
  condition asserts it (`the path exists`), so that it fails instead of passing for nothing.
- **A mutant caught in one run and missed in another**, with nothing changed between, was caught by a test that failed
  for another reason (a flaky test, a loaded machine): read its log (`mutants.out/log/`) for the test that failed
  before counting it.
- **Check a new test against its mutant** before counting it: put the mutation in by hand (or `cargo mutants --re`),
  see the test fail, and take it out.

## In CI

`.github/workflows/mutants.yml`:

- **On pull requests**, only the mutants in the lines the pull request changes (`--in-diff`). A survivor there fails the job: write the test, or record the mutant as equivalent with its reason.
- **Every week**, the whole crate in four shards. The summary lists the survivors; the results are kept as an artifact. Follow the score's trend.

## What it found in pawtrail

The first run of the whole crate (1,693 mutants) had 273 survivors (a score of 83.1%); after the work
below, 3 (99.8% of 1,552 mutants), all in the one place left on purpose: the caller-address
adjustment, which needs a real binary. (One of the three was caught in one run only: by a property test unrelated to it
that failed on a rare input, an annotation pattern of "--", the separator of its reason. The generator is fixed, and
that input is a test of its own.) Working through them found:

- **Real bugs**, fixed with their tests:
  - A hook record that the current hook did not write (older, or made by hand) kept the values of fields named like
    secrets (`password`, `token`, `input`) in the reports.
  - The recording self-check took the probe's own start for "a started process": a strace that lost the processes a
    tool starts would have passed it.
  - lint did not count a sink imported by name and passed in a shorthand property (`{ writeFile }`).
- **A test that passed for nothing** on a machine whose TMPDIR is deeper than `/tmp`.
- **Dead or redundant code**, removed: `Symbolize::stack`; a check repeated just after it (`trivial` in the coverage);
  special cases the general case gives (`real_path`'s `..` and `.`, a unix socket compared again, a shorthand
  property's key); an unread vector (`rest` in the command line); a condition no caller could make false.
- **Weak oracles**: most survivors, in `verify` and the reports, which tests ran but compared only in part. They are
  compared whole now.
- **Loops that could take all memory** under a mutant: rewritten as iterators.
- **31 mutants that cannot be caught**, recorded with their reasons in `.cargo/mutants.toml`.

The mutation testing report of this change has the run's numbers per file, before and after.
