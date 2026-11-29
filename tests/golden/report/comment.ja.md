<!-- pawtrail-report -->
## pawtrail: tool

**❌ 失敗 9 件**

| 項目 | 結果 |
|---|---|
| 行 | 75.0%(30 / 40) |
| 関数 | 62.5%(5 / 8) |
| 分岐 | 60.0%(6 / 10) |
| 観測した外部操作 | 12 件(ツール本体 11 行、テストコード 1 行) |
| 注釈 | 3 件のうちテストで通ったもの 2 件(sink 1 か所) |
| 除外 | 3 か所(高 1、要確認 1、低 1) |

### 失敗

| 判定 | 種類 | 宛先(例) | 発生箇所 | パッケージ | テスト(例) | 回数 |
|---|---|---|---|---|---|---|
| 注釈の無い場所から発生 | fs.write | `{tmp}/out/a` | `src/b.mts:5` |  |  | 1 |
| 注釈の無い場所から発生 | net |  | `src/b.mts:6` |  |  | 1 |
| 宛先が注釈のパターン外 | fs.write | `{tmp}/elsewhere` | `src/a.mts:10` |  | t1 | 1 |
| テストコードからの操作が allow.tests の外 | fs.write | `{home}/x` | `test/a.test.mts:3` |  |  | 1 |
| 依存パッケージがポリシー外の操作をした | net | `1.2.3.4:443` | `src/c.mts:1` | evil |  | 1 |
| ランタイム内部からの操作が allow.runtime の外 | fs.write | `/elsewhere` |  |  |  | 1 |
| strace にだけ出る操作(JS フックの迂回) | fs.write | `{tmp}/hidden` |  |  |  | 1 |
| JS フックの無いプロセスの操作が allow.unhooked の外 | fs.write | `{root}/.git/index.lock` | `起動元 src/a.mts:30` |  |  | 1 |
| サンドボックスが拒否した試み(EROFS) | fs.write | `{home}/.x` |  |  |  | 1 |

### 通らなかったところ

| ファイル | 行 | 関数 | 分岐 | 通らなかった処理 |
|---|---|---|---|---|
| `src/a.mts` | 75.0% | 62.5% | 60.0% | 2:1 低、9:1 高、20:1 、30:1 要確認、3:1 高 |
| `src/lines.mts` | 97.5% | 62.5% | 60.0% |  |

<details><summary>記録で確かめられなかった注釈(1 件)</summary>

| 注釈 | 種類 | 状態 |
|---|---|---|
| `src/a.mts:19` | net | テストで一度も通らなかった sink |

</details>

<details><summary>ツール本体の外部操作(11 行、許可されたものを含む)</summary>

| 可否 | 根拠 | 種類 | 操作 | 発生箇所 | 回数 |
|---|---|---|---|---|---|
| ❌ ランタイム内部からの操作が allow.runtime の外 |  | fs.write | unlink |  | 1 |
| ❌ JS フックの無いプロセスの操作が allow.unhooked の外 |  | fs.write | openat | `起動元 src/a.mts:30` | 1 |
| ❌ strace にだけ出る操作(JS フックの迂回) |  | fs.write | openat | `node t.mts` | 1 |
| ❌ サンドボックスが拒否した試み |  | fs.write | openat | `node t.mts` | 1 |
| ❌ 注釈の無い場所から発生 |  | fs.write | writeFile | `src/b.mts:5` | 1 |
| ❌ 注釈の無い場所から発生 |  | net | connect | `src/b.mts:6` | 1 |
| ❌ 依存パッケージがポリシー外の操作をした |  | net | connect | `src/c.mts:1` | 1 |
| ❌ テストコードからの操作が allow.tests の外 |  | fs.write | writeFile | `test/a.test.mts:3` | 1 |
| ❌ 宛先が注釈のパターン外 | 注釈 src/a.mts:9 | fs.write | writeFile | `src/a.mts:10` | 1 |
| 許可 | 注釈 src/a.mts:29 | exec | spawn | `src/a.mts:30` | 1 |
| 許可 | ignore | fs.write | writeFile | `src/a.mts:40` | 1 |

</details>

<details><summary>除外のうち「高」「要確認」(2 か所)</summary>

| 分類 | 場所 | 除外の理由 |
|---|---|---|
| 高 | `src/a.mts:14` | another OS |
| 要確認 | `src/a.mts:17` | slow |

</details>
