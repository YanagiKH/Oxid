# Oxid · 第一支程式

[English](START.md) · [日本語](START_JP.md) · [離線安裝](OFFLINE.md)

Oxid 可以直接執行腳本，也能建置原生執行檔。以下用兩種寫法計算同一筆訂單。
安裝後，先執行 `oxid --version`，確認版本與本指南一致。

## 計算訂單總額

把這段腳本存成 `order.ox`。程式會讀取 JSON 資料，將商品數量 3 乘以單價 14。

```oxid
fun main() {
    const order = json_parse("{\"items\":3,\"price\":14}");
    say order.items * order.price;
}
```

執行 `oxid run order.ox`，畫面會顯示 `42`。把數量改成 `4`，再執行一次就會得到 `56`。

## 讓編譯器檢查整數型別

在新目錄建立專案。

```sh
oxid new total --edition typed-preview
cd total
```

將 `src/main.ox` 換成下方的程式。每個 `i32` 都代表 32 位元有號整數，箭頭後面是函式的回傳型別。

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

這些指令會依序檢查型別與格式、執行專案預設的測試，再印出回傳值 `42`。
試著把 `3` 換成 `true`，執行 `oxid check` 查看型別不符的位置，然後改回 `3`。

## 建置原生執行檔

[設定 LLVM](OFFLINE.md#optional-tools) 後，在專案目錄執行 `oxid doctor --native` 和
`oxid build --profile release`。執行檔會放在 `.oxid/bin`。
預設模式會把 `42` 當作程式的結束碼。要在畫面上看到數字，請用 `oxid run --entry-mode=result`。
