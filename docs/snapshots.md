# Snapshots of a tool's external operations

English | [日本語](ja/snapshots.md)

Status: **accepted**, implemented. It replaced the `// pawtrail:` annotations in the audited code (see [From
annotations to a snapshot](#from-annotations-to-a-snapshot)).

## Why

A tool used to state each external operation in its own source, with a `// pawtrail:` comment on the line that made
it. The comments sat next to the code they described, but:

- they were pawtrail's text in someone else's code: noise to its readers, and left behind if pawtrail goes;
- a tool could not be audited before its code was changed, and code one does not own could not be annotated at all;
- every language needed its own comment rules and rules of what a comment covers.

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
| `kind` | `fs.write`, `net`, `exec`, `worker`, `addon`, `dynamic` | `fs.write` |
| `via` | The package the operation started in (a dependency the site called), or the program of a process without the JS hook that the site started | `undici`, `git` |
| `target` | A target pattern (the patterns and variables below) | `{tmp}/pawtrail-hook-*/hook.mjs` |
| `reason` | Why, written by the person who accepted it (optional) | `the hook, for the sandbox to load` |

An observed operation is **explained** by an entry when the site, the kind and `via` are the same and the target
matches the entry's pattern. Entries can overlap (a wide pattern and a narrow one): an operation counts as seen for every
entry that explains it.

### Sites

A site is the innermost function **of the tool** on the operation's stack: the frames of the runtime, of the standard
library and of dependencies are skipped. The stack gives a file and a line; pawtrail maps the line to the function
around it with the parsers it has for the lint (oxc for JavaScript and TypeScript, syn for Rust; `src/sites.rs`). The
key is the file and the function's qualified name, not its line, so that edits inside a function do not change the
snapshot:

| Code | Site |
|---|---|
| A Rust function, a method, a trait's method | `src/run.rs#hook_dir`, `src/report.rs#Report::render`, `src/lint.rs#<Refs as Visit>::leave_node` |
| A JavaScript function, a class method, an object's method | `src/app.mts#save`, `src/app.mts#Store.flush`, `src/app.mts#api.get` |
| A function or arrow function assigned to a name | `src/app.mts#load` (`const load = () => …`), `src/app.mts#exports.run` |
| A named function inside another | `src/app.mts#main/load` |
| A closure, an anonymous function | the named function around it |
| Code at the top level of a module | `src/app.mts#<module>` |

Two sites name no function of the tool:

- `<runtime>`: an operation with no frame of the tool on its stack (the runtime's own), and a syscall that strace saw in
  a process with the JS hook but that no record of the hook explains (the hook was bypassed; the report says so).
- `<command>`: an operation of a process that no code of the tool started (the test command itself, such as `cargo`,
  and what it starts without a stack), with the program in `via`.

When the innermost frame outside the packages is **test code**, the operation is the test's: it is judged by
`allow.tests` in `pawtrail.json`, never by the snapshot, and the reports group it by file.

A function's signature (its parameters and return type) is not part of the key: it is shown in the reports, and a
change of a parameter does not change the snapshot. Moving or renaming a function moves its entries: the old ones show
up as unused, the new ones as new, and one `accept` and one `prune` settle it.

### Targets

The patterns are those of `pawtrail.json`:

- Paths: `*` is one path segment, `?` one character, `**` any depth (`dir/**` matches `dir` itself too).
- `net`: `host:port` (`*` is any string), or `unix:/path`.
- `exec`: a path, or a name without `/` (compared with the base name).
- Variables: `{tmp}` (the sandbox's temporary directory), `{home}`, `{node}` (the Node.js executable), `{root}` (the
  directory of `pawtrail.json`), `{cwd}`, `{hosttmp}` (the temporary directory outside the sandbox), `{coverage}`, and
  those defined in `vars`.

A new operation's entry gets its target from the target seen, generalized so that what varies from run to run does not
change the snapshot (`snapshot::generalize`):

1. The variables are put back (`{tmp}`, `{home}`, `{root}`, `{node}`, ...; the longest value first).
2. A program started by its absolute path outside the variables is named by its name (`/usr/bin/git` is `git`): where
   a system's programs are installed differs between machines.
3. The random part of a directory a `mkdtemp` call of the same run made is `*`: the JS hook records each call's prefix,
   so `{tmp}/out-bIoxMp/a.txt` under the prefix `{tmp}/out-` is `{tmp}/out-*/a.txt`, whatever the random part looks
   like.
4. Other random parts are `*`: a run of 6 or more letters and digits that mixes them (a random name made otherwise, a
   hash), or of 6 or more digits (a time); the process id of `/proc/<pid>`; a port of the ephemeral range (32768 and
   above).
5. The tool's own rules (`snapshot.generalize` in `pawtrail.json`: a list of a regex and its replacement), in order.

A person can widen an entry's pattern when accepting it (`--as '{tmp}/**'`; it must match every target seen), or by
editing the file.

### What stays in pawtrail.json

- `allow.tests`: the test code's operations are not in the snapshot (they are many, and they are not what is reviewed).
- `ignore`, `sources`, `tests`, `command`, `env`, `writable`, `vars`, `coverage`: as before.
- `snapshot.generalize`: the rules above.
- `allow.runtime`, `allow.unhooked` and `allow.dependencies` are gone: the operations they allowed are entries (under
  `<runtime>`; under the site that started the process, or `<command>`, with the program in `via`; under the calling
  site, with the package in `via`). `pawtrail.json` with one of them is an error that says so.

## The snapshot file

`pawtrail.snap` at the root, next to `pawtrail.json`. A header line with the format's version, then one entry per line,
as JSON (JSON Lines), sorted by site, kind, via and target, so that a change is a line added or removed in a diff, and
the file reads without a parser of its own:

```
{"pawtrail-snapshot":1}
{"site":"<command>","kind":"exec","via":"node","target":"{node}","reason":"node --test runs the test file in a process of its own"}
{"site":"src/app.mts#save","kind":"fs.write","target":"{out}/**","reason":"writes the output file"}
```

The file is written by `pawtrail accept`, `pawtrail prune` and `pawtrail snapshot import`; editing it by hand (a wider
pattern, a reason) is allowed, and the next write keeps the edit. Two entries with the same site, kind, via and target
are one.

## Commands

The terminal is where a snapshot changes; the HTML report only shows.

| Command | What it does |
|---|---|
| `pawtrail run` | Runs the tests in the sandbox, records them, then verifies |
| `pawtrail verify` | Compares the records of the last run with the snapshot: **new** operations (no entry explains them) and **unused** entries, numbered. Writes the reports. Exit code 1 when there is a new operation, or another failure (below) |
| `pawtrail review` | Lists the differences of the last verify in the terminal: numbered, grouped by site with the function's signature, with the target examples, the tests and the line |
| `pawtrail accept <n>…` | Adds the numbered new operations to the snapshot, then verifies again. `--as <pattern>` widens the target; `--reason <text>` records why. `--all` accepts every new operation (a tool's first snapshot) |
| `pawtrail prune <n>…` | Removes the numbered unused entries, then verifies again. `--all` removes them all |
| `pawtrail snapshot import` | Once, when moving from annotations: carries each annotation's reason to the entries of its function (below) |

The numbers come from the last `verify` (in `report.json`, with a fingerprint of the snapshot it compared with), and
are the same in the terminal, in report.html and in the pull request's comment: the new operations first, then the
unused entries. `accept`, `prune` and `review` refuse numbers once the snapshot has changed since that verify;
`accept` and `prune` verify again themselves, so the next numbers are ready. The numbers in a pull request's comment
belong to that run: a person runs the tests (or `pawtrail verify` on the run's records) before accepting.

### Verdicts

| Verdict | Failure? |
|---|---|
| A new operation (no entry explains it) | failure |
| Test code outside `allow.tests` | failure |
| An attempt the sandbox denied; no or broken records; failed tests; coverage below its floors, or not measured; a malformed coverage exclusion | failure (as before) |
| An unused entry | reported only (the tests may not have reached it; coverage tells whether its function ran) |
| An untested external operation call (a sink in a function with no entry of its kind) | reported only: never reached, or reached without an operation being recorded (the lint still finds the sinks, so the report shows code that may make an operation the tests never made) |

An operation is new whether it is a different target, a different kind, a different `via` or a different site: the
snapshot says which function does what, so the same write from a new place is a change to review.

## Reports

report.html, report.md and the comment show the differences first: the new operations, each with its number, the
function and its signature, the line, the entry it would add, the target examples and the tests; then the entries not
seen. report.md and report.html list the whole snapshot too, with how many operations of the run each entry explained.
The HTML page has no buttons: it is a view.

## From annotations to a snapshot

1. Remove `allow.runtime`, `allow.unhooked` and `allow.dependencies` from `pawtrail.json`.
2. Run as before, then `pawtrail accept --all`: the first snapshot, with every operation the tests made. Read it as you
   would read a diff: every line is something the tool does.
3. `pawtrail snapshot import` carries each annotation's reason to the entries of the function the annotation was in
   (of its kind, that have no reason yet), and lists the annotations no entry came from (the tests never made their
   operation: a missing test, or dead code).
4. Remove the annotations. lint no longer needs them (it says how many are left, and how to move them).

## Open questions

- **Generalization**: the `mkdtemp` directories of the run and the built-in rules cover pawtrail's own audit and the
  fixtures. Random names made without `mkdtemp` and without digits (a Rust tool's `tempfile` names, for example) need a
  rule of the tool's (`snapshot.generalize`), or a wider pattern when accepting.
- **Parallel tests**: two tests that run the same function with different targets give two entries, as they should;
  a target that depends on timing (a retry's file name) needs a rule.
- **Keys across languages**: a Rust tool's site comes from the line tables of an optimized build. A function inlined
  into another keeps its own name in the line tables, so the key holds; the caller-address adjustment of stacks
  matters more than before, since a wrong line can change a key.
