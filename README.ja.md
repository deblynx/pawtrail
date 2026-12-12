# pawtrail

[English](README.md) | 日本語

pawtrail は、Linux 上のサンドボックス内で Node.js または Rust のツールのテストを実行し、観測されたファイル書き込み・ネットワーク接続・起動されたプロセスを記録して、そのツールとともにコミットされた承認済みのツールの動作スナップショット `pawtrail.snap`(どの関数が、どの対象に対して、どの操作を行うか)と照合します。差分はレビューのために表示され、コマンドライン上で承認できるため、意図しない外部操作をコードレビューで発見できます。ツールのコードを変更する必要はありません。

pawtrail が把握できるのはテストによってツールが実行した操作だけであり、ファイルの読み込みは記録しません。また、2 種類の記録の突合には一部近似が含まれ、信頼できないコードを実行するためのサンドボックスではありません([制限事項](#制限事項)、[信頼境界](#信頼境界))。

```console
$ pawtrail run tests/fixtures/good --lang ja
lint: 1 file(s), 1 external operation call(s), 0 problem(s)
  (テストの出力)
# pawtrail の結果

**失敗はありません**

- 記録: JS フック 2 件、strace 3 件(プロセス 2、うち JS フックあり 1)
- スナップショット: 項目 2 件、うちこの実行で使われたもの 2 件。外部操作の呼び出し 1 か所
- 行カバレッジ(全プロセス): 100.0%(4 / 4 行)
- 関数: 100.0%(1 / 1)、分岐: -(0 / 0)
```

テストによってスナップショットで説明されない操作が実行されると、すべてのテストが成功していても、pawtrail はそれを番号付きの新しい操作として、発生元の関数と行番号・それを説明できる項目・宛先・テスト名とともに報告し、終了コード 1 で終了します。

```
$ pawtrail run tests/fixtures/bad --lang ja
新しい操作(失敗: pawtrail.snap のどの項目でも説明されない): 3 件

| # | 場所 | 種類 | 経由 | 項目の対象 | 宛先(例) | テスト(例) | 回数 |
| 1 | `src/app.mts#save` (src/app.mts:6) | fs.write |  | `{tmp}/bad-*/a.txt` | {tmp}/bad-577b2y/a.txt | saves into a temporary directory | 1 |
| 2 | `src/app.mts#sneaky` (src/app.mts:11) | fs.write |  | `{home}/.pawtrail-fixture-leak` | {home}/.pawtrail-fixture-leak | does something sneaky | 1 |
| 3 | `src/app.mts#sneaky` (src/app.mts:14) | net |  | `192.0.2.1:80` | 192.0.2.1:80 | does something sneaky | 1 |

使われなかった項目(報告のみ: テストがそこを通らなかったか、ツールがもうその操作をしなくなった): 1 件

| # | 場所 | 種類 | 経由 | 対象 | 理由 |
| 4 | `src/app.mts#save` | fs.write |  | `{out}/only-here/**` | writes the output file |

| 判定 | 種類 | 操作 | 宛先 | 発生箇所 | 経由 | プロセス | テスト | 回数 |
| サンドボックスが拒否した試み (EROFS) | fs.write | openat | {home}/.pawtrail-fixture-leak | src/app.mts#sneaky |  | node test/check.mts | does something sneaky | 1 |
| サンドボックスが拒否した試み (ENETUNREACH) | net | connect | 192.0.2.1:80 | src/app.mts#sneaky |  | node test/check.mts | does something sneaky | 1 |
```

`pawtrail review` は同じ内容をターミナル上で関数ごとにまとめて一覧表示します。1 番目が意図した操作であれば、`pawtrail accept 1 --reason "…"` によってスナップショットに追加できます。

レポートおよびこの出力は既定では英語ですが、`--lang ja` を指定すると日本語になります。

これらの出力は `tests/fixtures/` にある例から生成されたものです([docs/ja/reference.md](docs/ja/reference.md#フィクスチャ))。

## インストール

必要な環境は次のとおりです。

- Linux、およびビルド用の Rust 1.97 以降。Node.js ツールを監査する場合は、そのツールの Node.js(記録用フックは `--import` で読み込まれる素の JavaScript です)。
- `bwrap`(ユーザー名前空間が利用可能な bubblewrap)および `strace`。Debian または Ubuntu では `sudo apt-get install bubblewrap strace` でインストールできます。

Ubuntu 24.04 では AppArmor によって非特権ユーザー名前空間が制限されているため、そのままでは bwrap が動作しません。`sudo sysctl -w kernel.apparmor_restrict_unprivileged_userns=0` でこの制限を解除できますが、**マシン全体**に影響します。つまり他のすべてのプログラムも再びユーザー名前空間を使えるようになり、カーネルのバグを悪用された場合の影響範囲が広がります(この設定は再起動すると元に戻ります)。日常的に使うマシンでは、`bwrap` のみを許可する AppArmor プロファイルを使うようにしてください。CI ランナーのような使い捨てのマシンであれば、制限を解除しても問題ありません。

リリース版はまだないため、ソースからビルドしてください。

```bash
cargo install --git https://github.com/deblynx/pawtrail.git --locked pawtrail   # ~/.cargo/bin/pawtrail
```

クローンしたリポジトリで `cargo build --release` を実行すると、記録用フックとレポートページが埋め込まれた単一バイナリ `target/release/pawtrail` が生成されます。

## はじめに

1. ツールの隣に `pawtrail.json` を作成し、ソース・テストコード・テストコマンドを指定します([設定](docs/ja/reference.md#pawtrailjson))。

   ```json
   { "sources": ["src"], "tests": ["test"], "command": ["node", "--test"] }
   ```

2. `pawtrail run` でサンドボックス内のテストを実行します。初回はすべての操作が新しい操作になります。
3. `pawtrail accept --all` でそれらを `pawtrail.snap` に書き込みます。差分を読むように内容を確認し、広すぎる対象を絞り込み、各項目に理由を記載してコミットします。
4. CI では、スナップショットで説明されない操作があると `pawtrail run` が失敗します。新しい操作はコードを修正するか、`pawtrail accept <n> --reason …` で承認します。承認すると、PR の差分に追加された項目が表示されます。

## コマンド

| コマンド | 内容 |
|---|---|
| `lint [dir] [--json]` | ソース内の外部操作の呼び出しを一覧表示します。サンドボックスは使いません。 |
| `run [dir]` | `lint` を実行したあと、サンドボックス内でテストを実行して記録し、記録をスナップショットと照合します。 |
| `verify [dir]` | 前回の `run` の記録を再検証します(スナップショットや設定の変更後など)。実行時に残されたものではない記録は破損と判定され、失敗になります。 |
| `review [dir]` | 前回の `verify` で見つかった差分を、番号付き・関数(シグネチャ付き)ごとにまとめて、宛先・テスト・行番号とともに一覧表示します。 |
| `accept <n>… [dir] [--as <pattern>] [--reason <text>]` | 指定した番号の新しい操作を `pawtrail.snap` に追加し、再検証します。`--as` は項目により広い対象パターンを指定し(観測されたすべての宛先に一致する必要があります)、`--reason` は理由を指定します。`--all` ですべての新しい操作を承認します。 |
| `prune <n>… [dir]` | 指定した番号の使われなかった項目を `pawtrail.snap` から削除し、再検証します。`--all` ですべて削除します。 |

- `dir` は `pawtrail.json` があるディレクトリです(既定はカレントディレクトリ)。
- `--out <dir>`: 記録とレポートの出力先です(既定は `<dir>/.pawtrail/`)。`--report <dir>`: レポートのみの出力先です。
- `run` および `verify` に `--manifest <file>` を指定すると、その `manifest.json` と結果を比較します([docs/ja/provenance.md](docs/ja/provenance.md))。
- `--lang <en|ja>`(または `PAWTRAIL_LANG=ja`): レポートおよびターミナル出力の言語です。
- `pawtrail --version` はバージョンを表示します。
- 終了コード: 0 は失敗なし、1 は失敗あり、2 はエラーです。`--manifest` を指定した場合、元の結果にかかわらず、結果が再現されれば 0、再現されなければ 1 になります。失敗のある結果が再現された場合も 0 で終了するため、結果自体も確認してください。

番号は前回の `verify` に基づいており、ターミナル・`report.html`・PR コメントの間で共通です。その `verify` 以降に `pawtrail.snap` が変更されていると、`accept`・`prune`・`review` は番号の指定を受け付けません。また、`accept` と `prune` は実行時の記録が欠けずに揃っている場合にのみ `pawtrail.snap` を変更します。

## スナップショット

`pawtrail.json` の隣にある `pawtrail.snap` はツールの動作を記述するファイルです。1 行につき 1 項目を JSON 形式でソートして記録するため、変更は差分上の行の追加または削除として表れます。

```
{"pawtrail-snapshot":1}
{"site":"<command>","kind":"exec","via":"node","target":"{node}","reason":"node --test runs the test file in a process of its own"}
{"site":"src/app.mts#save","kind":"fs.write","target":"{out}/**","reason":"writes the output file"}
```

ある操作は、同じ関数(`site`)・種類・`via`(経由したパッケージやプログラム)を持ち、対象パターンが一致する項目によって説明されます。キーとなるのは行番号ではなく関数であるため、関数内部を編集してもスナップショットは変わりません。テストコードはこのファイルには含まれません(テストの操作は `pawtrail.json` の `allow.tests` によって判定されます)。フィールド・パターン・宛先の一般化方法については [docs/ja/snapshots.md](docs/ja/snapshots.md) を参照してください。

## 結果のレビュー

`run` と `verify` は、`report.html`・`report.md`・`report.json`・`comment.md`(PR 用)・`manifest.json`(結果の生成元となった入力の SHA-256 と実行の信頼度)を出力します。各ファイルの内容については [docs/ja/reference.md](docs/ja/reference.md#レポート) を参照してください。

次の順序でレビューしてください。

1. **PR の差分に含まれる `pawtrail.snap` と `pawtrail.json`。** `pawtrail.snap` に追加された行は新たに外部操作を行うようになった関数を、削除された行は行わなくなった関数を示します。新しい項目については、それが本当に必要か、対象が十分に狭いか、理由が妥当かを確認してください。
2. **差分およびその他の失敗。** 新しい操作については、コードを修正するか、意図したものであれば承認(`pawtrail accept <n> --reason …`)します。承認により項目が追加され、手順 1 のレビュー対象になります。使われなかった項目は、テストが到達していないか、コードがその操作を行わなくなっています(`pawtrail prune <n>`)。
3. **すべての記録の一覧にある「ツール」。** 実際に起きた操作と、それが許可された理由が並んで表示されます。広いパターン(`*` や `**`)によって通過した行に注意してください。
4. **テストされていない外部操作の呼び出しとカバレッジ。** 到達しなかった呼び出しと、その手前にある未実行の行を確認し、テストを追加すべきか判断してください。

## 信頼境界

pawtrail は、**あなた自身**のツールのコードが意図しない外部操作を行わないことを確認するためのツールです。信頼できないコード(マルウェアの可能性があるコード)を安全に実行するための隔離環境ではありません。

- テストが依存するツールチェイン・パッケージ・設定を読み取れるよう、テストはホームディレクトリを含むファイルシステム全体を読み取ることができます(書き込みが許可されるのは一時ディレクトリと `pawtrail.json` で許可された場所だけです: [動作の仕組み](docs/ja/reference.md#仕組み))。
- テストは pawtrail を起動したプロセスの環境変数を引き継ぎます。
- そのため、秘密情報(クラウドの認証情報・SSH 鍵・トークンなど)を保持するマシン上で、信頼できないコードの監査に使用しないでください。CI では監査ジョブに秘密情報を渡さないでください。
- サンドボックスは、許可された場所以外への書き込みと、ループバック以外へのネットワーク接続を阻止します。しかし、秘密情報の持ち出しを防ぐことは保証していません。テストが読み取った内容は、標準出力や標準エラー出力(CI のログに残ります)、許可された場所(一時ディレクトリ・`writable`・カバレッジ・JS フックの記録)、またはループバック上のサーバーへ出力・送信できます。

脆弱性の報告については [SECURITY.md](SECURITY.md) を参照してください。

## 制限事項

- 記録されるのはテストが到達した処理のみです。使われなかった項目とテストされていない外部操作の呼び出しが、その網羅漏れを示します。
- lint は型情報を使わず 1 ファイルずつ読み取ります。引数として渡されたモジュールや `globalThis[a computed name]` などは lint では検出できませんが、実行時の記録がそれを補います。
- JS フックは回避される可能性があります。strace との突合によって「strace のみで観測」として検出されます。
- strace とフックの突合は近似的です。ホスト名と IP アドレスはポート番号で、`rm -r` と `mkdtemp` の子項目はパスの接頭辞で照合されます。
- サンドボックスはプロセス単位で動作します。許可された範囲内での悪用は防げません。
- Rust ツールでは、監査対象ディレクトリ外のソース行(他プログラムの行番号テーブルや親ディレクトリにあるパス依存など)はツールのコードとはみなされません。そのようなフレームのみを持つ操作は、フックのないプロセスによる操作として判定されます。
- Rust ツールのカバレッジとテスト名、およびファイル読み込みの記録はまだサポートされていません。

## ドキュメント

- [docs/ja/design.md](docs/ja/design.md): 設計とその背景にある考え方
- [docs/ja/snapshots.md](docs/ja/snapshots.md): スナップショット
- [docs/ja/reference.md](docs/ja/reference.md): 設定・判定・レポート・記録の仕組み・Rust ツール
- [docs/ja/provenance.md](docs/ja/provenance.md): 結果の再検証
- [docs/ja/architecture.md](docs/ja/architecture.md): コードの構成
- [CONTRIBUTING.md](CONTRIBUTING.md): ビルド・テスト・変更の手順

## ライセンス

Apache License 2.0 です。[LICENSE](LICENSE) および [NOTICE](NOTICE) を参照してください。
