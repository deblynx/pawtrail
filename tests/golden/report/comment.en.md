<!-- pawtrail-report -->
## pawtrail: tool

**❌ Failures: 9**

| Item | Result |
|---|---|
| Lines | 75.0% (30 / 40) |
| Functions | 62.5% (5 / 8) |
| Branches | 60.0% (6 / 10) |
| Observed external operations | 12 (the tool: 11 rows, the test code: 1 rows) |
| Snapshot | 3 entries, 1 of them seen (3 sinks) |
| Exclusions | 3 (high 1, check 1, low 1) |

### Differences from the snapshot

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

Entries not seen (reported only: the tests may not have reached them): 2

| # | Site | Kind | Via | Target | Reason |
|---|---|---|---|---|---|
| 8 | `src/a.mts#c` | net | undici | `*` | r |
| 9 | `src/a.mts#w` | fs.write |  | `{tmp}/out/**` | r |

Accept in the terminal, by number: `pawtrail accept <n>…` (`--as <pattern>` widens the target, `--reason <text>` says why); remove entries not seen with `pawtrail prune <n>…`. Then commit pawtrail.snap.

### Other failures

| Verdict | Kind | Target (example) | Origin | Via | Test (example) | Count |
|---|---|---|---|---|---|---|
| Test code outside allow.tests | fs.write | `{home}/x` | `test/a.test.mts` |  |  | 1 |
| An attempt the sandbox denied (EROFS) | fs.write | `{home}/.x` | `<runtime>` |  |  | 1 |

### Not reached

| File | Lines | Functions | Branches | Code that never ran |
|---|---|---|---|---|
| `src/a.mts` | 75.0% | 62.5% | 60.0% | 2:1 low, 9:1 high, 20:1 , 30:1 check, 3:1 high |
| `src/lines.mts` | 97.5% | 62.5% | 60.0% |  |

<details><summary>Sinks in functions with no entry for them (2)</summary>

| Site | Kind | State |
|---|---|---|
| `src/a.mts#d` | dynamic | A sink in a function with no entry for it, which no test reached |
| `src/b.mts#b` | exec | A sink in a function with no entry for it, which no test reached |

</details>

<details><summary>External operations of the tool (11 rows, the allowed ones included)</summary>

| Verdict | Reason | Kind | Operation | Origin | Count |
|---|---|---|---|---|---|
| ❌ A new operation: no entry of the snapshot explains it |  | fs.write | unlink | `<runtime>` | 1 |
| ❌ A new operation: no entry of the snapshot explains it |  | fs.write | openat | `<runtime>` | 1 |
| ❌ An attempt the sandbox denied |  | fs.write | openat | `<runtime>` | 1 |
| ❌ A new operation: no entry of the snapshot explains it |  | fs.write | openat | `src/a.mts#s` | 1 |
| ❌ A new operation: no entry of the snapshot explains it |  | fs.write | writeFile | `src/a.mts#w` | 1 |
| ❌ A new operation: no entry of the snapshot explains it |  | fs.write | writeFile | `src/b.mts#b` | 1 |
| ❌ A new operation: no entry of the snapshot explains it |  | net | connect | `src/b.mts#b` | 1 |
| ❌ A new operation: no entry of the snapshot explains it |  | net | connect | `src/c.mts#go` | 1 |
| ❌ Test code outside allow.tests |  | fs.write | writeFile | `test/a.test.mts` | 1 |
| allowed | pawtrail.snap | exec | spawn | `src/a.mts#s` | 1 |
| allowed | ignore | fs.write | writeFile | `src/a.mts#<module>` | 1 |

</details>

<details><summary>Exclusions classified "high" or "check" (2)</summary>

| Classification | Location | Reason for the exclusion |
|---|---|---|
| high | `src/a.mts:14` | another OS |
| check | `src/a.mts:17` | slow |

</details>
