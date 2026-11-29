# pawtrail results

**Failures: 9**

- Records: 9 from the JS hook, 4 from strace (2 processes, 1 of them with the JS hook)
- Sinks: 1; annotations a run can confirm: 3, reached by the tests: 2
- Line coverage (all processes): 75.0% (30 / 40 lines)
- Functions: 62.5% (5 / 8), branches: 60.0% (6 / 10)

## Failures

| Verdict | Kind | Operation | Target | Origin | Package | Process | Test | Count |
|---|---|---|---|---|---|---|---|---|
| From a place with no annotation | fs.write | writeFile | {tmp}/out/a | src/b.mts:5 |  |  |  | 1 |
| From a place with no annotation | net | connect |  | src/b.mts:6 |  |  |  | 1 |
| Target outside the annotation's patterns | fs.write | writeFile | {tmp}/elsewhere | src/a.mts:10 |  |  | t1 | 1 |
| Test code outside allow.tests | fs.write | writeFile | {home}/x | test/a.test.mts:3 |  |  |  | 1 |
| A dependency outside its policy | net | connect | 1.2.3.4:443 | src/c.mts:1 | evil |  |  | 1 |
| The runtime outside allow.runtime | fs.write | unlink | /elsewhere |  |  |  |  | 1 |
| Seen only by strace (the JS hook was bypassed) | fs.write | openat | {tmp}/hidden |  |  | node t.mts |  | 1 |
| A process without the JS hook outside allow.unhooked | fs.write | openat | {root}/.git/index.lock | started by src/a.mts:30 |  | git status |  | 1 |
| An attempt the sandbox denied (EROFS) | fs.write | openat | {home}/.x |  |  | node t.mts |  | 1 |

## Reported: annotations the records could not confirm

| Annotation | Kind | Patterns | State |
|---|---|---|---|
| src/a.mts:19 | net | * | A sink no test reached |

## Coverage

The coverage of every process the tests ran (child processes and workers included), merged. "Branches" are V8's blocks (if/else, ?:, the right side of && || ??, catch, loop bodies, ...). "Sinks" are the places of external operations not reached / all of them.

| File | Lines | Functions | Branches | Sinks | Lines not reached | Excluded lines |
|---|---|---|---|---|---|---|
| src/a.mts | 75.0% | 62.5% | 60.0% | 0 / 1 | 2-4, 9, 20-23, 30-31 | 4 |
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

## Every capture

12 external operations were recorded, the allowed ones included. "Reason" is the annotation or the setting that allowed the operation; "strace" is how many of the JS calls strace also saw the syscall of.

### The tool (11 rows)

| Verdict | Reason | Record | Kind | Operation | Target (examples) | Origin | Package | Process | Test (examples) | Count | strace |
|---|---|---|---|---|---|---|---|---|---|---|---|
| **failure**: The runtime outside allow.runtime |  | JS | fs.write | unlink | /elsewhere |  |  |  |  | 1 | 0 |
| **failure**: A process without the JS hook outside allow.unhooked |  | strace | fs.write | openat | {root}/.git/index.lock | started by src/a.mts:30 |  | git status |  | 1 |  |
| **failure**: Seen only by strace (the JS hook was bypassed) |  | strace | fs.write | openat | {tmp}/hidden |  |  | node t.mts |  | 1 |  |
| **failure**: An attempt the sandbox denied |  | strace | fs.write | openat | {home}/.x |  |  | node t.mts |  | 1 |  |
| **failure**: From a place with no annotation |  | JS | fs.write | writeFile | {tmp}/out/a | src/b.mts:5 |  |  |  | 1 | 0 |
| **failure**: From a place with no annotation |  | JS | net | connect |  | src/b.mts:6 |  |  |  | 1 | 0 |
| **failure**: A dependency outside its policy |  | JS | net | connect | 1.2.3.4:443 | src/c.mts:1 | evil |  |  | 1 | 0 |
| **failure**: Test code outside allow.tests |  | JS | fs.write | writeFile | {home}/x | test/a.test.mts:3 |  |  |  | 1 | 0 |
| **failure**: Target outside the annotation's patterns | annotation src/a.mts:9 | JS | fs.write | writeFile | {tmp}/elsewhere | src/a.mts:10 |  |  | t1 | 1 | 0 |
| allowed | annotation src/a.mts:29 | JS | exec | spawn | /usr/bin/git | src/a.mts:30 |  |  |  | 1 | 1 |
| allowed | ignore | JS | fs.write | writeFile | /dev/null | src/a.mts:40 |  |  |  | 1 | 0 |

### The test code (allow.tests, per file, 1 rows)

<details><summary>Open</summary>

| Verdict | Reason | Record | Kind | Operation | Target (examples) | Origin | Package | Process | Test (examples) | Count | strace |
|---|---|---|---|---|---|---|---|---|---|---|---|
| allowed | allow.tests | JS | fs.write | writeFile | {tmp}/t | test/a.test.mts |  |  | t2 | 1 | 0 |

</details>
