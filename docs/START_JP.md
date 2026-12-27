# Oxid · はじめてのプログラム

[English](START.md) · [繁體中文](START_ZH.md) · [オフラインでのインストール](OFFLINE.md)

Oxid ではスクリプトを直接実行したり、ネイティブ実行ファイルを作成したりできます。
同じ注文の合計金額を両方の方法で求めてみましょう。インストール後に `oxid --version` を実行し、このガイドとバージョンが一致することを確認してください。

## 注文の合計金額を計算する

次のスクリプトを `order.ox` として保存します。JSON データを読み取り、商品の個数 3 に単価 14 を掛けます。

```oxid
fun main() {
    const order = json_parse("{\"items\":3,\"price\":14}");
    say order.items * order.price;
}
```

`oxid run order.ox` を実行すると `42` と表示されます。個数を `4` に変えてもう一度実行すると、結果は `56` になります。

## 整数の型をチェックする

新しいディレクトリにプロジェクトを作成します。

```sh
oxid new total --edition typed-preview
cd total
```

`src/main.ox` を次のコードに置き換えます。`i32` は符号付き 32 ビット整数を表します。
矢印の後ろに関数の戻り値の型を書きます。

```oxid
fn total(items: i32, price: i32) -> i32 {
    return items * price;
}

fn main() -> i32 {
    return total(3, 14);
}
```

```sh
oxid check
oxid fmt --check
oxid test
oxid run --entry-mode=result
```

順に型と書式をチェックし、プロジェクト作成時に生成されたテストを実行してから、戻り値の `42` を表示します。
`3` を `true` に変えて `oxid check` を実行し、型が合わない箇所を確認したら `3` に戻しましょう。

## ネイティブ実行ファイルを作成する

[LLVM を設定](OFFLINE.md#optional-tools)してから、プロジェクト内で `oxid doctor --native` と
`oxid build --profile release` を実行します。実行ファイルは `.oxid/bin` に作成されます。
既定のモードでは `42` が終了コードになります。数値を表示するには `oxid run --entry-mode=result` を使います。
