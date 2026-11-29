# pawtrail の結果

**失敗: 9 件**

- 記録: JS フック 9 件、strace 4 件(プロセス 2、うち JS フックあり 1)
- sink 1 か所、実行時に確かめられる注釈 3 件のうち、テストで通ったもの 2 件
- 行カバレッジ(全プロセス): 75.0%(30 / 40 行)
- 関数: 62.5%(5 / 8)、分岐: 60.0%(6 / 10)

## 失敗

| 判定 | 種類 | 操作 | 宛先 | 発生箇所 | パッケージ | プロセス | テスト | 回数 |
|---|---|---|---|---|---|---|---|---|
| 注釈の無い場所から発生 | fs.write | writeFile | {tmp}/out/a | src/b.mts:5 |  |  |  | 1 |
| 注釈の無い場所から発生 | net | connect |  | src/b.mts:6 |  |  |  | 1 |
| 宛先が注釈のパターン外 | fs.write | writeFile | {tmp}/elsewhere | src/a.mts:10 |  |  | t1 | 1 |
| テストコードからの操作が allow.tests の外 | fs.write | writeFile | {home}/x | test/a.test.mts:3 |  |  |  | 1 |
| 依存パッケージがポリシー外の操作をした | net | connect | 1.2.3.4:443 | src/c.mts:1 | evil |  |  | 1 |
| ランタイム内部からの操作が allow.runtime の外 | fs.write | unlink | /elsewhere |  |  |  |  | 1 |
| strace にだけ出る操作(JS フックの迂回) | fs.write | openat | {tmp}/hidden |  |  | node t.mts |  | 1 |
| JS フックの無いプロセスの操作が allow.unhooked の外 | fs.write | openat | {root}/.git/index.lock | 起動元 src/a.mts:30 |  | git status |  | 1 |
| サンドボックスが拒否した試み (EROFS) | fs.write | openat | {home}/.x |  |  | node t.mts |  | 1 |

## 報告: 記録で確かめられなかった注釈

| 注釈 | 種類 | パターン | 状態 |
|---|---|---|---|
| src/a.mts:19 | net | * | テストで一度も通らなかった sink |

## カバレッジ

テストを走らせたすべてのプロセス(子プロセス・Worker を含む)のカバレッジを合わせたものです。「分岐」は V8 のブロック(if/else、?:、&&・||・?? の右側、catch、ループの本体など)。「sink」は外部操作の箇所のうち、通らなかったもの / 全体です。

| ファイル | 行 | 関数 | 分岐 | sink | 通らなかった行 | 除外した行 |
|---|---|---|---|---|---|---|
| src/a.mts | 75.0% | 62.5% | 60.0% | 0 / 1 | 2-4, 9, 20-23, 30-31 | 4 |
| src/whole.mts | 100.0% | 62.5% | 60.0% |  |  |  |
| src/lines.mts | 97.5% | 62.5% | 60.0% |  | 7 |  |

### 通らなかった処理(5 件: 高 2、要確認 2、低 1)

どのプロセスでも一度も呼ばれなかった関数と、一度も通らなかった分岐(if/else、?:、&&・||・?? の右側、catch など)です。外側が通らなかったものだけを出します(その中は出さない)。「分類」はコードの形だけで決める汎用の静的ルールです: **高** は外部操作(sink)か抜け道を含む、**要確認** は関数呼び出し・外の状態の書き換え・ループ・await を含む、**低** は値を返すだけ・制御だけ・例外を投げるだけ・ローカル変数だけ・空。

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

## 全キャプチャ一覧

記録した外部操作 12 件です(許可されたものを含む)。「根拠」はその操作を通した注釈・設定、「strace」は JS の呼び出しの裏の syscall を strace でも確認できた件数です。

### ツール本体(11 行)

| 判定 | 根拠 | 記録 | 種類 | 操作 | 宛先(例) | 発生箇所 | パッケージ | プロセス | テスト(例) | 回数 | strace |
|---|---|---|---|---|---|---|---|---|---|---|---|
| **失敗**: ランタイム内部からの操作が allow.runtime の外 |  | JS | fs.write | unlink | /elsewhere |  |  |  |  | 1 | 0 |
| **失敗**: JS フックの無いプロセスの操作が allow.unhooked の外 |  | strace | fs.write | openat | {root}/.git/index.lock | 起動元 src/a.mts:30 |  | git status |  | 1 |  |
| **失敗**: strace にだけ出る操作(JS フックの迂回) |  | strace | fs.write | openat | {tmp}/hidden |  |  | node t.mts |  | 1 |  |
| **失敗**: サンドボックスが拒否した試み |  | strace | fs.write | openat | {home}/.x |  |  | node t.mts |  | 1 |  |
| **失敗**: 注釈の無い場所から発生 |  | JS | fs.write | writeFile | {tmp}/out/a | src/b.mts:5 |  |  |  | 1 | 0 |
| **失敗**: 注釈の無い場所から発生 |  | JS | net | connect |  | src/b.mts:6 |  |  |  | 1 | 0 |
| **失敗**: 依存パッケージがポリシー外の操作をした |  | JS | net | connect | 1.2.3.4:443 | src/c.mts:1 | evil |  |  | 1 | 0 |
| **失敗**: テストコードからの操作が allow.tests の外 |  | JS | fs.write | writeFile | {home}/x | test/a.test.mts:3 |  |  |  | 1 | 0 |
| **失敗**: 宛先が注釈のパターン外 | 注釈 src/a.mts:9 | JS | fs.write | writeFile | {tmp}/elsewhere | src/a.mts:10 |  |  | t1 | 1 | 0 |
| 許可 | 注釈 src/a.mts:29 | JS | exec | spawn | /usr/bin/git | src/a.mts:30 |  |  |  | 1 | 1 |
| 許可 | ignore | JS | fs.write | writeFile | /dev/null | src/a.mts:40 |  |  |  | 1 | 0 |

### テストコード(allow.tests、ファイルごと、1 行)

<details><summary>開く</summary>

| 判定 | 根拠 | 記録 | 種類 | 操作 | 宛先(例) | 発生箇所 | パッケージ | プロセス | テスト(例) | 回数 | strace |
|---|---|---|---|---|---|---|---|---|---|---|---|
| 許可 | allow.tests | JS | fs.write | writeFile | {tmp}/t | test/a.test.mts |  |  | t2 | 1 | 0 |

</details>
