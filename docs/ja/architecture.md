# アーキテクチャ

[English](../architecture.md) | 日本語

コードを変更する人向けに、コードの構成を説明します。pawtrail が何をするのか、なぜそうするのかについては [design.md](design.md) を、使い方については [README](../../README.ja.md) をご覧ください。

## 全体像

pawtrail は 1 つの Rust バイナリです(`src/main.rs` が `cli::run` を呼び出します)。`lint`・`run`・`verify` の各コマンドは 1 つのパイプラインを 3 通りの長さで実行するもので、`review`・`accept`・`prune`・`snapshot import` はスナップショットと直前の verify の `report.json` に対して動作します。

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
- `run` は出力ディレクトリを削除し、strace 配下のサンドボックス内でテストを開始し、記録を書き出して `verify` へ進みます。
- `verify` は過去の `run` の記録を再読み込みします。その処理にはサンドボックスは不要です。`pawtrail.snap` や `pawtrail.json` を変更して `verify` を実行すると、テストを再実行せずに変更の影響を確認できます。
- `run --manifest` と `verify --manifest` はさらに、新しい `manifest.json` を指定されたものと比較します(`manifest::compare`)。別の場所で作成された記録(`run.json` のルートが異なる場合)または記録なしでの `verify --manifest` は、判定を行わず入力のみを検証します(docs/provenance.md)。
- `accept` と `prune` は直前の `report.json` の番号に基づいて `pawtrail.snap` を変更し(それ以降にスナップショットが変更されていた場合は拒否されます。`report.json` がそのフィンガープリントを保持しているためです)、その後 `verify` へ進みます。`review` は直前の `report.json` の差異を出力します。`snapshot import` は `// pawtrail:` 注釈の理由を各項目へ引き継ぎます(注釈から移行する際に一度だけ使用します)。

## モジュール

| モジュール | 役割 | 使用するモジュール |
|---|---|---|
| `cli` | コマンドラインを処理します。オプション、手順の順序、レポートの書き出し、`review`・`accept`・`prune`・`snapshot import`、終了コード(0 は合格、1 は問題または失敗、2 はエラー)を担います。 | ほぼすべて |
| `config` | `pawtrail.json` を扱います。lint の対象、コマンド、`env`・`writable`・`vars`・`allow.tests`・`ignore`・`coverage`・`snapshot.generalize` を読み込みます。 | `patterns`・`snapshot` |
| `snapshot` | `pawtrail.snap` を扱います。項目(発生箇所・種類・経由・対象・理由)、ファイルの読み書き、どの項目が操作を説明するかの判定、宛先を項目のパターンへ一般化する処理を担います。 | `patterns` |
| `manifest` | `manifest.json` を扱います。入力・記録・テストが実行したプログラム(`run.json`)の SHA-256、実行ごとに変わらない要素による結果のダイジェスト、実行をどこまで信頼できるか(`Trust`)を算出します。 | `snapshot`・`strace` |
| `sites` | oxc と syn を用いて、ソース行が属する関数を修飾名(`file#Type::method`・`file#Class.method`・`file#outer/inner`・`<module>`)で特定します。これが項目のキーになります。 | `ast` |
| `patterns` | 対象パターン(`*`・`**`・`host:port`・`unix:/path`・`exec` 用のベース名)と変数(`{tmp}`・`{home}` など)を扱います。 | |
| `lint` | JavaScript と TypeScript の外部操作の呼び出しを検出します(`snapshot import` 用に読み取る、スナップショット導入前の `// pawtrail:` 注釈も対象です)。 | `ast`・`lint_rs` |
| `ast` | TypeScript コンパイラと同じ形状のフラットな構文木を oxc から構築します(最初の実装で使用しており、その結果が `tests/golden/` です)。 | |
| `lint_rs` | `syn` を用いて Rust 向けに同様の処理を行います。標準ライブラリの外部操作、HTTP クレート、抜け道、テストコードとみなす範囲を検出します。 | |
| `run` | 出力ディレクトリを準備し(それ以外の削除は拒否します)、strace と bwrap のコマンドラインを組み立て、フックを書き出してテストを実行します。 | `config`・`strace` |
| `strace` | `strace -f -y -k` の出力をプロセスごとの操作に解析します。スレッドのプロセスへの統合、子プロセスの親への紐付け、名前空間をまたいだ PID、スタックを扱います。 | |
| `stack` | V8 のスタックトレースをフレームに解析し、自身のコード・依存パッケージ(`node_modules/<pkg>`)・ランタイムを区別します。 | |
| `symbolize` | バイナリの行テーブル(DWARF・addr2line)を用いて、strace `-k` のスタック(バイナリとオフセット)をソース行に対応付け、自身のコード・クレート・標準ライブラリを区別します。 | `strace` |
| `coverage` | V8 の出力(`NODE_V8_COVERAGE`)から行・関数・分岐のカバレッジを集計し、`// coverage: ignore` による除外を扱います。 | |
| `classify` | コードの形状に基づき、一度も実行されなかったコードと除外箇所を分類(high / check / low)します。 | `ast`・`coverage` |
| `verify` | 検証の本体です。フックの記録・strace の記録・スナップショット・ポリシーを結合して、所見(`Finding`、追加される項目とともに番号付けされた新しい操作)と捕捉されたすべての操作の一覧(`Capture`)を生成し、ルール(`RULES`)を定義します。 | 上記のほとんど |
| `report` | `report.md`・`comment.md`、および `report.html` のデータとページを生成します。 | `verify`・`coverage`・`classify` |
| `lang` | レポートと出力の言語を管理します(英語、または `--lang ja` による日本語)。 | |
| `util` | レポートを最初に記述した Node.js の関数と同じ振る舞いをするヘルパー(パス・数値書式・文字列比較)と、引数内の機密情報の秘匿(`redact`)を提供します。 | |

`assets/` 内の 2 つのファイルは `include_str!` でバイナリに埋め込まれています。

- `assets/hook.mjs`: 記録用フックです。監査対象の Node.js プロセス内で実行される(`NODE_OPTIONS=--import=…`)ため、素の JavaScript で書かれています。外部操作を行う関数をラップし、操作ごとに 1 行の JSON を書き出し、テスト名を `PAWTRAIL_TEST` で子プロセスに引き継ぎます。
- `assets/report/report.js` と `report.css`: `report.html` のページを構成します。ページ内に埋め込まれた JSON から `textContent` のみを用いてすべてを構築し(データには他者が書いたパス・テスト名・ソースコードが含まれるためです)、ネットワークは使用しません。

## 出力ディレクトリ

`--out` で指定し、デフォルトは `<dir>/.pawtrail/` です。`run` が記録を書き出し、`run` と `verify` がレポートを書き出します(`--report` を指定した場合は別の場所に出力します)。

| ファイル | 書き出し元 | 内容 |
|---|---|---|
| `.pawtrail-out` | `run` | 次回の `run` でこのディレクトリを削除できるようにするための目印です。 |
| `strace.log` | サンドボックス外の strace | `-y`(ファイル記述子のパス)付き、また Rust ツールでは `-k`(スタック)付きで記録されたすべてのシステムコールです。 |
| `hook/hook-<pid>-<n>.jsonl` | サンドボックス内の JS フック | 1 行につき 1 つの JSON オブジェクトで、`kind`(`start`・`fs.write`・`net`・`exec` など)・`op`・`target`・`pid`・`test`・`stack`・`params`(機密情報を秘匿した引数)などが含まれます。 |
| `coverage/*.json` | サンドボックス内の V8 | すべての Node.js プロセスによる `NODE_V8_COVERAGE` の出力です。 |
| `probe/` | `run` | 記録の自己点検の結果で、その strace 記録・JS フックの記録・V8 の出力が含まれます(README の「記録の自己点検」を参照してください)。 |
| `exit-code` | `run` | テストコマンドの終了コードです。 |
| `run.json` | テスト後の `run` | 実行時しか分からない情報で、実行した pawtrail・マシン環境・テストが実行したプログラムとその SHA-256 が含まれます。 |
| `manifest.json` | `run`・`verify` | 結果の生成元を SHA-256 で示したもの、結果のダイジェスト、実行をどこまで信頼できるかが含まれます(`report.json` にも含まれます)。 |
| `tmpdir` | `run` | サンドボックスの `TMPDIR` が置かれた場所(OS の一時ディレクトリ内)で、`verify` が `{tmp}` を展開したり、次回の `run` が削除したりするために使います。 |
| `report.md`・`comment.md`・`report.html` | `run`・`verify` | `--lang` で指定された言語のレポートです。 |
| `report.json` | `run`・`verify` | `snapshot`(比較対象の `pawtrail.snap` のフィンガープリント)・`summary`・`findings`・`entries`(スナップショットと各項目の出現回数)・`captures`・`coverage` を含みます。言語設定にかかわらず識別子(ルール ID・設定)と英語で書かれ、`review`・`accept`・`prune` がこれを読み込みます。 |

サンドボックス内で書き込まれる記録(`hook/`・`coverage/`)は監査対象のコードによって改変される可能性がありますが、`strace.log`・`exit-code`・`tmpdir` は改変できません。そのため判定は strace の記録に基づいて行われ、フックの記録はスタックとテスト名を補うためだけに使われます(README の「記録の保護」を参照してください)。

## `verify` の内部処理

1. 記録を読み込みます。プロセスごとの strace の操作(`strace`)、フックの記録(`read_hook_logs`)、カバレッジ(`coverage`、続いて `classify`)を読み込みます。
2. フックの各記録について、呼び出し元(`Who`)を特定します。パッケージ外の最も内側のフレームを関数に対応付け(`sites`)、最も内側のフレームのパッケージを `via` とします(テストコードはファイルで判定します)。次に判定を行います。`ignore`、すでに判定済みの呼び出し内の接続(`fetch`)、先の書き込みに付随する操作(`rm -r`)、テストコードに対する `allow.tests`、それ以外はそれを説明するスナップショットの項目、または新しい操作のいずれかに分類し、strace の記録上の背後にあるシステムコールと照合します。照合にはプロセスと宛先ごとのインデックスを使用するため、計算量は線形に保たれます。
3. フックの記録で説明されない strace の各操作について、Rust プロセスではスタックから呼び出し元を特定し(`symbolize`)、フックのあるプロセスでは `<runtime>`(strace でのみ観測)、フックのないプロセスではプロセスを起動した関数(起動時のフック記録または spawn のスタックから取得)または `<command>` とし、プログラムを `via` とします。その後、同様に判定します。
4. サンドボックスが拒否した試み(`EROFS`・`ENETUNREACH` など)、記録の欠損、テストコマンドの失敗、カバレッジ下限、不正な形式の除外も所見になります。
5. 何も説明しなかった項目(使われなかった項目)と、テストされていない外部操作の呼び出し(その種類の項目を持たない関数内の外部操作の呼び出しで、カバレッジにより未到達、または到達したものの記録がないもの)は、報告のみの所見になります。
6. 並べ替えを行います。所見は `RULES` の順、次に発生箇所で並べ替え、新しい操作、続いて使われなかった項目に番号を振ります。捕捉した操作は失敗のもの、続いて許可理由の順に並べ替えます。新しい操作の項目では、対象を一般化します(`snapshot::generalize`、実行時の `mkdtemp` 呼び出しのプレフィックスを使用します)。

## 変更箇所の案内

| 目的 | 変更箇所 |
|---|---|
| JavaScript で新しい外部操作の呼び出しを認識する | `lint.rs`(静的な外部操作の呼び出し)、`assets/hook.mjs`(実行時の記録)、および新しい種類で strace との独自の照合が必要な場合は `verify.rs` を変更します。 |
| Rust で新しい外部操作の呼び出しを認識する | `lint_rs.rs` を変更します。 |
| 判定を追加する | `verify.rs` の `RULES`(ID・英語・日本語)、`verify.rs` 内の判定箇所、および両方の README の判定表を変更します。 |
| 発生箇所における関数名の付け方を変更する | `sites.rs` と、`docs/snapshots.md`(両方の言語)の発生箇所の表を変更します。 |
| 項目の対象の作り方を変更する | `snapshot.rs` の `generalize` と、`docs/snapshots.md`(両方の言語)の「対象」を変更します。 |
| レポートの文言を追加または変更する | `report.rs` の `Lang::pick` と `assets/report/report.js` の `t(en, ja)` を変更します(常に両方の言語に対応させます)。 |
| サンドボックスを変更する | `run.rs`(`sandbox_args`)と、両方の README の「仕組み」および「信頼境界」を変更します。 |

pawtrail 自身のコードにおける新しい外部操作は、pawtrail 自身の `pawtrail.snap` の新しい項目になります。それを承認(`pawtrail accept`)して変更とともに `pawtrail.snap` をコミットするまで、CI の自己監査(`pawtrail run .`)は失敗します。

## テスト

単体テストやエンドツーエンドテスト(README の「実装とテスト」)に加えて、`tests/properties.rs` のプロパティベーステストと、`fuzz/` のファズターゲットがあります。前者は Node.js を模倣したヘルパーを Node.js 自身と比較し、ランダムな実行で `verify` の不変条件を検証するもので、後者は監査対象のコードやその作者が構成し得るあらゆる入力を対象としています。これらによって他のテストでは見つからなかったバグが発見されました。パターンの途中の `**` がディレクトリを必須としていたこと、`dirname` の挙動が連続したスラッシュに対して Node と異なっていたこと、詳細が異なる所見が統合されてしまっていたこと、そして UDP が記録されていなかったことです。

## pawtrail 自身のカバレッジ

- **Rust**: CI の `coverage` ジョブは、テストの実行中(サンドボックスのテストを含む)に cargo-llvm-cov で Rust コードを測定し、サマリーをジョブサマリーに出力します。下限(行 95%、関数 93%。下限設定時点では 96.0% と 94.2% でした)を下回ると失敗します。ローカルでは `cargo llvm-cov --release` で測定できます(`cargo install cargo-llvm-cov` と `rustup component add llvm-tools-preview` が必要です)。
- **Rust の分岐**: `branch-coverage` ジョブは nightly Rust(`cargo +nightly llvm-cov --branch`)で参考情報として測定します(直近の測定で 85.4%、76% 未満のファイルはありません)。`if`・`while`・`&&`・`||` の条件を数えており、`match` アームは対象外です。行とリージョンの数え方も安定版のジョブとは異なります。
- **JS フック**: 自身のテスト(`tests/hook/hook.test.mjs`)によって、行の 99.2%、すべての関数、分岐の 78.9%(V8)がカバーされています。`coverage` ジョブは pawtrail 自身を用いてこれを計算し、ジョブサマリーに出力します。プロパティテスト `the_hook_masks_like_pawtrail` は、フックが `util::redact` とまったく同じように機密情報を秘匿することを検証しています。
- **自己監査のカバレッジ**(レポートと PR コメントに記載されるもの)は、`assets/` 内の JavaScript のみの V8 カバレッジです。pawtrail は監査対象のツールの Rust カバレッジをまだ測定していません。`assets/report/report.js` はブラウザ上で動作し、テストでは一度も実行されないため、この数値は低いままになりますが、これは pawtrail 自体のカバレッジではありません。
