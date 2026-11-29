<!-- pawtrail-report -->
## pawtrail: tool

**❌ Failures: 9**

| Item | Result |
|---|---|
| Lines | 75.0% (30 / 40) |
| Functions | 62.5% (5 / 8) |
| Branches | 60.0% (6 / 10) |
| Observed external operations | 12 (the tool: 11 rows, the test code: 1 rows) |
| Annotations | the tests reached 2 of 3 (1 sinks) |
| Exclusions | 3 (high 1, check 1, low 1) |

### Failures

| Verdict | Kind | Target (example) | Origin | Package | Test (example) | Count |
|---|---|---|---|---|---|---|
| From a place with no annotation | fs.write | `{tmp}/out/a` | `src/b.mts:5` |  |  | 1 |
| From a place with no annotation | net |  | `src/b.mts:6` |  |  | 1 |
| Target outside the annotation's patterns | fs.write | `{tmp}/elsewhere` | `src/a.mts:10` |  | t1 | 1 |
| Test code outside allow.tests | fs.write | `{home}/x` | `test/a.test.mts:3` |  |  | 1 |
| A dependency outside its policy | net | `1.2.3.4:443` | `src/c.mts:1` | evil |  | 1 |
| The runtime outside allow.runtime | fs.write | `/elsewhere` |  |  |  | 1 |
| Seen only by strace (the JS hook was bypassed) | fs.write | `{tmp}/hidden` |  |  |  | 1 |
| A process without the JS hook outside allow.unhooked | fs.write | `{root}/.git/index.lock` | `started by src/a.mts:30` |  |  | 1 |
| An attempt the sandbox denied (EROFS) | fs.write | `{home}/.x` |  |  |  | 1 |

### Not reached

| File | Lines | Functions | Branches | Code that never ran |
|---|---|---|---|---|
| `src/a.mts` | 75.0% | 62.5% | 60.0% | 2:1 low, 9:1 high, 20:1 , 30:1 check, 3:1 high |
| `src/lines.mts` | 97.5% | 62.5% | 60.0% |  |

<details><summary>Annotations the records could not confirm (1)</summary>

| Annotation | Kind | State |
|---|---|---|
| `src/a.mts:19` | net | A sink no test reached |

</details>

<details><summary>External operations of the tool (11 rows, the allowed ones included)</summary>

| Verdict | Reason | Kind | Operation | Origin | Count |
|---|---|---|---|---|---|
| ❌ The runtime outside allow.runtime |  | fs.write | unlink |  | 1 |
| ❌ A process without the JS hook outside allow.unhooked |  | fs.write | openat | `started by src/a.mts:30` | 1 |
| ❌ Seen only by strace (the JS hook was bypassed) |  | fs.write | openat | `node t.mts` | 1 |
| ❌ An attempt the sandbox denied |  | fs.write | openat | `node t.mts` | 1 |
| ❌ From a place with no annotation |  | fs.write | writeFile | `src/b.mts:5` | 1 |
| ❌ From a place with no annotation |  | net | connect | `src/b.mts:6` | 1 |
| ❌ A dependency outside its policy |  | net | connect | `src/c.mts:1` | 1 |
| ❌ Test code outside allow.tests |  | fs.write | writeFile | `test/a.test.mts:3` | 1 |
| ❌ Target outside the annotation's patterns | annotation src/a.mts:9 | fs.write | writeFile | `src/a.mts:10` | 1 |
| allowed | annotation src/a.mts:29 | exec | spawn | `src/a.mts:30` | 1 |
| allowed | ignore | fs.write | writeFile | `src/a.mts:40` | 1 |

</details>

<details><summary>Exclusions classified "high" or "check" (2)</summary>

| Classification | Location | Reason for the exclusion |
|---|---|---|
| high | `src/a.mts:14` | another OS |
| check | `src/a.mts:17` | slow |

</details>
