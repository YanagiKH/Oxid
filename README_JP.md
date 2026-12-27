<p align="center">
  <img width="216" height="200" alt="Oxid logo" src="https://github.com/user-attachments/assets/c1de7268-a168-408c-8790-f5088c50e480" />
</p>

<h1 align="center">Oxid</h1>

<p align="center">
  <strong>Oxid でスクリプトを書き、日々の作業を自動化し、ネイティブツールを作れます。</strong>
</p>

<p align="center">
  <a href="https://github.com/YanagiKH/Oxid/actions/workflows/ci.yml"><img alt="Repository CI" src="https://github.com/YanagiKH/Oxid/actions/workflows/ci.yml/badge.svg" /></a>
  <a href="https://github.com/YanagiKH/Oxid/releases"><img alt="Release" src="https://img.shields.io/github/v/release/YanagiKH/Oxid?include_prereleases" /></a>
  <a href="LICENSE"><img alt="License: MIT or Apache-2.0" src="https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue" /></a>
</p>

<p align="center">
  <a href="README.md">English</a> · <a href="README_ZH.md">繁體中文</a> · <a href="README_JP.md">日本語</a>
</p>

<p align="center">
  <code>.ox</code> ファイルを直接実行することも、型付きのプロジェクトから単独で動く実行ファイルを作ることもできます。<br />
  インタープリター、コンパイラ、プロジェクト用ツールを同梱しています。スクリプトの実行に Rust のインストールは不要です。
</p>

<p align="center"><strong>v1.0 · スクリプトとネイティブプロジェクト</strong></p>

```oxid
fun double(n) => n * 2;

fun main() {
    for n in [1, 2, 3] {
        say n |> double;
    }
}
```

`double.ox` として保存し、`oxid run double.ox` を実行すると、`2`、`4`、`6` が一行ずつ表示されます。`fun`、`var`、`say` に加え、`fn`、`let`、`print` も使えます。

## 試してみる

[Oxid をインストール](docs/INSTALLATION.md)して、プロジェクトを作成します。

```bash
oxid new hello
cd hello
oxid run src/main.ox
oxid build
oxid run .oxid/bin/hello.oxb
oxid test
```

どちらの実行方法でも `Hello from Oxid` と表示されます。ビルドすると、スクリプトとトップレベルでインポートしたモジュールが 1 個の `.oxb` ファイルにまとまります。

[クイックスタート](docs/QUICKSTART.md) · [構文](docs/SYNTAX.md) · [コマンド一覧](docs/COMMANDS.md)

## 今できること

まずはスクリプト 1 本から始められます。依存パッケージ、テスト、ネイティブ実行ファイルが必要になったらプロジェクトを作成します。

### 構文とデータ

- **短い表記と慣れた表記：** `fun` / `fn`、`var` / `let`、`say` / `print` などの別名を同じプログラムで併用
- **関数と制御構文：** 式で定義する関数、`if` / `when`、`while` / `loop`、`for … in`、`break`、`continue`、`|>` パイプライン
- **組み込みの値：** 数値、文字列、真偽値、null、配列、プロパティや文字列キーでアクセスできるレコード
- **テキストと JSON：** 文字列の分割・結合・置換、JSON の解析とシリアライズ、一定の順序でのレコードキー出力
- **ソースマクロ：** 引数付きの一行マクロを構文解析前に展開し、前処理結果をキャッシュ
- **遅延タスク：** `async` / `work`、`await`、`spawn`、状態の確認、結果の再利用。`join_all` はタスクを順番に実行

### 実行とパッケージ管理

- **直接実行：** `.ox` ファイルの実行、REPL、プロジェクトのファイル変更時に再実行する `watch`
- **持ち運べる AST 成果物：** トップレベルのインポートを `.oxb` にまとめ、同じ表現を `.oxa` として出力。形式のバージョン、件数、チェックサムを確認
- **モジュール読み込み：** 相対インポートと依存エイリアスを解決し、成果物にもソース位置を保持。関数内のインポートには実行時もソースファイルが必要
- **依存関係の固定：** ローカルパス、完全なコミット ID で固定した HTTPS Git ソース、再帰的な依存解決、`oxid.lock`、locked / offline / frozen モード。Linux と macOS のネイティブプロジェクトでは、[HTTPS でパッケージを公開・取得](docs/TYPED_PROJECTS.md#private-registry-libraries)できます。バージョンを固定するか互換範囲を指定し、チェックサムを確認すると、`oxid.lock` とローカルキャッシュでオフラインでも再ビルドできます。

### プロジェクト用ツール

- **ひな形の作成：** `new` / `init` と HTTP・Discord プロジェクトの生成
- **日常のチェック：** 構文チェック、構文検証ベースの `lint`、ソースの整形、[エディターでのリアルタイム診断、入れ子のフィールドや浮動小数点メソッドの補完、参照箇所の検索](docs/TYPED_PROJECTS.md#edit-with-live-diagnostics)、プロジェクト内のテストとサンプルの実行
- **マニフェストスクリプト：** 引用符付き引数に対応した再利用可能なコマンド。シェルを介さずプロセスを起動
- **プロジェクトの確認：** `doctor`、API ドキュメント生成、起動・解析・パッケージ化・ランタイム操作のベンチマークレポート

### ファイルとネットワーク、言語間連携

- **ローカル I/O** でテキストファイルの読み書き、ディレクトリ一覧の取得、時刻や環境変数の確認ができます。ネイティブプロジェクトではバイナリストリーム、バックグラウンドでの読み込み、[ファイルの排他ロック](docs/TYPED_PROJECTS.md#reading-and-writing-file-buffers)も使えます。
- **外部プログラム：** プロセスの起動、終了コードや標準出力の取得、プロセスアダプターによる Python・Java・Go の呼び出し
- **C/C++ とホストアダプター：** リンク済みの四つのネイティブ補助関数と、Oxid を起動する Python・Java・Go・C・C++ アダプターの生成
- **ローカル HTTP と Discord ロジック：** [IPv4 サーバーに接続](docs/TYPED_PROJECTS.md#connect-to-an-ipv4-server)したり、[ローカル接続を受け付けたり](docs/TYPED_PROJECTS.md#accept-local-tcp-connections)、HTTP ルートにタイムアウトを設定したりできます。Linux では [バックグラウンドでの名前解決と TLS 証明書の検証を実行](docs/TYPED_PROJECTS.md#verify-a-tls-server-on-linux)したり、[SQLite のクエリをバックグラウンドで実行](docs/TYPED_PROJECTS.md#run-a-query-in-the-background)したり、[HTTPS カウンター](apps/counter-service/README.md#use-https-on-linux)を試したりできます。Discord コマンドには別途ゲートウェイ接続が必要です。

[構文](docs/SYNTAX.md) · [ランタイム API](docs/API.md) · [パッケージ](docs/PACKAGES.md) · [プロジェクトツール](docs/COMMANDS.md) · [言語間連携](docs/INTEROP.md) · [HTTP / Discord](docs/WEB_AND_BOTS.md)

各機能は[サンプル](examples/)で試せます。他の言語のコードを実行するには、その言語のランタイムやビルドツールが必要です。

## 利用前に知っておくこと

スクリプトは `oxid run file.ox` で実行します。`.oxb` ファイルには互換性のある Oxid インタープリターが必要です。ネイティブ実行ファイルは対応する環境であれば Oxid なしで動きます。

配布する前に対象の OS と CPU を確認してください。必要なツールや対応機能は [Linux と macOS](docs/TYPED_PROJECTS.md)、[Windows x64](docs/windows-native.md) のガイドにまとめています。

値を借用して読むには `&T`、変更するには `&mut T` を使います。[フィールドを 1 つ移動](docs/TYPED_PROJECTS.md#moving-one-field)しても、ほかのフィールドは引き続き使えます。関数から[フィールドへの参照を返す](docs/TYPED_PROJECTS.md#returning-a-field-by-reference)こともできます。[所有権と借用](spec/typed-preview.md)と[関数の戻り値を `match` で取り出す例](docs/TYPED_PROJECTS.md#generic-structs-and-enums)をご覧ください。[Result](packages/core_types/README.md) では、`let value = read()?;` で成功時の値を取り出し、失敗時は呼び出し元にエラーを返せます。

エントリーファイル、依存関係、テストは `oxid.toml` に設定します。規模が大きくなったら[モジュールに分け](docs/TYPED_PROJECTS.md#split-a-large-program-into-modules)、必要な関数だけを公開します。[プロジェクト設定](docs/TYPED_PROJECTS.md)を参照してください。

要素数が決まっている場合は固定長配列を使います。要素が増える場合は[ベクターの例](examples/typed-vectors/)をご覧ください。1 つの値をヒープに置き、別の関数に所有権を渡すには [Box](packages/boxed/README.md) を使います。ノードをつなぐ方法は[木とグラフの例](docs/TYPED_PROJECTS.md#link-nodes-in-a-tree-or-graph)をご覧ください。

`&values[1..4]` で、配列をコピーせずに添字 1、2、3 の要素を読めます。同じ範囲を何度も使うときは[スライスに名前を付けます](docs/TYPED_PROJECTS.md#borrow-a-slice-across-statements)。[`for value in values`](docs/TYPED_PROJECTS.md#collection-loops) で各要素を順番に読み取れます。

ファイルを分割して読むと、文字の途中で区切られることがあります。[UTF-8 デコーダー](packages/utf8_stream/README.md)は未完のバイト列を次の読み込みまで保持します。

`oxid test --list` でテストを一覧表示し、`oxid test --filter smoke` で名前を絞り込めます。`oxid test --doc` はライブラリのドキュメントで `oxid,test` と指定した例を実行します。

信頼できるプログラムだけを実行し、依存関係を確認してください。生成された C/C++ プロセスアダプターには、信頼できるパスだけを渡してください。脆弱性の非公開報告については[セキュリティポリシー](SECURITY.md)を参照してください。

## ソースからビルド

[ネイティブプロジェクト](docs/TYPED_PROJECTS.md)は `oxid new hello --edition typed-preview` で作成し、`hello` ディレクトリに移動します。
`oxid check`、`oxid run`、`oxid test` でプロジェクトをチェック、実行、テストできます。
`oxid lock` で依存関係を固定し、`oxid build --frozen --profile release` で最適化した実行ファイルを作ります。`oxid build --session` なら、編集後に Enter キーを押すだけで再ビルドできます。ソースと依存関係が変わっていないプログラムには、検査済みのコードを再利用します。数値や真偽値などのスカラー値だけを扱うプログラムでは、変更のない関数の型検査結果も再利用できます。
`oxid profile .oxid/bin/hello` で実行時間と最大メモリ使用量を確認できます。Linux では `oxid build --profile release --instrument-functions` でビルドし、`oxid profile --functions .oxid/bin/hello` で[関数ごとの実行時間](docs/TYPED_PROJECTS.md#find-where-time-is-spent)を確認できます。ネイティブビルドには LLVM 19.1.7 とシステムの開発ツールが必要です。
インストールや以前のバージョンに戻す手順は[オフラインガイド](docs/OFFLINE.md)をご覧ください。

安定版 Rust と C/C++ コンパイラが必要です。以下は Unix 系シェルで実行します。

```bash
git clone https://github.com/YanagiKH/Oxid.git
cd Oxid
cargo build --release --locked
./target/release/oxid run examples/hello.ox
```

Windows、リリースアーカイブ、Cargo インストール、Docker については[インストールガイド](docs/INSTALLATION.md)を参照してください。

## もっと知る・参加する

[ドキュメント](docs/README.md) · [アーキテクチャ](docs/ARCHITECTURE.md) · [貢献ガイド](CONTRIBUTING.md) · [Issues](https://github.com/YanagiKH/Oxid/issues)

図で見る：[クイックスタート](docs/assets/quickstart.svg)、[実行の流れ](docs/assets/architecture.svg)、[言語間連携](docs/assets/interop.svg)、[Web / Discord](docs/assets/web-discord.svg)。

最小の実行例を添えたバグ報告、エラーメッセージの改善、テストやドキュメントの修正を歓迎します。プルリクエストを開く前に、[貢献ガイド](CONTRIBUTING.md)のチェックを実行してください。

[MIT](LICENSE) または [Apache-2.0](LICENSE-APACHE) ライセンスで利用できます。

[バイトカウンター](apps/byte-count/README.md)では、コマンドラインツールをローカルパッケージに分割する方法を紹介しています。[フレームフィルター](apps/frame-filter/README.md)は 4 バイトずつ読み込み、チェックサムを検証して該当するレコードを標準出力に書き出します。[オフラインコンパイラ](compiler/native/SCOPE.md)を使えば、Rust をインストールせずに両方のツールとテストをビルドできます。

[JSON ライブラリ](packages/json/README.md)でオブジェクトのフィールドを読み取ったり、[UTF-8 文字列マップ](packages/text_map/README.md)で名前から値を検索したりできます。

[ファイル処理ワーカー](apps/file-worker/README.md)でバイト数を数え、ファイルが見つからない場合の再試行や処理のキャンセルを試せます。`--jobs 4 --timeout-ms 2000` を指定すると、最大4ファイルを同時に読み込み、1ファイルあたりの制限時間を2秒に設定できます。Linux では [retry](apps/retry/README.md) でコマンドを再試行し、実行ごとに制限時間を設定できます。

C、Rust、Python から [Oxid のネイティブライブラリ](docs/NATIVE_LIBRARIES.md)を呼び出せます。[配送料の計算例](apps/parcel-rates/README.md)では、`--rust` で Rust バインディングを生成し、`--batch` で複数の荷物の料金をまとめて計算します。`i32` と `bool` を使う [Rust 関数を Oxid に変換](docs/TYPED_PROJECTS.md#convert-standalone-rust-functions)できます。可変ローカル変数とループに対応しています。`--modules` で非公開モジュールを、`--cargo-lib` で [Cargo ライブラリとローカルの依存先](docs/TYPED_PROJECTS.md#convert-a-cargo-library-and-its-local-dependencies)をまとめて変換できます。

[Python 拡張モジュール](docs/PYTHON_PACKAGES.md)をビルドすると、Oxid の関数をインポートできます。`batch = true` を設定すると、リストや NumPy の 2 次元 `int32` 配列を渡せます。さらに `result_view = true` を指定すると、結果を[読み取り専用の配列](docs/PYTHON_PACKAGES.md#read-results-without-copying-them-to-a-list)として受け取れます。

[CPU テンソル](apps/cpu-training/README.md)でニューラルネットワークを学習し、モデルを保存できます。[テンソルのビュー](apps/cpu-training/tensor/README.md#read-a-tensor-without-copying-it)を使うと、データをコピーせずに一部を取り出したり、逆順に読み取ったりできます。[独自の勾配を定義](apps/cpu-training/tensor/README.md#custom-gradients)したり、`graph::no_grad()` で推論を実行したりできます。

大きなデータセットはディスクから[バッチ単位で読み込み](apps/streaming-training/README.md)、保存したエポックから学習を再開できます。`--prefetch` でデータを先読みできます。`--interleave FILE` で 2 つのファイルから 1 行ずつ交互に読み込めます。

4 回の測定値から 2 種類の移動平均を推定する[再帰型ニューラルネットワーク](apps/sequence-training/README.md)を試せます。
