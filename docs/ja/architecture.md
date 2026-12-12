# アーキテクチャ

[English](../architecture.md) | 日本語

コードを変更する方向けに、コードの構成を説明します。pawtrail が何をするか、およびその理由については [design.md](design.md) を、使い方については [README](../../README.ja.md) を参照してください。

## 全体像

pawtrail は 1 つの Rust バイナリです(`src/main.rs` が `cli::run` を呼び出します)。`lint`・`run`・`verify` のコマンドは 1 つのパイプラインを 3 通りの長さで実行するものであり、`review`・`accept`・`prune`・`snapshot import` はスナップショットと直近の verify による `report.json` に対して動作します。

```mermaid
flowchart LR
  subgraph lint["lint"]
    L1["lint.rs / lint_rs.rs<br/>外部操作の呼び出し"]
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
    V1["strace.rs, stack.rs, symbolize.rs<br/>記録の読み込み"]
    V2["coverage.rs, classify.rs<br/>カバレッジ・分類"]
    V3["verify.rs, sites.rs, snapshot.rs<br/>所見と捕捉した操作"]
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

- `lint` はソースを読み込み、そこで終了します。
- `run` は出力ディレクトリを削除し、strace 配下のサンドボックス内でテストを実行して記録を書き出し、`verify` へ進みます。
- `verify` は過去の `run` の記録を再び読み込みます。処理にサンドボックスは不要です。`pawtrail.snap` や `pawtrail.json` を変更して `verify` を実行すると、テストをやり直さずに変更の影響を確認できます。
- `run --manifest` と `verify --manifest` は、続けて新しい `manifest.json` を指定されたものと照合します(`manifest::compare`)。別の場所で作成された記録(`run.json` 内のルートが異なるもの)または記録がない状態で `verify --manifest` を実行すると、判定は行わず入力のみを確認します(docs/provenance.md)。
- `accept` と `prune` は直近の `report.json` にある番号で `pawtrail.snap` を更新し(`report.json` がスナップショットのフィンガープリントを保持しているため、その後にスナップショットが変更されていた場合は拒否されます)、続けて `verify` へ進みます。`review` は直近の `report.json` にある差分を表示します。`snapshot import` は `// pawtrail:` 注釈の理由を項目へ引き継ぎます(注釈から移行する際に 1 回だけ使用します)。

## モジュール

| モジュール | 役割 | 利用モジュール |
|---|---|---|
| `cli` | コマンドライン処理を担当します。オプションの解析、手順の実行順序、レポートの書き出し、`review`・`accept`・`prune`・`snapshot import`、終了コード(0 は合格、1 は問題または失敗、2 はエラー)を扱います。 | ほぼすべて |
| `config` | `pawtrail.json` を扱います。lint 対象、コマンド、`env`・`writable`・`vars`・`allow.tests`・`ignore`・`coverage`・`snapshot.generalize` を読み込みます。 | `patterns`、`snapshot` |
| `snapshot` | `pawtrail.snap` を扱います。項目(発生箇所・種類・経由・対象・理由)、ファイルの読み書き、ある操作をどの項目が説明できるかの判定、対象から項目のパターンへの一般化を行います。 | `patterns` |
| `manifest` | `manifest.json` を扱います。入力・記録・テストが実行したプログラム(`run.json`)の SHA-256、実行ごとの変化に左右されない要素による結果のダイジェスト、実行をどこまで信頼できるか(`Trust`)を扱います。 | `snapshot`、`strace` |
| `sites` | oxc と syn を用いて、ソースの行が属する関数を修飾名(`file#Type::method`、`file#Class.method`、`file#outer/inner`、`<module>`)で特定します。これが項目のキーになります。 | `ast` |
| `patterns` | 対象パターン(`*`・`**`・`host:port`・`unix:/path`・`exec` のベース名)と変数(`{tmp}`・`{home}` など)を扱います。 | |
| `lint` | JavaScript と TypeScript の外部操作の呼び出し(および `snapshot import` 用に読み込む `// pawtrail:` コメント)を検出します。 | `ast`、`lint_rs` |
| `ast` | oxc から変換したフラットな構文木であり、TypeScript コンパイラの構文木と同じ形状を持ちます(最初の実装がそれを用いており、その結果が `tests/golden/` にあります)。 | |
| `lint_rs` | `syn` を用いて Rust 向けに同様の検出を行います。標準ライブラリの外部操作・HTTP クレート・抜け道・テストコードとみなす範囲を判定します。 | |
| `run` | 出力ディレクトリを準備し(それ以外のディレクトリの削除は拒否します)、strace と bwrap のコマンドラインを組み立て、フックを書き出し、テストを実行します。 | `config`、`strace` |
| `strace` | `strace -f -y -k` の出力をプロセスごとの操作に解析します。スレッドはプロセスに統合し、子プロセスは親に結び付け、名前空間をまたぐ PID やスタックを処理します。 | |
| `stack` | V8 のスタックトレースをフレームに解析し、自身のコード・依存パッケージ(`node_modules/<pkg>`)・ランタイムを区別します。 | |
| `symbolize` | strace `-k` のスタック(バイナリとオフセット)をバイナリの行番号テーブル(DWARF、addr2line)でソース行に対応付け、自身のコード・クレート・標準ライブラリを区別します。 | `strace` |
| `coverage` | V8 の出力(`NODE_V8_COVERAGE`)からの行・関数・分岐のカバレッジ、および `// coverage: ignore` による除外を扱います。 | |
| `classify` | 実行されなかったコードと除外されたコードの形状に基づき、分類(high / check / low)を行います。 | `ast`、`coverage` |
| `verify` | 検証の本体です。フックの記録・strace の記録・スナップショット・ポリシーを結合し、検出結果(`Finding`、追加される項目とともに番号付けされた新しい操作)とキャプチャされた全操作の一覧(`Capture`)を生成します。判定ルール(`RULES`)もここにあります。 | 上記のほとんど |
| `report` | `report.md`、`comment.md`、`report.html` のデータとページを生成します。 | `verify`、`coverage`、`classify` |
| `lang` | レポートと出力の言語(英語、または `--lang ja` による日本語)を扱います。 | |
| `util` | レポートの最初の実装で用いていた Node.js の関数と同様に振る舞うヘルパー(パス・数値整形・文字列比較)と、引数内の秘密情報の秘匿(`redact`)を提供します。 | |

`assets/` にある 2 つのファイルが `include_str!` でバイナリに埋め込まれています。

- `assets/hook.mjs`: 記録用のフックです。監査対象の Node.js プロセス内で実行されるため(`NODE_OPTIONS=--import=…`)、素の JavaScript で書かれています。外部操作を行う関数をラップし、操作ごとに 1 行の JSON を書き出し、`PAWTRAIL_TEST` で子プロセスへテスト名を引き継ぎます。
- `assets/report/report.js` と `report.css`: `report.html` のページを構成します。ページ内に埋め込まれた JSON から `textContent` のみを用いてすべてを構築し(データには他者が書いたパス・テスト名・ソースコードが含まれるため)、ネットワークは一切使用しません。

## 出力ディレクトリ

`--out` で指定し、デフォルトは `<dir>/.pawtrail/` です。`run` が記録を書き出し、`run` と `verify` がレポートを書き出します(`--report` を指定した場合は別の場所に出力されます)。

| ファイル | 書き出し元 | 内容 |
|---|---|---|
| `.pawtrail-out` | `run` | 次回の `run` がこのディレクトリを削除できるようにするための目印です。 |
| `strace.log` | サンドボックス外の strace | 記録されたすべてのシステムコールです。`-y`(ファイル記述子のパス)付きで記録され、Rust ツールでは `-k`(スタック)も付きます。 |
| `hook/hook-<pid>-<n>.jsonl` | サンドボックス内の JS フック | 1 行につき 1 つの JSON オブジェクトです(`kind`(`start`・`fs.write`・`net`・`exec` など)、`op`、`target`、`pid`、`test`、`stack`、`params`(秘密情報を隠した引数)など)。 |
| `coverage/*.json` | サンドボックス内の V8 | 各 Node.js プロセスが出力した `NODE_V8_COVERAGE` です。 |
| `probe/` | `run` | 記録の自己点検の結果であり、その strace の記録、JS フックの記録、V8 の出力が含まれます(README の「記録の自己点検」を参照してください)。 |
| `exit-code` | `run` | テストコマンドの終了コードです。 |
| `run.json` | `run`(テスト実行後) | 実行時にしかわからない情報であり、実行した pawtrail、マシン環境、テストが実行したプログラムとその SHA-256 を記録します。 |
| `manifest.json` | `run`、`verify` | 結果が何から作られたかの SHA-256、結果のダイジェスト、実行をどこまで信頼できるかを記録します(`report.json` にも含まれます)。 |
| `tmpdir` | `run` | サンドボックスの `TMPDIR` があった場所(OS の一時ディレクトリ内)であり、`verify` が `{tmp}` を展開したり、次回の `run` が削除したりするために使います。 |
| `report.md`、`comment.md`、`report.html` | `run`、`verify` | `--lang` で指定された言語によるレポートです。 |
| `report.json` | `run`、`verify` | `snapshot`(比較対象とした `pawtrail.snap` のフィンガープリント)、`summary`、`findings`、`entries`(各項目が参照された回数付きのスナップショット)、`captures`、`coverage` を含みます。言語の設定にかかわらず識別子(ルール ID・設定名)と英語で書かれており、`review`・`accept`・`prune` がこれを読み込みます。 |

サンドボックス内で書き出される記録(`hook/`・`coverage/`)は監査対象のコードによって改変される可能性がありますが、`strace.log`・`exit-code`・`tmpdir` は改変できません。そのため判定は strace の記録に基づいて行い、フックの記録はスタックとテスト名を補うためだけに使います(README の「記録の保護」を参照してください)。

## `verify` の内部処理

1. 記録を読み込みます。プロセスごとの strace の操作(`strace`)、フックの記録(`read_hook_logs`)、カバレッジ(`coverage` の後に `classify`)の順です。
2. フックの各記録について、呼び出し元(`Who`)を特定します。パッケージ外の最も内側のフレームをその関数(`sites`)に対応付け、最も内側のフレームのパッケージを `via` とします。テストコードの場合はファイルで識別します。次に判定を行います。`ignore`、すでに判定済みの呼び出し内の接続(`fetch`)、先の書き込みに付随する操作(`rm -r`)、テストコードに対する `allow.tests` に該当するかを確認し、それ以外はスナップショットの項目で説明できるか、さもなければ新しい操作とします。さらに、その背後にある strace の記録上のシステムコールと照合します。この照合にはプロセスと宛先ごとのインデックスを使用するため、計算量は線形に保たれます。
3. フックの記録で説明されない strace の各操作について処理します。Rust プロセスではスタックから呼び出し元(`symbolize`)を特定し、フックのあるプロセスでは `<runtime>`(strace のみで検出)とし、フックのないプロセスではプロセスを起動した関数(起動時のフック記録または spawn のスタックから特定)または `<command>` とし、そのプログラムを `via` とします。その後、同様の判定を行います。
4. サンドボックスが拒否した試み(`EROFS`・`ENETUNREACH` など)、記録の欠損、テストコマンドの失敗、カバレッジの下限未達、書式不正の除外指定も検出結果になります。
5. どの操作も説明しなかった項目(使われなかった項目)と、テストされていない外部操作の呼び出し(その種類の項目を持たない関数内にある外部操作の呼び出しであり、カバレッジ上、未到達のもの、または到達したものの記録がないもの)は、報告のみの検出結果になります。
6. 並び替えと番号付けを行います。検出結果は `RULES` の順、次に発生箇所で並べ、新しい操作に番号を振った後、使われなかった項目に番号を振ります。キャプチャは失敗を先にし、次に許可した理由で並べます。新しい操作の項目では、対象を一般化します(`snapshot::generalize` にその実行での `mkdtemp` 呼び出しのプレフィックスを渡します)。

## 変更箇所の対応表

| 目的 | 変更箇所 |
|---|---|
| JavaScript で新しい外部操作の呼び出しを認識するには | `lint.rs`(静的な外部操作の呼び出し)、`assets/hook.mjs`(実行時の記録)、新しい種類に固有の strace との照合が必要な場合は `verify.rs` を変更します。 |
| Rust で新しい外部操作の呼び出しを認識するには | `lint_rs.rs` を変更します。 |
| 判定を追加するには | `verify.rs` の `RULES`(ID・英語・日本語)と同ファイル内の判定箇所、および日英両方の README の判定一覧表を変更します。 |
| 発生箇所における関数名の付け方を変更するには | `sites.rs`、および日英両方の `docs/snapshots.md` にある発生箇所の表を変更します。 |
| 項目の対象の生成方法を変更するには | `snapshot.rs` の `generalize`、および日英両方の `docs/snapshots.md` の「対象」の節を変更します。 |
| レポートの文言を追加・変更するには | `report.rs` の `Lang::pick`、および `assets/report/report.js` の `t(en, ja)` を変更します(常に両言語分を更新します)。 |
| サンドボックスを変更するには | `run.rs`(`sandbox_args`)、および日英両方の README の「仕組み」と「信頼境界」を変更します。 |

pawtrail 自身のコードにおける新しい外部操作は、pawtrail 自身の `pawtrail.snap` の新しい項目になります。それを承認(`pawtrail accept`)して変更とともに `pawtrail.snap` をコミットするまで、CI の自己監査(`pawtrail run .`)は失敗します。

## テスト

単体テストとエンドツーエンドテスト(README の「実装とテスト」)に加えて、`tests/properties.rs` のプロパティベーステストと `fuzz/` のファズターゲットがあります。前者は Node.js を模倣するヘルパーを Node.js 自身と比較し、ランダムな実行に対する `verify` の不変条件を検証します。後者は監査対象のコードやその作者が構成し得るあらゆる入力を対象とします。これらによって、他のテストでは見つからなかった不具合が発見されました。パターン途中の `**` がディレクトリを要求していたこと、`dirname` が連続するスラッシュで Node の挙動と異なっていたこと、詳細の異なる検出結果が統合されていたこと、UDP が記録されていなかったことです。

## pawtrail 自身のカバレッジ

- **Rust**: CI の `coverage` ジョブは、テストの実行中(サンドボックスのテストを含む)に cargo-llvm-cov で Rust コードを測定し、概要をジョブサマリーに出力し、下限(行 95%・関数 93%、下限設定時の実測値は 96.0% と 94.2%)を下回ると失敗します。ローカルでは `cargo llvm-cov --release` を実行します(`cargo install cargo-llvm-cov` と `rustup component add llvm-tools-preview` が必要です)。
- **Rust の分岐**: `branch-coverage` ジョブが nightly Rust 上で測定します(`cargo +nightly llvm-cov --branch`)が、参考情報としての位置付けです(直近の測定で 85.4%、76% 未満のファイルはありません)。`match` の腕ではなく `if`・`while`・`&&`・`||` の条件を計測しており、行や領域の計測方法も安定版のジョブとは異なります。
- **JS フック**: 自身のテスト(`tests/hook/hook.test.mjs`)が、その行の 99.2%、すべての関数、分岐の 78.9%(V8)をカバーしています。`coverage` ジョブは pawtrail 自身を用いてこれを算出し、ジョブサマリーに出力します。プロパティテスト `the_hook_masks_like_pawtrail` は、フックが `util::redact` とまったく同じように秘密情報を秘匿することを検証します。
- **自己監査のカバレッジ**(レポートと PR コメントに出力されるもの)は、`assets/` 内の JavaScript の V8 カバレッジのみです。pawtrail はまだ監査対象のツールの Rust カバレッジを測定しません。`assets/report/report.js` はブラウザ上で動作しテストでは実行されないため、この数値は低く出ますが、それは pawtrail のカバレッジではありません。
