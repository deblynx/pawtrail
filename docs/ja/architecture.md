# アーキテクチャ

[English](../architecture.md) | 日本語

コードの組み立てを、変更する人向けにまとめたものです。pawtrail が何をなぜするかは [design.md](design.md)、使い方は [README](../../README.ja.md) を参照してください。

## 全体

pawtrail は Rust の単一バイナリです(`src/main.rs` が `cli::run` を呼ぶ)。`lint`・`run`・`verify` の 3 つのコマンドは、1 本の流れをどこまで進めるかの違いです。`review`・`accept`・`prune`・`snapshot import` は、スナップショットと最後の verify の `report.json` を扱います。

```mermaid
flowchart LR
  subgraph lint["lint"]
    L1["lint.rs / lint_rs.rs<br/>sink"]
  end
  S["pawtrail.snap<br/>(accept、prune、snapshot import)"]
  subgraph run["run(lint のあと)"]
    R1["run.rs<br/>strace → bwrap → テスト"]
    H["assets/hook.mjs<br/>すべての Node.js プロセスの中"]
  end
  subgraph out["出力先(--out)"]
    O1["strace.log"]
    O2["hook/*.jsonl"]
    O3["coverage/*.json"]
    O4["exit-code, tmpdir"]
  end
  subgraph verify["verify(run のあと、または単独)"]
    V1["strace.rs, stack.rs, symbolize.rs<br/>記録を読む"]
    V2["coverage.rs, classify.rs<br/>カバレッジと分類"]
    V3["verify.rs、sites.rs、snapshot.rs<br/>判定と全キャプチャ"]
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

- `lint` はソースを読んで終わります。
- `run` は出力先を消し、strace の下でサンドボックスの中のテストを起動し、記録を書いてから `verify` に進みます。
- `verify` は前回の `run` の記録を読み直します。サンドボックスは使いません。`pawtrail.snap` や `pawtrail.json` を直して `verify` すると、テストを走らせ直さずに結果を確かめられます。
- `run --manifest` と `verify --manifest` は、続けて新しい `manifest.json` を与えられたものと比べます(`manifest::compare`)。記録が別の場所で取られた(`run.json` のルートが違う)か無いときの `verify --manifest` は、判定せずに入力だけを確かめます(docs/ja/provenance.md)。
- `accept` と `prune` は、最後の `report.json` の番号で `pawtrail.snap` を変え(その後でスナップショットが変わっていれば拒む。`report.json` が指紋を持つ)、続けて `verify` します。`review` は最後の `report.json` の違いを出します。`snapshot import` は `// pawtrail:` 注釈の理由を項目に移します(注釈から移るときに 1 回だけ)。

## モジュール

| モジュール | 役割 | 使うもの |
|---|---|---|
| `cli` | コマンドライン: オプション、手順の順番、レポートの書き出し、`review`・`accept`・`prune`・`snapshot import`、終了コード(0 成功、1 問題・失敗あり、2 エラー) | ほぼすべて |
| `config` | `pawtrail.json`: lint の対象、コマンド、`env`、`writable`、`vars`、`allow.tests`、`ignore`、`coverage`、`snapshot.generalize` | `patterns`、`snapshot` |
| `snapshot` | `pawtrail.snap`: 項目(site・kind・via・target・reason)、ファイルの読み書き、どの項目が操作を説明するか、宛先を項目のパターンに一般化すること | `patterns` |
| `manifest` | `manifest.json`: 入力・記録・テストが起動したプログラム(`run.json`)の SHA-256、実行のたびに変わらないものから作る結果のダイジェスト、実行をどこまで信じてよいか(`Trust`) | `snapshot`、`strace` |
| `sites` | ソースの行を囲む関数を、修飾した名前で(`file#Type::method`・`file#Class.method`・`file#outer/inner`・`<module>`)。oxc と syn で。項目のキー | `ast` |
| `patterns` | 宛先のパターン(`*`、`**`、`ホスト:ポート`、`unix:/パス`、`exec` のベース名)と変数(`{tmp}`、`{home}` など) | |
| `lint` | JavaScript と TypeScript の sink(と、スナップショット以前の `// pawtrail:` 注釈。`snapshot import` のために読む) | `ast`、`lint_rs` |
| `ast` | oxc で読んだ平らな構文木。TypeScript コンパイラの木の形に合わせる(最初の実装が使っていたもので、その結果が `tests/golden/`) | |
| `lint_rs` | 同じことを Rust で(`syn`): 標準ライブラリの外部操作、HTTP のクレート、抜け道、テストコードの判定 | |
| `run` | 出力先の準備(それ以外は消さない)、strace と bwrap のコマンドライン、フックの書き出し、テストの実行 | `config`、`strace` |
| `strace` | `strace -f -y -k` の出力を、プロセスごとの操作にする: スレッドをプロセスにまとめ、子を親に結び付け、名前空間をまたぐ PID を対応付け、スタックを取る | |
| `stack` | V8 のスタックトレースをフレームにし、自分のコード・依存(`node_modules/<pkg>`)・ランタイムを見分ける | |
| `symbolize` | strace `-k` のスタック(バイナリと位置)を、バイナリの行テーブル(DWARF、addr2line)でソースの行に戻し、自分のコード・クレート・標準ライブラリを見分ける | `strace` |
| `coverage` | V8 の出力(`NODE_V8_COVERAGE`)からの行・関数・分岐のカバレッジと、`// coverage: ignore` の除外 | |
| `classify` | 通らなかったコードと除外の分類(高・要確認・低)。コードの形だけで決める | `ast`、`coverage` |
| `verify` | 照合そのもの: フックの記録・strace の記録・スナップショット・ポリシーを合わせて、判定(`Finding`。新しい操作には番号と、足すことになる項目を付ける)と全キャプチャ(`Capture`)にする。判定の一覧(`RULES`) | 上のほとんど |
| `report` | `report.md`、`comment.md`、`report.html` のデータと画面 | `verify`、`coverage`、`classify` |
| `lang` | レポートと出力の言語(英語、`--lang ja` で日本語) | |
| `util` | レポートを最初に書いた Node.js の関数と同じ動きをする補助(パス、数の書式、文字列の比較)と、引数の秘密の伏せ字(`redact`) | |

`assets/` の 2 つは、`include_str!` でバイナリに埋め込みます。

- `assets/hook.mjs`: 記録フック。監査する Node.js プロセスの中で動く(`NODE_OPTIONS=--import=…`)ので素の JavaScript です。外部操作をする関数を包み、操作ごとに JSON を 1 行書き、子プロセスにはテスト名を `PAWTRAIL_TEST` で渡します。
- `assets/report/report.js` と `report.css`: `report.html` の画面。ページに埋め込んだ JSON から、`textContent` だけで組み立てます(データには他人の書いたパス・テスト名・ソースが入るため)。ネットワークは使いません。

## 出力先

`--out`(既定は `<dir>/.pawtrail/`)。記録は `run` が書き、レポートは `run` と `verify` が書きます(`--report` があればそちらに)。

| ファイル | 書くもの | 中身 |
|---|---|---|
| `.pawtrail-out` | `run` | 次の `run` がこのディレクトリを消してよいことを示す印 |
| `strace.log` | strace(サンドボックスの外) | 記録したすべての syscall。`-y`(ファイル記述子のパス)と、Rust のツールでは `-k`(スタック)付き |
| `hook/hook-<pid>-<n>.jsonl` | JS フック(サンドボックスの中) | 1 行 1 件の JSON: `kind`(`start`・`fs.write`・`net`・`exec` など)、`op`、`target`、`pid`、`test`、`stack`、`params`(秘密を伏せた引数)など |
| `coverage/*.json` | V8(サンドボックスの中) | すべての Node.js プロセスの `NODE_V8_COVERAGE` の出力 |
| `probe/` | `run` | 記録の自己点検: その strace の記録、JS フックと V8 の記録(README の「記録の自己点検」を参照) |
| `exit-code` | `run` | テストのコマンドの終了コード |
| `run.json` | `run`(テストの直後) | 実行だけが知ること: 実行した pawtrail、マシン、テストが起動したプログラムとその SHA-256 |
| `manifest.json` | `run`、`verify` | 結果が何から作られたか(SHA-256)、結果のダイジェスト、実行をどこまで信じてよいか(`report.json` にも入る) |
| `tmpdir` | `run` | サンドボックスの `TMPDIR` の場所(OS の一時ディレクトリの中)。`verify` が `{tmp}` を展開し、次の `run` が消すために使う |
| `report.md`、`comment.md`、`report.html` | `run`、`verify` | レポート。`--lang` の言語で書く |
| `report.json` | `run`、`verify` | `snapshot`(比べた `pawtrail.snap` の指紋)、`summary`、`findings`、`entries`(スナップショットと、各項目が現れた回数)、`captures`、`coverage`。言語にかかわらず、識別子(判定の ID、設定名)と英語。`review`・`accept`・`prune` が読む |

サンドボックスの中で書く記録(`hook/`、`coverage/`)は、監査するコードが書き換えられます。`strace.log`・`exit-code`・`tmpdir` は書き換えられません。そのため判定の根拠は strace の記録で、フックの記録はスタックとテスト名を足すものです(README の「仕組み」の「記録の保護」を参照)。

## `verify` の中

1. 記録を読む: strace の操作をプロセスごとに(`strace`)、フックの記録(`read_hook_logs`)、カバレッジ(`coverage`、続けて `classify`)。
2. フックの記録ごとに: 誰がしたか(`Who`): パッケージの外の一番内側のフレームを、それを囲む関数に対応づけ(`sites`)、一番内側のフレームのパッケージを `via` にする。テストのコードはファイルで。続けて判定する: `ignore`、判定済みの呼び出しの中の接続(`fetch`)、前の書き込みの続き(`rm -r`)、テストのコードなら `allow.tests`、それ以外はスナップショットの説明する項目か、新しい操作。strace の記録のうち裏にある syscall と対応付ける。対応付けはプロセスと宛先の索引で引くので、件数に比例する時間で済む。
3. フックの記録で説明できない strace の操作ごとに: Rust のプロセスならスタックで誰がしたかを決める(`symbolize`)。フックのあるプロセスなら `<runtime>`(strace にだけ出た)。フックの無いプロセスなら、そのプロセスを起動した関数(フックの起動の記録か、起動のスタックから)、または `<command>` で、`via` はそのプログラム。続けて同じ判定。
4. サンドボックスが拒否した試み(`EROFS`・`ENETUNREACH` など)、記録の欠落、テストのコマンドの失敗、カバレッジの下限、除外の書き方の誤りも判定にする。
5. 何も説明しなかった項目と、その種類の項目の無い関数の sink(カバレッジで: 一度も通らなかったか、通ったのに記録が無いか)は、報告のみの判定にする。
6. 並べる: 判定は `RULES` の順、続けて site の順。新しい操作、続けて現れなかった項目に番号を付ける。全キャプチャは失敗を先に、続けて許した根拠の順。新しい操作の項目は、宛先を一般化する(`snapshot::generalize`。実行の `mkdtemp` の接頭辞を使う)。

## どこを変えるか

| したいこと | 変えるところ |
|---|---|
| JavaScript の新しい sink を見分ける | `lint.rs`(静的な sink)、`assets/hook.mjs`(実行時の記録)。新しい種類で strace との対応の仕方が違うなら `verify.rs` も |
| Rust の新しい sink を見分ける | `lint_rs.rs` |
| 判定を足す | `verify.rs` の `RULES`(ID・英語・日本語)、`verify.rs` の中で判定するところ、両方の README の判定の表 |
| site の関数の名付け方を変える | `sites.rs` と、`docs/snapshots.md` の site の表(両方の言語) |
| 項目の対象の作り方を変える | `snapshot.rs` の `generalize` と、`docs/snapshots.md` の「対象」(両方の言語) |
| レポートの文言を足す・変える | `report.rs` は `Lang::pick`、`assets/report/report.js` は `t(en, ja)`。必ず両方の言語で |
| サンドボックスを変える | `run.rs`(`sandbox_args`)、両方の README の「仕組み」と「信頼の境界」 |

pawtrail 自身のコードの新しい外部操作は、pawtrail 自身の `pawtrail.snap` の新しい項目です。CI の自己監査(`pawtrail run .`)は、それが承認され(`pawtrail accept`)、`pawtrail.snap` が変更と一緒にコミットされるまで失敗します。

## テスト

単体テストと端から端までのテスト(README の「実装とテスト」)のほかに、`tests/properties.rs` の性質ベースのテスト(Node.js をまねた補助関数を Node.js そのものと突き合わせ、乱数で作った実行で `verify` の不変条件を確かめる)と、`fuzz/` のファジング(監査するコードやその作者が形を変えられる入力すべて)があります。これらは、ほかのテストで見つからなかった不具合を見つけました: パターンの途中の `**` がディレクトリを 1 つ要求していた、二重のスラッシュで `dirname` が Node と違った、詳細の違う判定がまとめられていた、UDP を記録していなかった。

## pawtrail 自身のカバレッジ

- **Rust**: CI の `coverage` ジョブが、テスト(サンドボックスを使うものを含む)を走らせながら cargo-llvm-cov で Rust のコードのカバレッジを測り、ジョブの Summary に出し、下限(行 95%、関数 93%。設けたときは 96.0% と 94.2%)を下回ると失敗にします。手元では `cargo llvm-cov --release`(`cargo install cargo-llvm-cov` と `rustup component add llvm-tools-preview` が要る)。
- **Rust の分岐**: `branch-coverage` ジョブが nightly の Rust(`cargo +nightly llvm-cov --branch`)で、参考値として測ります(最後に測ったときは 85.4%。76% を下回るファイルは無い)。数えるのは `if`・`while`・`&&`・`||` の条件で、`match` の腕は数えません。行とリージョンの数え方は安定版のジョブと違います。
- **JS フック**: フック自身のテスト(`tests/hook/hook.test.mjs`)で、行の 99.2%、関数のすべて、分岐の 78.9%(V8)を通ります。CI の `coverage` ジョブが pawtrail 自身で計算し、ジョブの Summary に出します。性質のテスト `the_hook_masks_like_pawtrail` が、フックの伏せ字が `util::redact` と同じになることを確かめます。
- **自己監査のカバレッジ**(そのレポートと PR コメントに出るもの)は、`assets/` の JavaScript の V8 カバレッジだけです。pawtrail は、監査するツールの Rust のカバレッジをまだ測りません。`assets/report/report.js` はブラウザで動き、テストでは実行されないので、この数字は低く出ます。pawtrail のカバレッジではありません。
