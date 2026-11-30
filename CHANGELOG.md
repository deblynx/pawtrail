# Changelog

All notable changes to this project are documented in this file. The format follows [Keep a Changelog](https://keepachangelog.com/en/1.1.0/), and the project uses [Semantic Versioning](https://semver.org/).

## [Unreleased]

- **A snapshot of the tool's external operations replaces the `// pawtrail:` annotations** (docs/snapshots.md). `pawtrail.snap`, next to `pawtrail.json`, lists what each function of the tool does (one kind of operation on one target pattern, optionally through a package or a program); `verify` reports the operations no entry explains as new (failures, numbered) and the entries not seen (reported). New commands: `review`, `accept` (`--as`, `--reason`, `--all`), `prune`, and `snapshot import`, which carries the annotations' reasons to the entries. `allow.runtime`, `allow.unhooked` and `allow.dependencies` became entries and are refused in `pawtrail.json`; `snapshot.generalize` adds a tool's own rules for its targets. lint no longer needs annotations, and the reports show the differences first, then the whole snapshot.
- Fixed: when a child process started its program before its parent's `clone` returned in strace's log (posix_spawn), the child was taken to run its parent's program.
- First public version (0.1.0, not yet released): `lint`, `run` and `verify` for Node.js tools and Rust tools on Linux, the HTML, Markdown and JSON reports in English or Japanese (`--lang`, `PAWTRAIL_LANG`), the self-audit in CI, and the coverage of the Rust code in CI (cargo-llvm-cov, with floors; branches on nightly).
- Fixed: findings of the same rule with different details (coverage below two floors, two missing records) were merged into one, and only the first detail was reported.
- Fixed: UDP was not recorded. strace now records `sendmsg` and `sendmmsg` (a send outside the network is reported as an attempt the sandbox denied), and the JS hook records `dgram` connects and sends, judged by the annotation of the socket's `createSocket`.
- Fixed: `**` as a segment in the middle or at the start of a path pattern needed at least one directory (`{root}/**/out.txt` did not match `{root}/out.txt`).
- Fixed: `dirname` differed from Node's with a doubled slash before the last segment.
- Fixed (found by fuzzing): a path pattern too long to compile made pawtrail panic, and every later match too; it is now an error naming the pattern. The cache of compiled patterns is bounded.
- Fixed: the JS hook recorded some calls twice, when Node calls its own public functions inside them (appendFileSync calls writeFileSync, rmSync rmdirSync, exec execFile, tls.connect net's connect).
- The JS hook has tests of its own (every wrapped function, run under the hook), and a property test checks that it masks secrets exactly as pawtrail does; lint has a table of every form of sink it recognizes.
- A recording self-check on every run: a probe in the same sandbox under the same strace must show up in the records (writes, modes, renames, removals, a denied write, a connection, a datagram, a process, and Node with the JS hook for JavaScript tools), or the run fails. CI also runs the tests on Ubuntu 22.04 and 24.04 with Node 22 and 24.
- strace records changes to files' metadata (mode, owner, times, extended attributes, nodes; also through a descriptor opened read-only), and makes `io_uring_setup` fail, so that no operation escapes it through io_uring. The JS hook records `fchmod`, `fchown`, `futimes` and `ftruncate` with the descriptor's path.
- Property-based tests (`tests/properties.rs`) and fuzz targets (`fuzz/`, run in CI on every pull request and every week).
- Fixed: the crate of a git dependency was taken to be its revision, so `allow.dependencies.<crate>` could not allow it.
- Fixed (found by mutation testing): lint did not count a sink imported by name and passed in a shorthand property (`{ writeFile }`), while it counted `{ w: writeFile }`.
- Fixed (found by mutation testing): the recording self-check took the probe's own start for "a started process", so it would not have noticed a strace that lost the processes a tool starts; it now looks for the program the probe starts. The probe also runs with the project's `env` and `writable`, as the tests do.
- Fixed (found by mutation testing): the arguments of a hook record that the current hook did not write (an older or hand-made record) kept the values of fields named like secrets (`password`, `token`, `input`, ...) in the reports; they are masked as the hook masks them.
