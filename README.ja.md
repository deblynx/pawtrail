# pawtrail

[English](README.md) | 日本語

pawtrail は、ツールのテストをサンドボックス内で実行し、テストが引き起こすあらゆる外部操作(ファイルの書き込み・ネットワーク接続・プロセスの起動)を記録して、その記録をツールと一緒にコミットされたツールの動作のスナップショット `pawtrail.snap`(どの関数がどの対象にどの操作を行うかを記したもの)と照合します。差分はレビューのために表示され、コマンドライン上で承認できます。Linux 上の Node.js と Rust のツールで動作し、ツールのコードへの変更は不要です。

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

スナップショットで説明できない操作をテストが行った場合、pawtrail はそれを新しい操作として番号付きで報告し、呼び出し元の関数と行・その操作を説明する項目・宛先・テスト名を示して、すべてのテストが成功していても終了コード 1 で終了します。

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

`pawtrail review` は同じ内容を端末上に関数ごとにまとめて一覧表示します。1 番目が意図した動作であれば、`pawtrail accept 1 --reason "…"` でスナップショットに追加できます。

レポートやこの出力は既定では英語ですが、`--lang ja` を指定すると日本語になります。

これらの出力は `tests/fixtures/` にある例から得られたものです([docs/ja/reference.md](docs/ja/reference.md#フィクスチャ))。

## インストール

必要なもの:

- Linux、およびビルド用の Rust 1.97 以上。Node.js ツールを監査する場合はその Node.js(記録用フックは `--import` で読み込まれる素の JavaScript です)。
- `bwrap`(ユーザー名前空間が利用可能な bubblewrap)および `strace`。Debian または Ubuntu の場合: `sudo apt-get install bubblewrap strace`。

Ubuntu 24.04 では AppArmor により非特権ユーザー名前空間が制限されているため、bwrap はそのままでは動作しません。`sudo sysctl -w kernel.apparmor_restrict_unprivileged_userns=0` でこの制限を解除できますが、**マシン全体に対して**解除されます。ほかのすべてのプログラムでもユーザー名前空間が再び使えるようになるため、カーネルのバグを悪用された場合の影響範囲が広がります(この設定は再起動で元に戻ります)。日常的に使うマシンでは、`bwrap` だけを許可する AppArmor プロファイルを使うことを推奨します。CI ランナーのような使い捨てのマシンであれば、制限を解除しても問題ありません。

リリース版はまだないため、ソースからビルドしてください。

```bash
cargo install --git https://github.com/deblynx/pawtrail.git --locked pawtrail   # ~/.cargo/bin/pawtrail
```

クローンしたリポジトリで `cargo build --release` を実行すると `target/release/pawtrail` が生成されます。記録用フックとレポートページが埋め込まれた単一のバイナリです。

## はじめに

1. ツールの隣に `pawtrail.json` を作成し、ソース・テストコード・テストコマンドを指定します([設定](docs/ja/reference.md#pawtrailjson))。

   ```json
   { "sources": ["src"], "tests": ["test"], "command": ["node", "--test", "test/"] }
   ```

2. `pawtrail run` はサンドボックス内でテストを実行します。初回はすべての操作が新しい操作になります。
3. `pawtrail accept --all` はそれらを `pawtrail.snap` に書き込みます。diff を読むときと同じように内容を確認し、広すぎる対象を絞り込み、各項目に理由を付けてコミットしてください。
4. CI では、スナップショットで説明できない操作があると `pawtrail run` が失敗します。新しい操作はコードを修正するか承認(`pawtrail accept <n> --reason …`)し、追加された項目が PR の diff に表示されます。

## コマンド

| コマンド | 内容 |
|---|---|
| `lint [dir] [--json]` | ソース内の外部操作の呼び出し(sink)を一覧表示します。サンドボックスは使いません。 |
| `run [dir]` | `lint` を実行した後、サンドボックス内でテストを実行して記録を取り、その記録をスナップショットと照合します。 |
| `verify [dir]` | スナップショットや設定を変更した後、前回の `run` の記録を再検証します。その `run` が残したものではない記録は破損と判定され、失敗になります。 |
| `review [dir]` | 前回の `verify` で見つかった差分を、番号付き・関数ごと(シグネチャ付き)にまとめて、宛先・テスト・行とともに一覧表示します。 |
| `accept <n>… [dir] [--as <pattern>] [--reason <text>]` | 指定した番号の新しい操作を `pawtrail.snap` に追加し、再検証します。`--as` は項目により広い対象パターンを与え(観測されたすべての宛先に一致する必要があります)、`--reason` は理由を指定します。`--all` はすべての新しい操作を承認します。 |
| `prune <n>… [dir]` | 指定した番号の使われなかった項目を `pawtrail.snap` から削除し、再検証します。`--all` はすべてを削除します。 |

- `dir` は `pawtrail.json` があるディレクトリです(既定はカレントディレクトリです)。
- `--out <dir>`: 記録とレポートの出力先です(既定は `<dir>/.pawtrail/` です)。`--report <dir>`: レポートのみの出力先です。
- `run` および `verify` に `--manifest <file>` を指定すると、その `manifest.json` と結果を比較します([docs/ja/provenance.md](docs/ja/provenance.md))。
- `--lang <en|ja>`(または `PAWTRAIL_LANG=ja`): レポートと端末出力の言語です。
- `pawtrail --version` はバージョンを表示します。
- 終了コード: 0 は失敗なし、1 は失敗、2 はエラーです。

番号は前回の `verify` に基づくもので、端末・`report.html`・PR のコメントで共通です。その `verify` 以降に `pawtrail.snap` が変更されると、`accept`・`prune`・`review` は番号の指定を受け付けなくなります。`accept` と `prune` が `pawtrail.snap` を変更するのは、実行の記録が揃っていて破損していないときだけです。

## スナップショット

`pawtrail.json` の隣にある `pawtrail.snap` は、ツールが何をするかを記述したファイルです。1 行に 1 項目を JSON 形式でソートして並べてあるため、変更は diff 上で 1 行の追加または削除として現れます。

```
{"pawtrail-snapshot":1}
{"site":"<command>","kind":"exec","via":"node","target":"{node}","reason":"node --test runs the test file in a process of its own"}
{"site":"src/app.mts#save","kind":"fs.write","target":"{out}/**","reason":"writes the output file"}
```

ある操作は、同じ関数(`site`)・種類・`via`(経由したパッケージやプログラム)を持ち、対象パターンが一致する項目によって説明されます。キーとなるのは行ではなく関数であるため、関数内部を編集してもスナップショットは変わりません。テストコードはスナップショットに含まれません(テストコードの操作は `pawtrail.json` の `allow.tests` で判定されます)。フィールド・パターン・対象の一般化の方法については [docs/ja/snapshots.md](docs/ja/snapshots.md) を参照してください。

## 結果のレビュー

`run` と `verify` は、`report.html`・`report.md`・`report.json`・`comment.md`(PR 用)・`manifest.json`(結果が何から作られたかの SHA-256 と、実行をどこまで信頼できるかを記したもの)を出力します。各ファイルの内容については [docs/ja/reference.md](docs/ja/reference.md#レポート) を参照してください。

次の順序でレビューしてください。

1. **PR の diff にある `pawtrail.snap` と `pawtrail.json`。** `pawtrail.snap` に追加された行は外部操作を行うようになった関数、削除された行は行わなくなった関数を示します。新しい項目については、必要かどうか・対象が十分に狭いか・理由が妥当かを確認してください。
2. **差分とその他の失敗。** 新しい操作はコードを修正するか、意図したものであれば承認(`pawtrail accept <n> --reason …`)します。承認によって項目が追加され、手順 1 でレビューする対象になります。使われなかった項目は、テストがそこに到達していないか、コードがその操作を行わなくなっています(`pawtrail prune <n>`)。
3. **すべての記録の一覧にある「ツール」。** 実際に起きた操作が、許可された理由の横に並びます。広いパターン(`*`、`**`)を通過した行に注意してください。
4. **テストされていない外部操作の呼び出しとカバレッジ。** 到達しなかった呼び出しとその手前の実行されなかった行を確認し、テストを追加すべきか判断してください。

## 信頼境界

pawtrail は、**あなた自身の**ツールのコードが意図しない外部操作を行わないことを検証するためのものです。信頼できないコード(マルウェアの可能性があるコード)を安全に実行するための隔離環境ではありません。

- テストは、依存するツールチェーン・パッケージ・設定を読み取れるよう、ホームディレクトリを含むファイルシステム全体を読み取ることができます(書き込めるのは一時ディレクトリと `pawtrail.json` が許可した場所だけです: [動作の仕組み](docs/ja/reference.md#仕組み))。
- テストは pawtrail を起動したプロセスの環境変数を引き継ぎます。
- したがって、秘密情報(クラウドの認証情報・SSH 鍵・トークン)を保持するマシンで信頼できないコードの監査に使わないでください。CI では、監査ジョブに秘密情報を渡さないでください。
- サンドボックスは許可された場所以外への書き込みやループバック以外へのネットワーク接続を止めますが、秘密情報の持ち出しを防ぐことは保証しません。テストは読み取った内容を標準出力や標準エラー出力(CI のログに残ります)・許可された場所(一時ディレクトリ・`writable`・カバレッジや JS フックの記録)・ループバック上のサーバーに出力できます。

脆弱性の報告については [SECURITY.md](SECURITY.md) を参照してください。

## 制限事項

- 記録されるのはテストが到達した範囲だけです。使われなかった項目とテストされていない外部操作の呼び出しがそのギャップを示します。
- lint は型情報なしで 1 ファイルずつ読み取ります。引数として渡されたモジュールや `globalThis[a computed name]` のような記述は lint からは見えませんが、実行時の記録がそれを補います。
- JS フックは回避される可能性があります。strace との照合により、それは「strace のみで観測」として検出されます。
- strace とフックの照合は近似的であり、ホスト名と IP アドレスはポート番号で、`rm -r` と `mkdtemp` の子要素はパスの接頭辞で照合されます。
- サンドボックスはプロセス単位で機能します。許可された範囲内での悪用は止められません。
- Rust ツールでは、監査対象ディレクトリ外のソース行(他プログラムの行テーブルや親ディレクトリのパス依存関係)はツールのコードとは見なされません。そのようなフレームのみを持つ操作は、フックのないプロセスの操作として判定されます。
- Rust ツールのカバレッジとテスト名、およびファイル読み取りの記録にはまだ対応していません。

## ドキュメント

- [docs/ja/design.md](docs/ja/design.md): 設計とその背景にある理由
- [docs/ja/snapshots.md](docs/ja/snapshots.md): スナップショット
- [docs/ja/reference.md](docs/ja/reference.md): 設定・判定・レポート・記録の仕組み・Rust ツール
- [docs/ja/provenance.md](docs/ja/provenance.md): 結果の再検証
- [docs/ja/architecture.md](docs/ja/architecture.md): コードの構成
- [CONTRIBUTING.md](CONTRIBUTING.md): ビルド・テスト・変更の手順

## ライセンス

Apache License 2.0 です。[LICENSE](LICENSE) と [NOTICE](NOTICE) を参照してください。
