# pawtrail results

**Failures: 9**

- Records: 9 from the JS hook, 4 from strace (2 processes, 1 of them with the JS hook)
- Snapshot: 3 entries, 1 of them used in this run; external operation calls: 3
- Line coverage (all processes): 75.0% (30 / 40 lines)
- Functions: 62.5% (5 / 8), branches: 60.0% (6 / 10)

## Differences from the snapshot

New operations (failures: no entry of pawtrail.snap explains them): 7

| # | Site | Kind | Via | Entry target | Targets (examples) | Test (examples) | Count |
|---|---|---|---|---|---|---|---|
| 1 | `<runtime>` | fs.write |  | `/elsewhere` | /elsewhere |  | 1 |
| 2 | `<runtime>` (seen only by strace: the JS hook was bypassed) | fs.write |  | `{tmp}/hidden` | {tmp}/hidden |  | 1 |
| 3 | `src/a.mts#s` (src/a.mts:30) | fs.write | git | `{root}/.git/index.lock` | {root}/.git/index.lock |  | 1 |
| 4 | `src/a.mts#w` (src/a.mts:10) | fs.write |  | `{tmp}/elsewhere` | {tmp}/elsewhere | t1 | 1 |
| 5 | `src/b.mts#b` (src/b.mts:5) | fs.write |  | `{tmp}/out/a` | {tmp}/out/a |  | 1 |
| 6 | `src/b.mts#b` (src/b.mts:6) | net |  |  |  |  | 1 |
| 7 | `src/c.mts#go` (src/c.mts:1) | net | evil | `1.2.3.4:443` | 1.2.3.4:443 |  | 1 |

Unused entries (reported only: the tests did not reach them, or the tool no longer does this): 2

| # | Site | Kind | Via | Target | Reason |
|---|---|---|---|---|---|
| 8 | `src/a.mts#c` | net | undici | `*` | r |
| 9 | `src/a.mts#w` | fs.write |  | `{tmp}/out/**` | r |

Accept in the terminal, by number: `pawtrail accept <n>…` (`--as <pattern>` widens the target, `--reason <text>` says why); remove unused entries with `pawtrail prune <n>…`. Then commit pawtrail.snap.

## Other failures

| Verdict | Kind | Operation | Target | Origin | Via | Process | Test | Count |
|---|---|---|---|---|---|---|---|---|
| Test code outside allow.tests | fs.write | writeFile | {home}/x | test/a.test.mts |  |  |  | 1 |
| An attempt the sandbox denied (EROFS) | fs.write | openat | {home}/.x | <runtime> |  | node t.mts |  | 1 |

## Reported: untested external operation calls

Calls in the code that may make an external operation, which no test made and no entry of the snapshot covers. Add a test that makes the operation (or remove the code if nothing uses it).

| Site | Kind | API | State |
|---|---|---|---|
| src/a.mts#d (src/a.mts:50) | dynamic | eval | No test reached the line |
| src/b.mts#b (src/b.mts:4) | exec | child_process.spawn | No test reached the line |

## Coverage

The coverage of every process the tests ran (child processes and workers included), merged. "Branches" are V8's blocks (if/else, ?:, the right side of && || ??, catch, loop bodies, ...). "Sinks" are the places of external operations not reached / all of them.

| File | Lines | Functions | Branches | Sinks | Lines not reached | Excluded lines |
|---|---|---|---|---|---|---|
| src/a.mts | 75.0% | 62.5% | 60.0% | **1** / 2 (lines 50) | 2-4, 9, 20-23, 30-31, 50 | 4 |
| src/whole.mts | 100.0% | 62.5% | 60.0% |  |  |  |
| src/lines.mts | 97.5% | 62.5% | 60.0% |  | 7 |  |

### Code that never ran (5: high 2, check 2, low 1)

Functions that no process ever called, and branches never taken (if/else, ?:, the right side of && || ??, catch, ...). Only the outermost ones are listed (not what is inside them). The "classification" is a generic static rule that looks only at the shape of the code: **high** contains an external operation (sink) or a loophole; **check** contains a call, a change to outer state, a loop or await; **low** only returns a value, only controls flow, only throws, only uses local variables, or is empty.

| Classification | Location | Kind | Reason | Code |
|---|---|---|---|---|
| high | src/a.mts:3:1 | branch | contains an external operation | `line 3 'x'` |
| high | src/a.mts:9:1 | function save | contains an external operation | `line 9 'x'` |
|  | src/a.mts:20:1 | branch |  | `line 20 'x'` |
| check | src/a.mts:30:1 | function load | calls a function | `line 30 'x'` |
| low | src/a.mts:2:1 | branch | only a value | `line 2 'x'` |

### Lines excluded from coverage (3)

| Classification | Location | Excluded lines | Reason for the exclusion | Reason for the classification |
|---|---|---|---|---|
| low | src/a.mts:12 | 12 | defensive | only throws |
| high | src/a.mts:14 | 14-15 | another OS | contains an external operation |
| check | src/a.mts:17 | 17 | slow | a loop |

## The snapshot (3 entries)

| Site | Kind | Via | Target | Reason | Seen |
|---|---|---|---|---|---|
| `src/a.mts#w` | fs.write |  | `{tmp}/out/**` | r | 0 |
| `src/a.mts#c` | net | undici | `*` | r | 0 |
| `src/a.mts#s` | exec |  | `git` | r | 1 |

## Every capture

12 external operations were recorded, the allowed ones included. "Reason" is what allowed the operation (pawtrail.snap: an entry of the snapshot); "strace" is how many of the JS calls strace also saw the syscall of.

### The tool (11 rows)

| Verdict | Reason | Record | Kind | Operation | Target (examples) | Origin | Via | Process | Test (examples) | Count | strace |
|---|---|---|---|---|---|---|---|---|---|---|---|
| **failure**: A new operation: no entry of the snapshot explains it |  | JS | fs.write | unlink | /elsewhere | <runtime> |  |  |  | 1 | 0 |
| **failure**: A new operation: no entry of the snapshot explains it |  | strace | fs.write | openat | {tmp}/hidden | <runtime> |  | node t.mts |  | 1 |  |
| **failure**: An attempt the sandbox denied |  | strace | fs.write | openat | {home}/.x | <runtime> |  | node t.mts |  | 1 |  |
| **failure**: A new operation: no entry of the snapshot explains it |  | strace | fs.write | openat | {root}/.git/index.lock | src/a.mts#s | git | git status |  | 1 |  |
| **failure**: A new operation: no entry of the snapshot explains it |  | JS | fs.write | writeFile | {tmp}/elsewhere | src/a.mts#w |  |  | t1 | 1 | 0 |
| **failure**: A new operation: no entry of the snapshot explains it |  | JS | fs.write | writeFile | {tmp}/out/a | src/b.mts#b |  |  |  | 1 | 0 |
| **failure**: A new operation: no entry of the snapshot explains it |  | JS | net | connect |  | src/b.mts#b |  |  |  | 1 | 0 |
| **failure**: A new operation: no entry of the snapshot explains it |  | JS | net | connect | 1.2.3.4:443 | src/c.mts#go | evil |  |  | 1 | 0 |
| **failure**: Test code outside allow.tests |  | JS | fs.write | writeFile | {home}/x | test/a.test.mts |  |  |  | 1 | 0 |
| allowed | pawtrail.snap | JS | exec | spawn | /usr/bin/git | src/a.mts#s |  |  |  | 1 | 1 |
| allowed | ignore | JS | fs.write | writeFile | /dev/null | src/a.mts#<module> |  |  |  | 1 | 0 |

### The test code (allow.tests, per file, 1 rows)

<details><summary>Open</summary>

| Verdict | Reason | Record | Kind | Operation | Target (examples) | Origin | Via | Process | Test (examples) | Count | strace |
|---|---|---|---|---|---|---|---|---|---|---|---|
| allowed | allow.tests | JS | fs.write | writeFile | {tmp}/t | test/a.test.mts |  |  | t2 | 1 | 0 |

</details>
