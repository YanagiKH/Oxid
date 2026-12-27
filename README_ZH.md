<p align="center">
  <img width="216" height="200" alt="Oxid logo" src="https://github.com/user-attachments/assets/c1de7268-a168-408c-8790-f5088c50e480" />
</p>

<h1 align="center">Oxid</h1>

<p align="center">
  <strong>用 Oxid 寫腳本、自動化日常工作，也能建置原生工具。</strong>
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
  直接執行 <code>.ox</code> 腳本，或把有型別的專案編譯成獨立執行檔。<br />
  下載一次就有直譯器、編譯器和專案工具。執行腳本不必安裝 Rust。
</p>

<p align="center"><strong>v1.0 · 腳本與原生專案</strong></p>

```oxid
fun double(n) => n * 2;

fun main() {
    for n in [1, 2, 3] {
        say n |> double;
    }
}
```

存成 `double.ox`，執行 `oxid run double.ox`，就會逐行印出 `2`、`4`、`6`。除了 `fun`、`var`、`say`，也可以使用 `fn`、`let`、`print`。

## 馬上試試

先[安裝 Oxid](docs/INSTALLATION.md)，再建立專案：

```bash
oxid new hello
cd hello
oxid run src/main.ox
oxid build
oxid run .oxid/bin/hello.oxb
oxid test
```

兩次執行都會印出 `Hello from Oxid`。建置時，腳本和最外層匯入的模組會打包成一個 `.oxb` 檔。

[快速入門](docs/QUICKSTART.md) · [語法](docs/SYNTAX.md) · [指令參考](docs/COMMANDS.md)

## 現在可以做什麼

一個檔案就能開始寫腳本。需要相依套件、測試或原生執行檔時，再建立專案。

### 語法與資料

- **簡潔或熟悉的寫法：** `fun` / `fn`、`var` / `let`、`say` / `print` 等別名可以在同一支程式混用
- **函式與流程控制：** 單一運算式函式、`if` / `when`、`while` / `loop`、`for … in`、`break`、`continue` 與 `|>` 管線
- **內建資料型別：** 數值、字串、布林值、null、陣列，以及支援屬性或字串鍵存取的 record
- **文字與 JSON：** 分割、合併、取代文字，解析與序列化 JSON，並固定 record 的鍵排序
- **原始碼巨集：** 在解析前展開單行、可帶參數的巨集，並快取預處理結果
- **延遲執行的 task：** `async` / `work`、`await`、`spawn`、狀態查詢與結果快取；`join_all` 依序執行 task

### 執行、打包與相依套件

- **直接執行：** 執行 `.ox` 檔案、使用 REPL，或透過 `watch` 在專案檔案變更後重新執行
- **可攜 AST 產物：** 將頂層匯入打包為 `.oxb`，以 `.oxa` 輸出相同表示，並檢視格式版本、數量與檢查碼
- **模組載入：** 解析相對路徑與相依套件別名，在產物中保留原始碼位置；函式內的匯入仍需在執行時取得原始檔
- **相依套件鎖定：** 本機路徑、以完整 commit 鎖定的 HTTPS Git 來源、遞迴解析、`oxid.lock`，以及 locked / offline / frozen 模式。Linux 與 macOS 上的原生專案可[透過 HTTPS 發布與下載套件](docs/TYPED_PROJECTS.md#private-registry-libraries)。你可以指定版本或相容範圍，核對校驗碼後再用 `oxid.lock` 和本機快取離線重建。

### 專案工具

- **起始專案：** `new` / `init`，以及 HTTP、Discord 專案範本
- **日常檢查：** 語法檢查、以語法檢查為基礎的 `lint`、原始碼格式化、[編輯器即時診斷、巢狀欄位與浮點方法補全、尋找所有參考](docs/TYPED_PROJECTS.md#edit-with-live-diagnostics)，以及執行專案測試與範例
- **Manifest 腳本：** 可重複使用的指令，支援引號參數，直接啟動程序而不經 shell
- **專案檢視：** `doctor`、API 文件產生，以及啟動、解析、打包與執行環境操作的 benchmark 報告

### 檔案、網路與跨語言串接

- **本機 I/O** 可讀寫文字檔、列出目錄、查詢時間和環境變數。原生專案也能處理二進位串流、在背景讀檔及使用[檔案獨佔鎖](docs/TYPED_PROJECTS.md#reading-and-writing-file-buffers)。
- **外部程式：** 啟動程序、取得結束碼或標準輸出，透過程序轉接器呼叫 Python、Java 或 Go
- **C/C++ 與主程式轉接器：** 四個已連結的原生輔助函式，以及能啟動 Oxid 的 Python、Java、Go、C、C++ 轉接程式產生器
- **本機 HTTP 與 Discord 邏輯：** [連線至 IPv4 伺服器](docs/TYPED_PROJECTS.md#connect-to-an-ipv4-server)、[接受本機連線](docs/TYPED_PROJECTS.md#accept-local-tcp-connections)，或為 HTTP 路由設定逾時。Linux 上可[在背景解析網域名稱並驗證 TLS 憑證](docs/TYPED_PROJECTS.md#verify-a-tls-server-on-linux)、[在背景查詢 SQLite](docs/TYPED_PROJECTS.md#run-a-query-in-the-background)，也能試用 [HTTPS 計數服務](apps/counter-service/README.md#use-https-on-linux)。Discord 指令需另接閘道。

[語法](docs/SYNTAX.md) · [執行環境 API](docs/API.md) · [套件](docs/PACKAGES.md) · [專案工具](docs/COMMANDS.md) · [跨語言串接](docs/INTEROP.md) · [HTTP / Discord](docs/WEB_AND_BOTS.md)

從[範例](examples/)開始試用。若要串接其他語言，請先安裝該語言需要的執行環境或建置工具。

## 使用前先了解

用 `oxid run file.ox` 執行腳本。打包後的 `.oxb` 檔需要相容的 Oxid 直譯器。原生執行檔可在相容的系統上直接執行，不必安裝 Oxid。

散布程式前，先確認使用者的系統與處理器。各平台需要的工具和支援功能請看 [Linux 與 macOS](docs/TYPED_PROJECTS.md) 和 [Windows x64](docs/windows-native.md) 指南。

用 `&T` 借用資料來讀取，用 `&mut T` 借用資料來修改。[移出其中一個欄位](docs/TYPED_PROJECTS.md#moving-one-field)後，仍可使用其他欄位。函式也可以[回傳欄位的參考](docs/TYPED_PROJECTS.md#returning-a-field-by-reference)。詳見[所有權與借用](spec/typed-preview.md)和[用 `match` 處理函式回傳值的範例](docs/TYPED_PROJECTS.md#generic-structs-and-enums)。使用 [Result](packages/core_types/README.md) 時，`let value = read()?;` 會取出成功值，遇到錯誤就直接回傳給呼叫端。

在 `oxid.toml` 設定程式入口、相依套件與測試名稱。程式變大時可[拆成模組](docs/TYPED_PROJECTS.md#split-a-large-program-into-modules)，只公開呼叫端需要的函式。詳見[專案設定](docs/TYPED_PROJECTS.md)。

已知元素個數時使用固定長度陣列。需要動態增加元素時，請看[向量範例](examples/typed-vectors/)。用 [Box](packages/boxed/README.md) 把單一值存放在堆積上，並將所有權移交給其他函式。如何將節點串連成樹或圖，請看[樹與圖範例](docs/TYPED_PROJECTS.md#link-nodes-in-a-tree-or-graph)。

用 `&values[1..4]` 讀取索引 1、2、3 的元素，不必複製陣列。要重複使用同一段資料，可以[替切片命名](docs/TYPED_PROJECTS.md#borrow-a-slice-across-statements)。用 [`for value in values`](docs/TYPED_PROJECTS.md#collection-loops) 依序讀取每個元素。

分段讀檔時，一個字元可能跨越兩次讀取。[UTF-8 解碼器](packages/utf8_stream/README.md) 會保留尚未完整的位元組，等下一段資料接續解碼。

用 `oxid test --list` 列出測試，用 `oxid test --filter smoke` 依名稱篩選。執行 `oxid test --doc` 可以測試函式庫文件中標為 `oxid,test` 的範例。

只執行可信任的程式，並審查相依套件。產生的 C/C++ 程序轉接器只應接收可信任路徑。私下回報漏洞的方式見[安全政策](SECURITY.md)。

## 從原始碼建置

建立[原生專案](docs/TYPED_PROJECTS.md)時，執行 `oxid new hello --edition typed-preview`，再進入 `hello` 目錄。
依序執行 `oxid check`、`oxid run`、`oxid test` 來檢查、執行與測試專案。
用 `oxid lock` 鎖定相依套件，再以 `oxid build --frozen --profile release` 建置最佳化版本。使用 `oxid build --session`，修改程式後按 Enter 就能重新建置。原始碼和相依套件都沒變的程式會沿用已檢查的程式碼。如果程式只用數字、布林等純量，未改動的函式也能沿用型別檢查結果。
執行 `oxid profile .oxid/bin/hello` 可查看執行時間和記憶體用量峰值。在 Linux 上，先執行 `oxid build --profile release --instrument-functions`，再用 `oxid profile --functions .oxid/bin/hello` [查看各函式的耗時](docs/TYPED_PROJECTS.md#find-where-time-is-spent)。建置原生程式需要 LLVM 19.1.7 和系統開發工具。
離線安裝與回退方式請看[離線指南](docs/OFFLINE.md)。

需要穩定版 Rust 與 C/C++ 編譯器。以下指令適用於 Unix 類 shell：

```bash
git clone https://github.com/YanagiKH/Oxid.git
cd Oxid
cargo build --release --locked
./target/release/oxid run examples/hello.ox
```

Windows、發行版壓縮檔、Cargo 安裝與 Docker 用法，請見[安裝指南](docs/INSTALLATION.md)。

## 深入了解與參與

[文件](docs/README.md) · [架構](docs/ARCHITECTURE.md) · [貢獻指南](CONTRIBUTING.md) · [問題回報](https://github.com/YanagiKH/Oxid/issues)

圖解：[快速入門](docs/assets/quickstart.svg)、[執行流程](docs/assets/architecture.svg)、[跨語言串接](docs/assets/interop.svg)、[Web / Discord](docs/assets/web-discord.svg)。

歡迎提供附最小可執行範例的 bug 回報、改善錯誤訊息、補測試或修正文件。送出 pull request 前，請依[貢獻指南](CONTRIBUTING.md)執行相關檢查。

採用 [MIT](LICENSE) 或 [Apache-2.0](LICENSE-APACHE) 授權。

[位元組計數器](apps/byte-count/README.md) 示範如何把命令列工具拆成本地套件。[二進位資料篩選器](apps/frame-filter/README.md) 每次讀取四個位元組，驗證檢查碼，再將篩選後的資料寫到標準輸出。用[離線編譯器](compiler/native/SCOPE.md)就能建置這兩個工具及其測試，無須安裝 Rust。

用 [JSON 函式庫](packages/json/README.md) 讀取物件欄位，或用 [UTF-8 字串對照表](packages/text_map/README.md) 依名稱查值。

用[檔案工作程序](apps/file-worker/README.md) 計算檔案大小、重試找不到的檔案或取消工作。加上 `--jobs 4 --timeout-ms 2000`，就能同時讀取最多四個檔案，每個檔案限時兩秒。在 Linux 上，也可以用 [retry](apps/retry/README.md) 重試命令，並為每次執行設定時限。

從 C、Rust 或 Python 呼叫 [Oxid 原生函式庫](docs/NATIVE_LIBRARIES.md)。[運費計算範例](apps/parcel-rates/README.md)用 `--rust` 產生 Rust 綁定，用 `--batch` 一次計算多件包裹的運費。也能將使用 `i32` 和 `bool` 的 [Rust 函式轉成 Oxid](docs/TYPED_PROJECTS.md#convert-standalone-rust-functions)，支援可變區域變數和迴圈。用 `--modules` 一併轉換私有模組，或用 `--cargo-lib` [轉換 Cargo 函式庫及其本機相依套件](docs/TYPED_PROJECTS.md#convert-a-cargo-library-and-its-local-dependencies)。

建置 [Python 擴充套件](docs/PYTHON_PACKAGES.md)後，就能匯入 Oxid 函式。設定 `batch = true` 可傳入清單或 NumPy 的二維 `int32` 陣列。再加上 `result_view = true` 就能以[唯讀陣列](docs/PYTHON_PACKAGES.md#read-results-without-copying-them-to-a-list)讀取結果。

用 [CPU 張量](apps/cpu-training/README.md) 訓練神經網路並儲存模型。透過[張量檢視](apps/cpu-training/tensor/README.md#read-a-tensor-without-copying-it)取出一段資料或反向讀取，無須複製內容。也能[自訂梯度](apps/cpu-training/tensor/README.md#custom-gradients)，或以 `graph::no_grad()` 執行推論。

資料量較大時，可從磁碟[逐批讀取](apps/streaming-training/README.md)，並從上次存檔的訓練輪次繼續。用 `--prefetch` 預讀資料，或用 `--interleave FILE` 從兩個檔案交替讀取資料列。

試試[循環神經網路](apps/sequence-training/README.md)，用四筆讀數估計兩種移動平均。
