# アーキテクチャ

[English](../architecture.md) | 日本語

コードを変更する人のために、コードの構成を説明します。pawtrail が何をするのか、またその理由については [design.md](design.md) を、使い方については [README](../../README.ja.md) をご覧ください。

## 全体像

pawtrail は 1 つの Rust バイナリです(`src/main.rs` が `cli::run` を呼び出します)。コマンドの `lint`・`run`・`verify` は 1 つのパイプラインの 3 通りの長さにあたり、`review`・`accept`・`prune` はスナップショットと直前の verify の `report.json` に対して動作します。

```mermaid
flowchart LR
  subgraph lint["lint"]
    L1["lint.rs / lint_rs.rs<br/>外部操作の呼び出し"]
  end
  S["pawtrail.snap<br/>(accept, prune)"]
  subgraph run["run (lint に続けて)"]
    R1["run.rs<br/>strace → bwrap → テスト"]
    H["assets/hook.mjs<br/>各 Node.js プロセス内"]
  end
  subgraph out["出力ディレクトリ (--out)"]
    O1["strace.log"]
    O2["hook/*.jsonl"]
    O3["coverage/*.json"]
    O4["exit-code, tmpdir"]
  end
  subgraph verify["verify (run に続けて、または単独)"]
    V1["strace.rs, stack.rs, symbolize.rs<br/>記録を読む"]
    V2["coverage.rs, classify.rs<br/>カバレッジ、分類"]
    V3["verify.rs, sites.rs, snapshot.rs<br/>検出結果と記録一覧"]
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

- `lint` はソースコードを読み取り、そこで終了します。
- `run` は出力ディレクトリを削除し、strace の下でサンドボックス内のテストを開始して記録を書き出し、`verify` へ進みます。
- `verify` は以前の `run` の記録をもう一度読み込みます。この処理にはサンドボックスは不要です。`pawtrail.snap` や `pawtrail.json` を変更して `verify` を実行すれば、テストをやり直さずに変更の影響を確認できます。
- `run --manifest` と `verify --manifest` は、その後新しい `manifest.json` を指定された `manifest.json` と比較します(`manifest::compare`)。別の場所で作成された記録(`run.json` のルートが異なる場合)や記録がない状態で `verify --manifest` を実行すると、判定を行わずに入力だけを確認します(docs/provenance.md)。
- `accept` と `prune` は直前の `report.json` にある番号を使って `pawtrail.snap` を変更し(それ以降にスナップショットが変更されている場合は拒否されます。`report.json` がそのフィンガープリントを保持しているためです)、続けて `verify` を実行します。`review` は直前の `report.json` の差分を表示します。

## モジュール

| モジュール | 役割 | 使用するモジュール |
|---|---|---|
| `cli` | コマンドラインを扱います。オプション、手順の順序、レポートの書き出し、`review`・`accept`・`prune`、終了コード(0: 合格、1: 問題または失敗、2: エラー)を担当します。 | ほぼすべて |
| `config` | `pawtrail.json` を扱います。lint の対象、コマンド、`env`・`writable`・`vars`・`allow.tests`・`ignore`・`coverage`・`snapshot.generalize` を読み込みます。 | `patterns`・`snapshot` |
| `snapshot` | `pawtrail.snap` を扱います。項目(発生箇所・種類・経由・対象・理由)、ファイルの読み書き、どの項目が操作を説明するか、また宛先を項目のパターンへ一般化する処理を担当します。 | `patterns` |
| `manifest` | `manifest.json` を扱います。入力・記録・テストが実行したプログラム(`run.json`)の SHA-256、実行ごとに変わらない要素に基づく結果のダイジェスト、実行をどこまで信頼できるか(`Trust`)を算出します。 | `snapshot`・`strace` |
| `sites` | oxc と syn を使って、ソース行が属する関数を修飾名(`file#Type::method`・`file#Class.method`・`file#outer/inner`・`<module>`)で特定します。これは項目のキーになります。 | `ast` |
| `patterns` | 対象パターン(`*`・`**`・`host:port`・`unix:/path`、`exec` のベース名)と変数(`{tmp}`・`{home}` など)を扱います。 | |
| `lint` | JavaScript と TypeScript の外部操作の呼び出しを検出します。 | `ast`・`lint_rs` |
| `ast` | 分類のために oxc からフラットな構文木を構築します。 | |
| `lint_rs` | `syn` を使って Rust 向けに同じ処理を行います。標準ライブラリの外部操作、HTTP クレート、抜け道、テストコードとみなす範囲を扱います。 | |
| `run` | 出力ディレクトリを準備し(それ以外の削除は拒否します)、strace と bwrap のコマンドラインを組み立て、フックを書き出してテストを実行します。 | `config`・`strace` |
| `strace` | `strace -f -y -k` の出力をプロセスごとの操作に解析します。スレッドのプロセスへの統合、子プロセスと親プロセスの紐付け、名前空間をまたぐ PID、スタックを扱います。 | |
| `stack` | V8 のスタックトレースをフレームに解析し、自身のコード・依存パッケージ(`node_modules/<pkg>`)・ランタイムを見分けます。 | |
| `symbolize` | strace `-k` のスタック(バイナリ + オフセット)をバイナリの行番号テーブル(DWARF、addr2line)でソース行に対応付け、自身のコード・クレート・標準ライブラリを見分けます。 | `strace` |
| `coverage` | V8 の出力(`NODE_V8_COVERAGE`)から行・関数・分岐のカバレッジと、`// coverage: ignore` による除外を取得します。 | |
| `classify` | 一度も実行されなかったコードと除外について、コードの形から分類(high / check / low)を行います。 | `ast`・`coverage` |
| `verify` | 検証の本体です。フックの記録・strace の記録・スナップショット・ポリシーを結合し、検出結果(`Finding`、追加される項目とともに番号付けされた新しい操作)と捕捉されたすべての操作の一覧(`Capture`)を生成します。ルール(`RULES`)も定義します。 | 上記のほとんど |
| `report` | `report.md`・`comment.md` と、`report.html` のデータおよびページを生成します。 | `verify`・`coverage`・`classify` |
| `lang` | レポートと出力の言語を扱います(英語、または `--lang ja` で日本語)。 | |
| `util` | JS フックの記録と strace の記録を同じ基準で比較できるように、Node.js と同じ振る舞いをするヘルパー(パス・数値の書式・文字列比較)と、引数内の機密情報を隠す処理(`redact`)を提供します。 | |

`assets/` 内の 2 つのファイルは `include_str!` でバイナリに埋め込まれています。

- `assets/hook.mjs`: 記録用のフックです。監査対象の Node.js プロセス内で実行されるため(`NODE_OPTIONS=--import=…`)、素の JavaScript で書かれています。外部操作を行う関数をラップし、操作ごとに 1 行の JSON を書き出し、`PAWTRAIL_TEST` で子プロセスにテスト名を渡します。
- `assets/report/report.js` と `report.css`: `report.html` のページです。ページ内に埋め込まれた JSON から `textContent` のみを使ってすべてを構築し(データには他者が書いたパス・テスト名・ソースコードが含まれるため)、ネットワークは一切使いません。

## 出力ディレクトリ

`--out` で指定し、デフォルトは `<dir>/.pawtrail/` です。`run` が記録を書き出し、`run` と `verify` がレポートを書き出します(`--report` を指定すると別の場所に書き出します)。

| ファイル | 書き出し元 | 内容 |
|---|---|---|
| `.pawtrail-out` | `run` | 次回 `run` を実行したときにこのディレクトリを削除できるようにするための目印です。 |
| `strace.log` | strace(サンドボックス外) | 記録されたすべてのシステムコールです。`-y`(ファイルディスクリプタのパス)と、Rust ツールの場合は `-k`(スタック)が付きます。 |
| `hook/hook-<pid>-<n>.jsonl` | JS フック(サンドボックス内) | 1 行につき 1 つの JSON オブジェクトで、`kind`(`start`・`fs.write`・`net`・`exec` など)・`op`・`target`・`pid`・`test`・`stack`・`params`(機密情報を隠した引数)などが記録されます。 |
| `coverage/*.json` | V8(サンドボックス内) | すべての Node.js プロセスの `NODE_V8_COVERAGE` 出力です。 |
| `probe/` | `run` | 記録の自己点検用ディレクトリで、その strace 記録、JS フックの記録、V8 の記録が入ります([reference.md](reference.md#仕組み)の「記録の自己点検」を参照してください)。 |
| `exit-code` | `run` | テストコマンドの終了コードです。 |
| `run.json` | `run`(テスト後) | 実行時しか分からない情報で、実行した pawtrail、マシン、テストが実行したプログラムとその SHA-256 が記録されます。 |
| `manifest.json` | `run`・`verify` | 結果が何から作られたかを示す SHA-256、結果のダイジェスト、実行をどこまで信頼できるかが記録されます(`report.json` にも含まれます)。 |
| `tmpdir` | `run` | サンドボックスの `TMPDIR` があった場所(OS の一時ディレクトリ内)です。`verify` が `{tmp}` を展開し、次回の `run` がそれを削除できるように記録されます。 |
| `report.md`・`comment.md`・`report.html` | `run`・`verify` | `--lang` で指定された言語のレポートです。 |
| `report.json` | `run`・`verify` | `snapshot`(比較した `pawtrail.snap` のフィンガープリント)・`summary`・`findings`・`entries`(スナップショットと各項目の出現回数)・`captures`・`coverage` が入ります。言語設定にかかわらず識別子(ルール ID・設定)と英語で書かれます。`review`・`accept`・`prune` がこれを読み込みます。 |

サンドボックス内で書き込まれる記録(`hook/`・`coverage/`)は監査対象のコードによって改変され得ますが、`strace.log`・`exit-code`・`tmpdir` は改変できません。そのため判定は strace の記録に基づき、フックの記録はスタックとテスト名を追加するだけです([reference.md](reference.md#仕組み)の「記録の保護」を参照してください)。

## `verify` の内部

1. 記録を読み込みます。プロセスごとの strace の操作(`strace`)、フックの記録(`read_hook_logs`)、カバレッジ(`coverage`、続いて `classify`)です。
2. フックの記録ごとに実行元(`Who`)を特定します。パッケージ外の最も内側のフレームを関数(`sites`)に対応付け、最も内側のフレームのパッケージを `via` とします。テストコードはファイルで判定します。次に、`ignore`・すでに判定済みの呼び出し内の接続(`fetch`)・先の書き込みに続く操作(`rm -r`)・テストコードに対する `allow.tests` のいずれかに該当するかを判断し、どれでもなければスナップショットの項目が説明するか、または新しい操作とします。そして strace の記録内の背後にあるシステムコールと照合します。照合にはプロセスと宛先によるインデックスを使うため、線形時間に収まります。
3. フックの記録で説明されない strace の操作ごとに、Rust プロセスではスタックから実行元を特定し(`symbolize`)、フックのあるプロセスでは `<runtime>`(strace のみで観測)、フックのないプロセスではプロセスを起動した関数(起動時のフック記録または spawn のスタックから特定)または `<command>` として、プログラムを `via` にします。その後、同じ判断を行います。
4. サンドボックスが拒否した試行(`EROFS`・`ENETUNREACH` など)、欠落した記録、失敗したテストコマンド、カバレッジの下限割れ、書式が不正な除外も検出結果になります。
5. 何も説明しなかった項目(使われなかった項目)と、テストされていない外部操作の呼び出し(その種類の項目がない関数内の外部操作の呼び出し。カバレッジ上は一度も到達していないか、記録なしに到達したもの)は、報告のみの検出結果になります。
6. 並べ替えを行います。検出結果は `RULES` の順、次に発生箇所順とし、新しい操作に番号を振ってから使われなかった項目に番号を振ります。捕捉された操作は失敗を先にし、次にそれを許可したもので並べます。新しい操作の項目では対象を一般化します(`snapshot::generalize`、その実行での `mkdtemp` 呼び出しのプレフィックスを使用)。

## 変更箇所の対応

| 目的 | 変更箇所 |
|---|---|
| JavaScript で新しい外部操作の呼び出しを認識させる | `lint.rs`(静的な外部操作の呼び出し)、`assets/hook.mjs`(実行時の記録)、および新しい種類で strace との独自の照合が必要な場合は `verify.rs` を変更します。 |
| Rust で新しい外部操作の呼び出しを認識させる | `lint_rs.rs` を変更します。 |
| 判定を追加する | `verify.rs` の `RULES`(ID・英語・日本語)、`verify.rs` 内の判定箇所、および `docs/reference.md` の判定表(両言語)を変更します。 |
| 発生箇所での関数名の付け方を変える | `sites.rs` と、`docs/snapshots.md` の発生箇所の表(両言語)を変更します。 |
| 項目の対象の作り方を変える | `snapshot.rs` の `generalize` と、`docs/snapshots.md` の「対象」(両言語)を変更します。 |
| レポートの文言を追加・変更する | `Lang::pick` を使った `report.rs`、`t(en, ja)` を使った `assets/report/report.js` を変更します(常に両言語で対応します)。 |
| サンドボックスを変更する | `run.rs`(`sandbox_args`)、`docs/reference.md` の「仕組み」、および README の「信頼境界」(両言語)を変更します。 |

pawtrail 自身のコードにおける新しい外部操作は、自身の `pawtrail.snap` の新しい項目になります。CI の自己監査(`pawtrail run .`)は、それが受け入れられ(`pawtrail accept`)、`pawtrail.snap` が変更とともにコミットされるまで失敗します。

## テスト

テストスイートの一覧は [CONTRIBUTING.md](../../CONTRIBUTING.md#tests) にあります。単体テストとエンドツーエンドテストに加えて、Node.js を模倣したヘルパーを Node.js 自体と比較しランダムな実行に対して `verify` の不変条件を検証する `tests/properties.rs` のプロパティベーステストと、監査対象のコードやその作者が形作れるすべての入力に対する `fuzz/` のファズターゲットがあります。

## pawtrail 自体のカバレッジ

- **Rust**: CI の `coverage` ジョブは、テストの実行中(サンドボックスのテストを含む)に cargo-llvm-cov で Rust コードを計測し、サマリーをジョブサマリーに出力して、下限(行 95%、関数 93%)を下回ると失敗します。ローカルでは `cargo llvm-cov --release` で実行できます(`cargo install cargo-llvm-cov` と `rustup component add llvm-tools-preview` が必要です)。
- **Rust の分岐**: `branch-coverage` ジョブは参考情報として、nightly Rust(`cargo +nightly llvm-cov --branch`)で分岐を計測します。`match` アームではなく `if`・`while`・`&&`・`||` の条件を数え、行と領域の数え方は stable のジョブとは異なります。
- **JS フック**: 独自のテスト(`tests/hook/hook.test.mjs`)が、行の 99.2%、すべての関数、分岐の 78.9% をカバーしています(V8)。`coverage` ジョブはこれを pawtrail 自身で算出し、ジョブサマリーに出力します。プロパティテスト `the_hook_masks_like_pawtrail` は、フックが `util::redact` とまったく同じように機密情報をマスクすることを検証します。
- **自己監査のカバレッジ**(レポートと PR コメントに記載されるもの)は、`assets/` 内の JavaScript だけの V8 カバレッジです。pawtrail は監査対象ツールの Rust カバレッジをまだ計測しません。`assets/report/report.js` はブラウザ上で動き、テストでは一度も実行されないため、その数値は低いままになります。これは pawtrail のカバレッジではありません。
