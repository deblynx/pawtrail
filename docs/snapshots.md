# Snapshots of a tool's external operations (proposal)

English | [日本語](ja/snapshots.md)

Status: **proposed**. Nothing here is implemented yet. It replaces the `// pawtrail:` annotations in the audited code.

## Why

Today a tool states each external operation in its own source, with a `// pawtrail:` comment on the line that makes
it. The comments sit next to the code they describe, but:

- they are pawtrail's text in someone else's code: noise to its readers, and left behind if pawtrail goes;
- a tool cannot be audited before its code is changed, and code one does not own cannot be annotated at all;
- every language needs its own comment rules and rules of what a comment covers.

A **snapshot** keeps the same knowledge outside the code. pawtrail records what the tests do, groups it by the
function that did it, and compares it with a snapshot file committed with the tool. A difference is shown for review
(in the terminal, in report.html, in the pull request's comment); a person accepts it on the command line, and the
snapshot file changes in the same pull request. The reviewer then reads the change of a tool's external operations as
the diff of one file.

## What an entry is

An entry is one kind of operation, on one target pattern, made by one function of the tool:

| Field | What | Example |
|---|---|---|
| `site` | The function of the tool, by its file and qualified name (below) | `src/run.rs#hook_dir` |
| `kind` | As today: `fs.write`, `net`, `exec`, `worker`, `addon`, `dynamic` | `fs.write` |
| `target` | A target pattern (the patterns and variables of today) | `{tmp}/pawtrail-hook-*/hook.mjs` |
| `via` | The package the operation started in, when it did (a dependency called by the site) | `undici` |
| `reason` | Why, written by the person who accepted it (optional) | `the hook, for the sandbox to load` |

An observed operation is **explained** by an entry when the site, the kind and the package are the same and the target
matches the entry's pattern.

### Sites

A site is the innermost function **of the tool** on the operation's stack: frames of the runtime, of the standard
library, of dependencies and of the test code are skipped, as verify does today. The stack gives a file and a line;
pawtrail maps the line to the function around it with the parsers it already has (oxc for JavaScript and TypeScript,
syn for Rust). The key is the file and the function's qualified name, not its line, so that edits inside a function do
not change the snapshot:

| Code | Site |
|---|---|
| A Rust function, a method | `src/run.rs#hook_dir`, `src/report.rs#Report::render` |
| A JavaScript function, a class method, an object's method | `src/app.mts#save`, `src/app.mts#Store.flush` |
| A nested named function | `src/app.mts#main/load` |
| A closure or an arrow function | the named function around it (`src/run.rs#hook_dir`) |
| Code at the top level of a module | `src/app.mts#<module>` |

A function's signature (its parameters and return type) is not part of the key: it is shown in the report, and a
change of a parameter does not change the snapshot. Moving or renaming a function moves its entries: the old ones
show up as not seen, the new ones as new, and one `accept` and one `prune` settle it.

### Targets

An observed target is generalized before it is compared or written, so that what varies from run to run does not
change the snapshot:

1. The variables of today are put back (`{tmp}`, `{home}`, `{root}`, `{node}`, ...; the longest value first).
2. Random parts are made `*`: a run of 6 or more letters and digits that mixes them (a `mkdtemp` suffix), a process id
   in `/proc/<pid>`, a port of the loopback in the ephemeral range (32768 and above).
3. The rules in `pawtrail.json` (`snapshot.generalize`, a list of a regex and its replacement) for what only the tool
   knows.

A person can widen an entry's pattern when accepting it (`--as '{tmp}/**'`), or by editing the file.

### What stays in pawtrail.json

- `allow.tests`: the test code's operations are not in the snapshot (they would be many, and they are not what is
  reviewed).
- `ignore`, `sources`, `tests`, `command`, `env`, `writable`, `vars`, `coverage`: as today.
- `allow.runtime`, `allow.unhooked` and `allow.dependencies` become entries: the runtime's operations under the site
  `<runtime>`; a process without the hook under the site that started it, with `via` set to the program
  (`via: "git"`); a dependency's operation under the calling site, with `via` set to the package.

## The snapshot file

`pawtrail.snap` at the root, next to `pawtrail.json`. One entry per line, as JSON (JSON Lines), sorted by site, kind,
via and target, so that a change is a line added or removed in a diff, and the file reads without a parser of its
own:

```
{"site":"src/run.rs#hook_dir","kind":"fs.write","target":"{tmp}/pawtrail-hook-*/hook.mjs","reason":"the hook, for the sandbox to load"}
{"site":"src/run.rs#prepare_run","kind":"fs.write","target":"**","reason":"the output directory given with --out"}
{"site":"src/run.rs#run_sandboxed","kind":"exec","target":"strace"}
```

The first line may be a header object with the format's version (`{"pawtrail-snapshot":1}`). The file is written by
`pawtrail accept` and `pawtrail prune`; editing it by hand (a wider pattern, a reason) is allowed, and the next write
keeps the edit.

## Commands

The terminal is where a snapshot changes; the HTML report only shows.

| Command | What it does |
|---|---|
| `pawtrail run` | Runs the tests in the sandbox and records them (as today) |
| `pawtrail verify` | Compares the records with the snapshot: **new** operations (no entry explains them) and entries **not seen**. Writes the reports. Exit code 1 when there is a new operation, or another failure (below) |
| `pawtrail review` | Lists the differences in the terminal, numbered, grouped by site, with the target examples and the tests |
| `pawtrail accept <n>…` | Adds the numbered new operations to the snapshot. `--as <pattern>` widens the target; `--reason <text>` records why. `--all` accepts every new operation (the first snapshot of a tool) |
| `pawtrail prune <n>…` | Removes the numbered entries not seen. `--all` removes them all |

The numbers come from the last `verify`, and are the same in the terminal, in report.html and in the pull request's
comment: a person reads the report, then accepts in the terminal. `accept` and `prune` refuse numbers from records
older than the snapshot (the snapshot changed since that verify).

### Verdicts

| Verdict | Failure? |
|---|---|
| A new operation (no entry explains it) | failure |
| An entry not seen | reported only (the tests may not have reached it; coverage tells whether its function ran) |
| Test code outside allow.tests | failure (as today) |
| Seen only by strace, an attempt the sandbox denied, missing records, failed tests, coverage | as today |

An operation is new whether it is a different target, a different kind, or a different site: the snapshot says
which function does what, so the same write from a new place is a change to review.

## Reports

report.html, report.md and the comment show the differences first: new operations and entries not seen, grouped by
site, each with its number, the function's signature, the target examples, the tests, and a stack. Then the whole
snapshot, with how many times each entry was seen in this run. The HTML page has no buttons: it is a view.

## From annotations to a snapshot

1. Run as today, then `pawtrail accept --all`: the first snapshot, with every operation the tests made.
2. `pawtrail snapshot import` (once) carries each annotation's reason to the entries of the function the annotation
   was in, and lists the annotations no entry came from (a sink the tests did not reach).
3. Remove the annotations. lint no longer requires them; it still lists the sinks, so that the report can show the
   sinks of functions with no entry (code that may make an operation the tests never made).

## Open questions

- **Generalization**: whether the default rules (random parts, ports, pids) are enough, or the first snapshots of real
  tools need more. This is where a snapshot that changes on every run would come from; it is tried on pawtrail's own
  audit and the fixtures first.
- **Parallel tests**: two tests that run the same function with different targets give two entries, as they should;
  a target that depends on timing (a retry's file name) would need a rule.
- **Keys across languages**: a Rust tool's site comes from the line tables of an optimized build. A function inlined
  into another keeps its own name in the line tables, so the key holds; the caller-address adjustment of stacks
  matters more than today, since a wrong line now changes a key.
- **The comment in a pull request** lists the numbers, but the numbers belong to that run: a person runs
  `pawtrail verify` locally (or downloads the run's records) before accepting.
