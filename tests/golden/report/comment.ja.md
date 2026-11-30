<!-- pawtrail-report -->
## pawtrail: tool

**❌ 失敗 9 件**

| 項目 | 結果 |
|---|---|
| 行 | 75.0%(30 / 40) |
| 関数 | 62.5%(5 / 8) |
| 分岐 | 60.0%(6 / 10) |
| 観測した外部操作 | 12 件(ツール本体 11 行、テストコード 1 行) |
| スナップショット | 項目 3 件、うち現れたもの 1 件(sink 3 か所) |
| 除外 | 3 か所(高 1、要確認 1、低 1) |

### スナップショットとの違い

新しい操作(失敗: pawtrail.snap のどの項目でも説明されない): 7 件

| # | 場所 | 種類 | 経由 | 項目の対象 | 宛先(例) | テスト(例) | 回数 |
|---|---|---|---|---|---|---|---|
| 1 | `<runtime>` | fs.write |  | `/elsewhere` | /elsewhere |  | 1 |
| 2 | `<runtime>`(strace にだけ出た: JS フックの迂回) | fs.write |  | `{tmp}/hidden` | {tmp}/hidden |  | 1 |
| 3 | `src/a.mts#s` (src/a.mts:30) | fs.write | git | `{root}/.git/index.lock` | {root}/.git/index.lock |  | 1 |
| 4 | `src/a.mts#w` (src/a.mts:10) | fs.write |  | `{tmp}/elsewhere` | {tmp}/elsewhere | t1 | 1 |
| 5 | `src/b.mts#b` (src/b.mts:5) | fs.write |  | `{tmp}/out/a` | {tmp}/out/a |  | 1 |
| 6 | `src/b.mts#b` (src/b.mts:6) | net |  |  |  |  | 1 |
| 7 | `src/c.mts#go` (src/c.mts:1) | net | evil | `1.2.3.4:443` | 1.2.3.4:443 |  | 1 |

現れなかった項目(報告のみ: テストがそこを通らなかっただけかもしれない): 2 件

| # | 場所 | 種類 | 経由 | 対象 | 理由 |
|---|---|---|---|---|---|
| 8 | `src/a.mts#c` | net | undici | `*` | r |
| 9 | `src/a.mts#w` | fs.write |  | `{tmp}/out/**` | r |

端末で番号を指定して承認します: `pawtrail accept <n>…`(`--as <パターン>` で対象を広げ、`--reason <文>` で理由を残す)。現れなかった項目は `pawtrail prune <n>…` で消します。そのあと pawtrail.snap をコミットします。

### ほかの失敗

| 判定 | 種類 | 宛先(例) | 発生箇所 | 経由 | テスト(例) | 回数 |
|---|---|---|---|---|---|---|
| テストコードからの操作が allow.tests の外 | fs.write | `{home}/x` | `test/a.test.mts` |  |  | 1 |
| サンドボックスが拒否した試み(EROFS) | fs.write | `{home}/.x` | `<runtime>` |  |  | 1 |

### 通らなかったところ

| ファイル | 行 | 関数 | 分岐 | 通らなかった処理 |
|---|---|---|---|---|
| `src/a.mts` | 75.0% | 62.5% | 60.0% | 2:1 低、9:1 高、20:1 、30:1 要確認、3:1 高 |
| `src/lines.mts` | 97.5% | 62.5% | 60.0% |  |

<details><summary>項目の無い関数の sink(2 件)</summary>

| 場所 | 種類 | 状態 |
|---|---|---|
| `src/a.mts#d` | dynamic | 項目の無い関数の sink で、テストで一度も通らなかったもの |
| `src/b.mts#b` | exec | 項目の無い関数の sink で、テストで一度も通らなかったもの |

</details>

<details><summary>ツール本体の外部操作(11 行、許可されたものを含む)</summary>

| 可否 | 根拠 | 種類 | 操作 | 発生箇所 | 回数 |
|---|---|---|---|---|---|
| ❌ 新しい操作(スナップショットのどの項目でも説明されない) |  | fs.write | unlink | `<runtime>` | 1 |
| ❌ 新しい操作(スナップショットのどの項目でも説明されない) |  | fs.write | openat | `<runtime>` | 1 |
| ❌ サンドボックスが拒否した試み |  | fs.write | openat | `<runtime>` | 1 |
| ❌ 新しい操作(スナップショットのどの項目でも説明されない) |  | fs.write | openat | `src/a.mts#s` | 1 |
| ❌ 新しい操作(スナップショットのどの項目でも説明されない) |  | fs.write | writeFile | `src/a.mts#w` | 1 |
| ❌ 新しい操作(スナップショットのどの項目でも説明されない) |  | fs.write | writeFile | `src/b.mts#b` | 1 |
| ❌ 新しい操作(スナップショットのどの項目でも説明されない) |  | net | connect | `src/b.mts#b` | 1 |
| ❌ 新しい操作(スナップショットのどの項目でも説明されない) |  | net | connect | `src/c.mts#go` | 1 |
| ❌ テストコードからの操作が allow.tests の外 |  | fs.write | writeFile | `test/a.test.mts` | 1 |
| 許可 | pawtrail.snap | exec | spawn | `src/a.mts#s` | 1 |
| 許可 | ignore | fs.write | writeFile | `src/a.mts#<module>` | 1 |

</details>

<details><summary>除外のうち「高」「要確認」(2 か所)</summary>

| 分類 | 場所 | 除外の理由 |
|---|---|---|
| 高 | `src/a.mts:14` | another OS |
| 要確認 | `src/a.mts:17` | slow |

</details>
