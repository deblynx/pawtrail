# pawtrail の結果

**失敗: 9 件**

- 記録: JS フック 9 件、strace 4 件(プロセス 2、うち JS フックあり 1)
- スナップショット: 項目 3 件、うちこの実行で使われたもの 1 件。外部操作の呼び出し 3 か所
- 行カバレッジ(全プロセス): 75.0%(30 / 40 行)
- 関数: 62.5%(5 / 8)、分岐: 60.0%(6 / 10)

## スナップショットとの違い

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

使われなかった項目(報告のみ: テストがそこを通らなかったか、ツールがもうその操作をしなくなった): 2 件

| # | 場所 | 種類 | 経由 | 対象 | 理由 |
|---|---|---|---|---|---|
| 8 | `src/a.mts#c` | net | undici | `*` | r |
| 9 | `src/a.mts#w` | fs.write |  | `{tmp}/out/**` | r |

端末で番号を指定して承認します: `pawtrail accept <n>…`(`--as <パターン>` で対象を広げ、`--reason <文>` で理由を残す)。使われなかった項目は `pawtrail prune <n>…` で消します。そのあと pawtrail.snap をコミットします。

## ほかの失敗

| 判定 | 種類 | 操作 | 宛先 | 発生箇所 | 経由 | プロセス | テスト | 回数 |
|---|---|---|---|---|---|---|---|---|
| テストコードからの操作が allow.tests の外 | fs.write | writeFile | {home}/x | test/a.test.mts |  |  |  | 1 |
| サンドボックスが拒否した試み (EROFS) | fs.write | openat | {home}/.x | <runtime> |  | node t.mts |  | 1 |

## 報告: テストされていない外部操作の呼び出し

コードにある外部操作の呼び出しのうち、テストで一度も起きず、スナップショットのどの項目にも無いものです。その操作を起こすテストを足してください(使われていないコードなら消します)。

| 場所 | 種類 | API | 状態 |
|---|---|---|---|
| src/a.mts#d (src/a.mts:50) | dynamic | eval | テストがその行に到達しなかった |
| src/b.mts#b (src/b.mts:4) | exec | child_process.spawn | テストがその行に到達しなかった |

## カバレッジ

テストを走らせたすべてのプロセス(子プロセス・Worker を含む)のカバレッジを合わせたものです。「分岐」は V8 のブロック(if/else、?:、&&・||・?? の右側、catch、ループの本体など)。「外部操作」は外部操作の呼び出しのうち、通らなかったもの / 全体です。

| ファイル | 行 | 関数 | 分岐 | 外部操作 | 通らなかった行 | 除外した行 |
|---|---|---|---|---|---|---|
| src/a.mts | 75.0% | 62.5% | 60.0% | **1** / 2(50 行) | 2-4, 9, 20-23, 30-31, 50 | 4 |
| src/whole.mts | 100.0% | 62.5% | 60.0% |  |  |  |
| src/lines.mts | 97.5% | 62.5% | 60.0% |  | 7 |  |

### 通らなかった処理(5 件: 高 2、要確認 2、低 1)

どのプロセスでも一度も呼ばれなかった関数と、一度も通らなかった分岐(if/else、?:、&&・||・?? の右側、catch など)です。外側が通らなかったものだけを出します(その中は出さない)。「分類」はコードの形だけで決める汎用の静的ルールです: **高** は外部操作の呼び出しか抜け道を含む、**要確認** は関数呼び出し・外の状態の書き換え・ループ・await を含む、**低** は値を返すだけ・制御だけ・例外を投げるだけ・ローカル変数だけ・空。

| 分類 | 場所 | 種類 | 理由 | コード |
|---|---|---|---|---|
| 高 | src/a.mts:3:1 | 分岐 | 外部操作を含む | `line 3 'x'` |
| 高 | src/a.mts:9:1 | 関数 save | 外部操作を含む | `line 9 'x'` |
|  | src/a.mts:20:1 | 分岐 |  | `line 20 'x'` |
| 要確認 | src/a.mts:30:1 | 関数 load | 関数を呼ぶ | `line 30 'x'` |
| 低 | src/a.mts:2:1 | 分岐 | 値だけ | `line 2 'x'` |

### カバレッジから除外した行(3 箇所)

| 分類 | 場所 | 除外した行 | 除外の理由 | 分類の理由 |
|---|---|---|---|---|
| 低 | src/a.mts:12 | 12 | defensive | 例外を投げるだけ |
| 高 | src/a.mts:14 | 14-15 | another OS | 外部操作を含む |
| 要確認 | src/a.mts:17 | 17 | slow | ループ |

## スナップショット(項目 3 件)

| 場所 | 種類 | 経由 | 対象 | 理由 | 回数 |
|---|---|---|---|---|---|
| `src/a.mts#w` | fs.write |  | `{tmp}/out/**` | r | 0 |
| `src/a.mts#c` | net | undici | `*` | r | 0 |
| `src/a.mts#s` | exec |  | `git` | r | 1 |

## 全キャプチャ一覧

記録した外部操作 12 件です(許可されたものを含む)。「根拠」はその操作を通したもの(pawtrail.snap はスナップショットの項目)、「strace」は JS の呼び出しの裏の syscall を strace でも確認できた件数です。

### ツール本体(11 行)

| 判定 | 根拠 | 記録 | 種類 | 操作 | 宛先(例) | 発生箇所 | 経由 | プロセス | テスト(例) | 回数 | strace |
|---|---|---|---|---|---|---|---|---|---|---|---|
| **失敗**: 新しい操作(スナップショットのどの項目でも説明されない) |  | JS | fs.write | unlink | /elsewhere | <runtime> |  |  |  | 1 | 0 |
| **失敗**: 新しい操作(スナップショットのどの項目でも説明されない) |  | strace | fs.write | openat | {tmp}/hidden | <runtime> |  | node t.mts |  | 1 |  |
| **失敗**: サンドボックスが拒否した試み |  | strace | fs.write | openat | {home}/.x | <runtime> |  | node t.mts |  | 1 |  |
| **失敗**: 新しい操作(スナップショットのどの項目でも説明されない) |  | strace | fs.write | openat | {root}/.git/index.lock | src/a.mts#s | git | git status |  | 1 |  |
| **失敗**: 新しい操作(スナップショットのどの項目でも説明されない) |  | JS | fs.write | writeFile | {tmp}/elsewhere | src/a.mts#w |  |  | t1 | 1 | 0 |
| **失敗**: 新しい操作(スナップショットのどの項目でも説明されない) |  | JS | fs.write | writeFile | {tmp}/out/a | src/b.mts#b |  |  |  | 1 | 0 |
| **失敗**: 新しい操作(スナップショットのどの項目でも説明されない) |  | JS | net | connect |  | src/b.mts#b |  |  |  | 1 | 0 |
| **失敗**: 新しい操作(スナップショットのどの項目でも説明されない) |  | JS | net | connect | 1.2.3.4:443 | src/c.mts#go | evil |  |  | 1 | 0 |
| **失敗**: テストコードからの操作が allow.tests の外 |  | JS | fs.write | writeFile | {home}/x | test/a.test.mts |  |  |  | 1 | 0 |
| 許可 | pawtrail.snap | JS | exec | spawn | /usr/bin/git | src/a.mts#s |  |  |  | 1 | 1 |
| 許可 | ignore | JS | fs.write | writeFile | /dev/null | src/a.mts#<module> |  |  |  | 1 | 0 |

### テストコード(allow.tests、ファイルごと、1 行)

<details><summary>開く</summary>

| 判定 | 根拠 | 記録 | 種類 | 操作 | 宛先(例) | 発生箇所 | 経由 | プロセス | テスト(例) | 回数 | strace |
|---|---|---|---|---|---|---|---|---|---|---|---|
| 許可 | allow.tests | JS | fs.write | writeFile | {tmp}/t | test/a.test.mts |  |  | t2 | 1 | 0 |

</details>
