# アーキテクチャ

[English](../architecture.md) | 日本語

コードを変更する人向けに、コードの構成を説明します。pawtrail が何をするか、またその理由については [design.md](design.md) を、使い方については [README](../../README.ja.md) を参照してください。

## 全体構成

pawtrail は単一の Rust バイナリです(`src/main.rs` が `cli::run` を呼び出します)。`lint`・`run`・`verify` の各コマンドは 1 つのパイプラインを 3 段階の長さで実行するものであり、`review`・`accept`・`prune`・`snapshot import` はスナップショットと直前の verify の `report.json` に対して動作します。

```mermaid
flowchart LR
  subgraph lint["lint"]
    L1["lint.rs / lint_rs.rs<br/>sink"]
  end
  S["pawtrail.snap<br/>(accept, prune, snapshot import)"]
  subgraph run["run(lint の後)"]
    R1["run.rs<br/>strace → bwrap → テスト"]
    H["assets/hook.mjs<br/>すべての Node.js プロセス内"]
  end
  subgraph out["出力ディレクトリ(--out)"]
    O1["strace.log"]
    O2["hook/*.jsonl"]
    O3["coverage/*.json"]
    O4["exit-code, tmpdir"]
  end
  subgraph verify["verify(run の後、または単独)"]
    V1["strace.rs, stack.rs, symbolize.rs<br/>記録を読む"]
    V2["coverage.rs, classify.rs<br/>カバレッジ、分類"]
    V3["verify.rs, sites.rs, snapshot.rs<br/>検出結果とキャプチャ"]
    V4["report.rs + assets/report/<br/>report.md, comment.md, report.json, report.html"]
  end
  L1 --> R1
  R1 --> O1
  H --> O2
  H --> O3
  R1 --> O4
  O1 --> V1
  O2 --> V3
  O3 --> V2
  O4 --> V3
  L1 --> V3
  S --> V3
  V1 --> V3
  V2 --> V3
  V3 --> V4
```

- `lint` はソースを読み取って、そこで終了します。
- `run` は出力ディレクトリを削除し、strace 下のサンドボックス内でテストを開始し、記録を書き出して `verify` に進みます。
- `verify` は以前の `run` の記録を再度読み取ります。処理にはサンドボックスを必要としません。`pawtrail.snap` や `pawtrail.json` を変更してから `verify` を実行すると、テストを再実行せずに変更の影響を確認できます。
- `run --manifest` と `verify --manifest` は、さらに新しい `manifest.json` を指定されたものと比較します(`manifest::compare`)。別の場所で作成された記録(`run.json` 内のルートが異なるもの)または記録がない状態で `verify --manifest` を実行すると、判定を行わず入力のみを検査します(docs/provenance.md)。
- `accept` と `prune` は直前の `report.json` にある番号に基づいて `pawtrail.snap` を変更し(それ以降にスナップショットが変更されていた場合は拒否されます。`report.json` がそのフィンガープリントを保持しているためです)、その後 `verify` に進みます。`review` は直前の `report.json` の差分を表示します。`snapshot import` は `// pawtrail:` 注釈の理由を項目へ引き継ぎます(注釈から移行する際に 1 回だけ実行します)。

## モジュール

| モジュール | 役割 | 使用モジュール |
|---|---|---|
| `cli` | コマンドラインを扱います。オプション、`review`・`accept`・`prune`・`snapshot import`、各ステップの実行順、レポートの書き出し、終了コード(0 は合格、1 は問題または失敗、2 はエラー)を担当します。 | ほぼすべて |
| `config` | `pawtrail.json` を扱います。lint 対象、コマンド、`env`・`writable`・`vars`・`allow.tests`・`ignore`・`coverage`・`snapshot.generalize` を読み込みます。 | `patterns`、`snapshot` |
| `snapshot` | `pawtrail.snap` を扱います。項目(発生箇所・種類・経由・対象・理由)、ファイルの読み書き、どの項目が操作を説明するか、宛先を項目のパターンへ一般化する処理を担当します。 | `patterns` |
| `manifest` | `manifest.json` を扱います。入力・記録・テストが実行したプログラム(`run.json`)の SHA-256、実行ごとに変化しない要素に基づく結果のダイジェスト、実行をどこまで信頼できるか(`Trust`)をまとめます。 | `snapshot`、`strace` |
| `sites` | oxc と syn を用いて、ソース行が属する関数を修飾名(`file#Type::method`・`file#Class.method`・`file#outer/inner`・`<module>`)で特定します。これは項目のキーになります。 | `ast` |
| `patterns` | 対象パターン(`*`・`**`・`host:port`・`unix:/path`・`exec` 用のベース名)と変数(`{tmp}`・`{home}` など)を扱います。 | |
| `lint` | JavaScript と TypeScript の sink を検出します(スナップショット導入前から残っている `// pawtrail:` 注釈も `snapshot import` 用に読み取ります)。 | `ast`、`lint_rs` |
| `ast` | TypeScript コンパイラの構文木と同じ形式に整形した、oxc によるフラットな構文木です(最初の実装がこれを使用しており、その結果が `tests/golden/` です)。 | |
| `lint_rs` | `syn` を使った Rust 版の同様の仕組みです。標準ライブラリの外部操作、HTTP クレート、抜け道、およびテストコードとみなす範囲を検出します。 | |
| `run` | 出力ディレクトリを準備し(それ以外の削除は拒否します)、strace と bwrap のコマンドラインを組み立て、フックを書き出してテストを実行します。 | `config`、`strace` |
| `strace` | `strace -f -y -k` の出力をプロセスごとの操作に解析します。スレッドのプロセスへの統合、子プロセスと親プロセスの関連付け、名前空間をまたぐ PID、スタックを扱います。 | |
| `stack` | V8 スタックトレースをフレームに解析し、自分のコード・依存パッケージ(`node_modules/<pkg>`)・ランタイムを見分けます。 | |
| `symbolize` | strace `-k` のスタック(バイナリとオフセット)をバイナリの行テーブル(DWARF、addr2line)でソース行に対応付け、自分のコード・クレート・標準ライブラリを見分けます。 | `strace` |
| `coverage` | V8 の出力(`NODE_V8_COVERAGE`)から行・関数・分岐カバレッジを計算し、`// coverage: ignore` による除外を扱います。 | |
| `classify` | 一度も実行されなかったコードと除外箇所を、コードの形に基づいて分類(high / check / low)します。 | `ast`、`coverage` |
| `verify` | 検査本体です。フックの記録・strace の記録・スナップショット・ポリシーを突き合わせ、検出結果(`Finding`: 追加されることになる項目とともに番号付けされた新しい操作)と、記録されたすべての操作の一覧(`Capture`)を生成します。判定ルール(`RULES`)も含みます。 | 上記のほとんど |
| `report` | `report.md`、`comment.md`、および `report.html` のデータとページを生成します。 | `verify`、`coverage`、`classify` |
| `lang` | レポートと出力の言語を管理します(英語、または `--lang ja` で日本語)。 | |
| `util` | 最初にレポート作成で使われていた Node.js の関数と同じように振る舞うヘルパー群(パス・数値整形・文字列比較)と、引数内の機密情報のマスク処理(`redact`)を提供します。 | |

`assets/` にある 2 つのファイルが `include_str!` でバイナリに埋め込まれています。

- `assets/hook.mjs`: 記録用のフックです。監査対象の Node.js プロセス内で実行されるため(`NODE_OPTIONS=--import=…`)、素の JavaScript で書かれています。外部操作を行う関数をラップし、操作ごとに 1 行の JSON を書き出し、子プロセスへ `PAWTRAIL_TEST` でテスト名を渡します。
- `assets/report/report.js` と `report.css`: `report.html` のページを構成します。ページ内に埋め込まれた JSON から `textContent` のみを使ってすべてを構築し(データには他の人が書いたパス・テスト名・ソースコードが含まれるため)、ネットワークは一切使用しません。

## 出力ディレクトリ

`--out` で指定し、デフォルトは `<dir>/.pawtrail/` です。`run` が記録を書き出し、`run` と `verify` がレポートを書き出します(`--report` を指定した場合は別の場所に出力されます)。

| ファイル | 書き出し元 | 内容 |
|---|---|---|
| `.pawtrail-out` | `run` | 次回の `run` がこのディレクトリを削除できるようにするための印です。 |
| `strace.log` | サンドボックス外の strace | 記録されたすべてのシステムコールです。`-y`(ファイル記述子のパス)と、Rust ツールの場合は `-k`(スタック)が付きます。 |
| `hook/hook-<pid>-<n>.jsonl` | サンドボックス内の JS フック | 1 行につき 1 つの JSON オブジェクトです。`kind`(`start`・`fs.write`・`net`・`exec` など)・`op`・`target`・`pid`・`test`・`stack`・`params`(機密情報を隠した引数)などを含みます。 |
| `coverage/*.json` | サンドボックス内の V8 | すべての Node.js プロセスによる `NODE_V8_COVERAGE` の出力です。 |
| `probe/` | `run` | 記録の自己点検の結果です。その strace の記録、JS フックの記録、V8 の出力を含みます(README の「記録の自己点検」を参照してください)。 |
| `exit-code` | `run` | テストコマンドの終了コードです。 |
| `run.json` | テスト後の `run` | 実行時にしかわからない情報です。実行した pawtrail、マシン、テストが実行したプログラムとその SHA-256 を記録します。 |
| `manifest.json` | `run`、`verify` | 結果が何から作られたかを SHA-256 で示したものです。結果のダイジェストや実行をどこまで信頼できるかも含みます(`report.json` にも含まれます)。 |
| `tmpdir` | `run` | サンドボックスの `TMPDIR` の場所(OS の一時ディレクトリ内)です。`verify` が `{tmp}` を展開し、次回の `run` がそれを削除できるように記録します。 |
| `report.md`、`comment.md`、`report.html` | `run`、`verify` | `--lang` で指定された言語のレポートです。 |
| `report.json` | `run`、`verify` | `snapshot`(比較対象となった `pawtrail.snap` のフィンガープリント)・`summary`・`findings`・`entries`(スナップショットと各項目が現れた回数)・`captures`・`coverage` を含みます。言語の設定にかかわらず識別子(ルール ID や設定)と英語で書かれます。`review`・`accept`・`prune` がこれを読み込みます。 |

サンドボックス内で書き出される記録(`hook/`・`coverage/`)は監査対象のコードによって改変される可能性がありますが、`strace.log`・`exit-code`・`tmpdir` は改変できません。そのため判定は strace の記録に基づいて行われ、フックの記録はスタックとテスト名を追加するだけです(README の「記録の保護」を参照してください)。

## `verify` の内部処理

1. 記録を読み込みます。プロセスごとの strace の操作(`strace`)、フックの記録(`read_hook_logs`)、カバレッジ(`coverage`、続いて `classify`)です。
2. 各フック記録について実行元(`Who`)を特定します。パッケージ外にある最も内側のフレームをその関数(`sites`)に対応付け、最も内側のフレームが属するパッケージを `via` とします。テストコードはそのファイルで判別します。次に、`ignore`、すでに判定済みの呼び出し内の接続(`fetch`)、以前の書き込みに続く操作(`rm -r`)、テストコードに対する `allow.tests` のいずれに当たるかを判定し、どれでもなければそれを説明するスナップショットの項目を探すか、新しい操作とします。さらに strace の記録内の背後にあるシステムコールと照合します。この照合ではプロセスと宛先によるインデックスを使うため、処理量は線形に保たれます。
3. フックの記録で説明されない各 strace 操作について処理します。Rust プロセスではスタック(`symbolize`)から実行元を特定し、フックがあるプロセスでは `<runtime>`(strace のみで観測)とし、フックがないプロセスではプロセスを起動した関数(起動に関するフックの記録または spawn のスタックから取得)または `<command>` として、プログラムを `via` に設定します。その後、同じ判定を行います。
4. サンドボックスが拒否した試行(`EROFS`・`ENETUNREACH` など)、記録の欠落、失敗したテストコマンド、カバレッジの下限、書式が不正な除外も検出結果になります。
5. どの操作も説明しなかった項目や、その種類の項目がない関数内の sink(カバレッジに基づき、一度も到達しなかったもの、または記録なしに到達したもの)は、報告のみの検出結果になります。
6. 並べ替えを行います。検出結果は `RULES` の順、次に発生箇所で並べ、新しい操作、続いて現れなかった項目に番号を振ります。キャプチャは失敗を先にし、次に許可理由の順で並べます。新しい操作の項目では、その対象が一般化されます(`snapshot::generalize` で、その実行における `mkdtemp` 呼び出しのプレフィックスが使われます)。

## どこを変更するか

| 目的 | 変更箇所 |
|---|---|
| JavaScript で新しい sink を認識させる | `lint.rs`(静的な sink)、`assets/hook.mjs`(実行時の記録)、および新しい種類に strace との独自の照合が必要な場合は `verify.rs` を変更します。 |
| Rust で新しい sink を認識させる | `lint_rs.rs` を変更します。 |
| 判定を追加する | `verify.rs` の `RULES`(ID・英語・日本語)、`verify.rs` 内の判定箇所、および日英両方の README にある判定表を変更します。 |
| 発生箇所での関数の命名方法を変える | `sites.rs` と、`docs/snapshots.md`(両言語)にある発生箇所の表を変更します。 |
| 項目の対象が何から作られるかを変える | `snapshot.rs` の `generalize` と、`docs/snapshots.md`(両言語)の「対象」節を変更します。 |
| レポートの文言を追加・変更する | `report.rs` の `Lang::pick` と、`assets/report/report.js` の `t(en, ja)` を必ず両言語とも変更します。 |
| サンドボックスを変更する | `run.rs`(`sandbox_args`)と、日英両方の README にある「仕組み」および「信頼境界」を変更します。 |

pawtrail 自身のコードに新しい外部操作が加わると、自身の `pawtrail.snap` における新しい項目になります。それを受け入れて(`pawtrail accept`)変更とともに `pawtrail.snap` をコミットするまで、CI の自己監査(`pawtrail run .`)は失敗します。

## テスト

ユニットテストおよびエンドツーエンドテスト(README の「実装とテスト」を参照)に加えて、`tests/properties.rs` にプロパティベーステストがあり、Node.js を模倣したヘルパーを Node.js 自身と比較したり、ランダムな実行で `verify` の不変条件を検証したりしています。また `fuzz/` には、監査対象のコードやその作者が形作れるあらゆる入力に対するファズターゲットがあります。これらは他のテストでは見つからなかったバグを発見しました。パターンの途中の `**` がディレクトリを必要としていた問題、連続したスラッシュで `dirname` の挙動が Node と異なっていた問題、詳細が異なる検出結果がまとめられてしまっていた問題、そして UDP が記録されていなかった問題です。

## pawtrail 自身のカバレッジ

- **Rust**: CI の `coverage` ジョブが、テストの実行中に cargo-llvm-cov で Rust コードを測定し(サンドボックスのテストも含みます)、ジョブサマリーに概要を載せ、下限を下回ると失敗します(行 95%、関数 93%。下限設定時の実績は 96.0% と 94.2% でした)。ローカルでは `cargo llvm-cov --release` で測定できます(`cargo install cargo-llvm-cov` と `rustup component add llvm-tools-preview` が必要です)。
- **Rust の分岐**: `branch-coverage` ジョブが nightly Rust 上で参考情報として測定しています(`cargo +nightly llvm-cov --branch`。直近の測定時は 85.4% で、76% 未満のファイルはありません)。この測定では `if`・`while`・`&&`・`||` の条件が数えられ、`match` アームは対象になりません。行と領域の数え方も stable 版のジョブとは異なります。
- **JS フック**: 自身のテスト(`tests/hook/hook.test.mjs`)が、行の 99.2%、関数のすべて、分岐の 78.9%(V8)をカバーしています。`coverage` ジョブが pawtrail 自身を使ってこれを計算し、ジョブサマリーに載せます。プロパティテスト `the_hook_masks_like_pawtrail` は、フックが `util::redact` とまったく同じように機密情報をマスクすることを検証しています。
- **自己監査のカバレッジ**(レポートと PR コメントに記載されるもの)は、`assets/` 内の JavaScript のみの V8 カバレッジです。pawtrail はまだ監査対象のツールの Rust カバレッジを測定していません。`assets/report/report.js` はブラウザ上で動作し、テストでは実行されないためこの数値は低く出ますが、それは pawtrail 全体のカバレッジではありません。
