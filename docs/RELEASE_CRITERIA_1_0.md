# Oxid v1.0 技術發布驗收矩陣

**目前狀態：v1.0 未達；G1–G10 均尚未通過，G5 持續開發中。** 本頁列出目前有效的技術發布條件與開發分支的能力範圍。[ROADMAP_V2.md](ROADMAP_V2.md) 保留為原始工程方向參考；具體語意由對應規格與 RFC 說明，技術缺口同步記錄於 [release-gates-v1.json](release-gates-v1.json)。

## 目前開發狀態

- [原生專案流程](TYPED_PROJECTS.md) 支援建立專案、檢查程式、執行、建置、測試與格式化。設定集中於 `oxid.toml`；建置成功才替換執行檔，失敗時保留上次的產物。目前功能仍屬實驗性質。
- Linux 的 typed 本地路徑依賴已接入單一 compiler session，保留套件自己的 `crate::`、可見性、所有權與型別身分。[Byte count](../apps/byte-count/README.md) 是 fixture 之外的三套件應用；其獨立驗證涵蓋直譯／原生輸出、依賴修改、建置失敗保留產物與移除來源後部署。typed 鎖檔另記錄本機依賴的實際載入來源，支援 locked／offline／frozen 檢查。typed workspace 已加入成員選擇、library 檢查與涵蓋完整依賴圖的共用鎖檔，並設有資源上限；來源封裝已加入完整本地依賴配置、保留輸入驗證與原子解壓；可選的相對路徑 native 建置支援固定工具鏈與保留來源配置下的搬移重建；本機套件庫支援發行與版本選擇，可將套件來源保存到專案內。
- CI 會在 Linux 與 macOS 的 x86_64／ARM64，以及 Windows x86_64 上建置並執行 Oxid 原生程式。各平台的測試涵蓋範圍可在 [GitHub Actions](https://github.com/YanagiKH/Oxid/actions/workflows/ci.yml) 查看。
- `oxid build --profile dev` 使用 `-O0`，`--profile release` 使用 `-O2`，同時套用於程式與 runtime；`bounded` 是 `dev` 的別名。最佳化與執行政策分開設定；`[execution] policy = "hosted"` 可移除累積執行額度，型別、借用、算術、邊界、記憶體與編譯器限制仍保留。可用 `build --debug-info` 加入函式名稱、來源行號與純量參數／區域變數；也能以 GDB 檢視僅含數值欄位的簡單 Copy 記錄。參照與更複雜的資料結構仍待支援。Rust 編譯器自身的 debug／release 建置另行驗證。
- `build --incremental` 可選用 LLVM object 快取；每次仍檢查來源、驗證鎖檔、編譯 runtime 並重新連結 SDK。[連續建置](TYPED_PROJECTS.md#repeatable-builds)（`build --session`）可在專案和工作區沿用未改動模組的解析結果。每次均重新檢查型別、可見性和所有權。
- `build --reproducible` 使用相對於專案／工作區的執行時診斷路徑；驗證獨立比對 clean、快取與搬移建置的原始執行檔。範圍限相同 compiler、LLVM／SDK、設定與環境，見 [RFC 0039](../rfcs/0039-reproducible-native-builds.md)。
- `doctor --native` 透過實際的工具版本、SDK 編譯、連結與執行探測診斷環境，亦檢查目前 typed 專案與既有鎖檔；見 [native 診斷契約](NATIVE_DOCTOR.md)。

實作與驗證範圍見 [RFC 0032](../rfcs/0032-typed-project-workflow.md)、[RFC 0033](../rfcs/0033-typed-path-dependencies.md)、[RFC 0034](../rfcs/0034-typed-local-locking.md)、[RFC 0035](../rfcs/0035-typed-workspaces.md)、[RFC 0038](../rfcs/0038-typed-source-packages.md)、[typed preview 規格](../spec/typed-preview.md) 與 [project workflow validation](architecture/project-workflow-validation.md)。CI 設定、工作分支功能與已發布版本分別記錄，不以設定存在或排程成功代替實際驗證結果。

[原生 CPU 訓練](../apps/cpu-training/README.md) 使用固定種子的多層感知器學習 XOR，支援 SGD、Adam 和 AdamW。矩陣可從指定起點與步幅的資料複製，包含反向讀取及重複取值。[分批訓練](../apps/minibatch-training/README.md) 可依種子洗牌並保存下一批的位置。

[循環神經網路](../apps/sequence-training/README.md) 讀取連續四筆觀測值，學習快、慢兩種移動平均。四個時間步共用權重。驗證涵蓋數值梯度、未參與訓練的序列，以及分段續訓與連續訓練的結果比對。

[串流訓練](../apps/streaming-training/README.md) 逐批讀取資料。加上 `--prefetch` 可在訓練時預讀下一段檔案。支援指定起始列、固定種子的分組洗牌，並能在每輪存檔後繼續訓練。最新存檔損壞時可使用上一份完整存檔。

## v1.0 範圍

十個技術關卡必須全部通過。發布範圍包括穩定 typed edition、語意一致的直譯與 native 執行、上述五個 native 平台、完整日常專案流程、六個正式應用、原生 CPU 訓練，以及真正的編譯器自宿主。

GPU／分散式訓練、完整 Rust crate／procedural macro 相容、完整 Python 動態語意，以及 WASM、嵌入式與其他領域認證，保留為後續目標。

| 關卡 | 必要技術驗收 | 現況與剩餘工作 |
|---|---|---|
| **G1 語言穩定** | 版本化規格、支援矩陣、相容性／棄用／遷移政策與 conformance tests 相互對應；相容版本維持公開語意與 API，破壞性變更經 edition 或 major policy 處理。 | 未達。`typed-preview` 仍為 experimental；未指定 edition 的舊專案保留 legacy 行為。[語言範例](../spec/README.md#check-language-behavior)已比對直譯與兩種原生建置的結果、錯誤代碼和位置。完整穩定規格與驗收套件仍待完成。 |
| **G2 安全核心** | 一般堆積配置、字串、可成長容器、借用、析構與並行安全契約可用；正向、compile-fail、邊界及組合案例覆蓋資源生命週期。 | 未達。已提供陣列、切片、可成長向量、[文字鍵對照表](../packages/text_map/README.md)、[單值堆積配置](../packages/boxed/README.md)和[樹與圖的節點儲存](../packages/arena/README.md)。一般遞迴型別、自訂析構、儲存與回傳參照、跨執行緒所有權仍待完成。 |
| **G3 正式原生編譯** | 五平台 native 建置、執行與除錯；可用的 debug/release profile、最佳化正確性、executable／static／shared library、可重現 clean／incremental build，以及一般 hosted execution policy。規模驗收建議採用十萬行有效、非重複填充的多模組專案。 | 未達。五平台已執行 CI 所涵蓋的原生程式。完整函式庫支援、除錯的平台與資料類型覆蓋、編譯器容量及大型專案驗收仍待完成。 |
| **G4 完整 Runtime** | typed-native 檔案／二進位串流、程序、執行緒、同步、非同步 I/O、取消與資源釋放具有正式契約；HTTPS／資料庫服務通過負載測試（建議 48 小時）及逾時、取消、斷線、連線耗盡、部分寫入、重啟與正常關閉測試。 | 未達。原生程式可讀寫二進位檔案、取得獨佔鎖，並在背景預讀一般檔案。[檔案工作程序](../apps/file-worker/README.md)可同時讀取最多八個檔案並設定個別時限。[TCP 用戶端](TYPED_PROJECTS.md#connect-to-an-ipv4-server)可連線至 IPv4 位址、查詢連線結果或取消連線。Linux 可[驗證 TLS 伺服器的憑證和 IP](TYPED_PROJECTS.md#verify-a-tls-server-on-linux)。[本機伺服器](TYPED_PROJECTS.md#accept-local-tcp-connections)可用非阻塞模式接收多個連線。[計數服務](../apps/counter-service/README.md)可同時處理八個本機 HTTP 請求，拒絕舊值不符的更新，並在寫入中斷時讀回完整紀錄。Linux 可使用 [OpenSSL 3 提供 HTTPS](../apps/counter-service/README.md#use-https-on-linux)，並讓多個服務程序共用 [SQLite 交易](../apps/counter-service/README.md#use-sqlite-on-linux)。服務會重用三條唯讀連線及一條寫入連線，可[取消背景查詢](TYPED_PROJECTS.md#run-a-query-in-the-background)，並用 [`/metrics`](../apps/counter-service/README.md#inspect-activity) 查看請求與連線狀態。Linux 用戶端可[在背景查詢 DNS 並依主機名稱驗證 TLS](TYPED_PROJECTS.md#verify-a-tls-server-on-linux)。通用執行緒、一般任務取消與長時間負載驗證仍待完成。 |
| **G5 套件與建置** | 同一套設定貫通 `new → build → run → test → package`；typed dependency graph、workspace、多版本依賴、registry、鎖檔、offline/frozen/vendor、完整性驗證與 cache invalidation 可用。fixture 之外的多套件應用須完成修改模組、增量建置、測試與乾淨部署。 | 未達。支援本機相依套件、工作區、共用鎖檔、離線封裝及原生物件快取。[私有套件庫](TYPED_PROJECTS.md#private-registry-libraries)支援版本範圍、撤回版本、搜尋和鏡像。可透過 HTTPS 發布套件、下載指定版本或選取相容範圍內的最新版本、核對 SHA-256，並依鎖檔還原快取。連續建置可重用解析結果與未變動程式的型別檢查和程式碼產生結果，工作區可平行編譯多個執行檔。純量程式變動後可重用未受影響的函式型別檢查。涉及所有權的程式仍須完整檢查，大規模產物驗收仍待完成。 |
| **G6 開發工具** | LSP、formatter、test runner、debugger、版本化文件與 profiler 使用一致的專案設定；安裝、編輯、格式化、測試、除錯及效能分析可透過公開工具流程重現。 | 未達。可產生分版本的 API 文件。編輯器支援未儲存的跨檔診斷、格式化、名稱補完、跳至定義、巢狀欄位及部分泛型欄位補完。`oxid profile` 可量測執行時間、CPU 時間和記憶體峰值。Linux 可[逐一查看函式呼叫次數及耗時](TYPED_PROJECTS.md#find-where-time-is-spent)。複合值除錯、完整成員推導、語言文件按版本交付及其他平台的函式分析仍待完成。 |
| **G7 互通與遷移** | 同一份 Oxid native library 與 C、Rust、Python 實際整合；驗證 ABI、錯誤、所有權、callback、跨執行緒與資源釋放；Python native extension 可用標準方式打包，遷移工具明列不支援範圍。 | 未達。C、Rust 和 Python 可呼叫純量函式、接收錯誤和同步回呼、分批處理資料，並[保留整批結果](NATIVE_LIBRARIES.md#keep-a-batch-after-the-call)直到呼叫端釋放。CPython 擴充套件能打包為 wheel 與 sdist。[Rust 移植工具](TYPED_PROJECTS.md#convert-standalone-rust-functions)可檢查 Cargo 工作區並轉換使用 i32 和 bool 的函式、區域變數賦值、迴圈及跨檔案的私有模組函式呼叫。其他資源的跨語言所有權、從 Oxid 呼叫外部函式及相依程式碼移植仍待完成。 |
| **G8 真正自宿主** | 公開 Oxid 種子在無 Rust／Cargo、無隱藏 Rust frontend fallback 的流程中重建指定 compiler 與標準庫；C1/C2/C3 重建達到同 target 的 C2/C3 固定點，並能編譯其他合法程式。 | 未達。以 Oxid 撰寫的原生編譯器可在 Linux 重建自己的原始碼，也能使用離線種子重建。重建後的編譯器支援多模組程式與單、雙精度浮點運算，在使用 glibc 2.34 以上版本的 Linux 上可建置 [retry](../apps/retry/README.md)。完整編譯器和標準庫仍需要 Rust。完整工具鏈種子的發行與驗收尚未完成。 |
| **G9 正式應用與效能** | 下列六個應用走一般 `build/test/package` 與部署／升級流程；固定 workload 驗證正確性、壓力、恢復及效能。CPU tensor、autograd、optimizer、資料流程與 checkpoint resume 通過數值、梯度、收斂、記憶體及恢復測試。 | 未達。已加入[多維張量檢視](../apps/cpu-training/tensor/README.md#read-a-tensor-without-copying-it)、[自訂梯度](../apps/cpu-training/tensor/README.md#custom-gradients)、無梯度推論、SGD／Adam／AdamW、[雙檔平行讀取](../apps/streaming-training/README.md#train-from-two-files)與續訓；完整六應用、一般 CPU 訓練能力與對照效能 corpus 尚未完成。 |
| **G10 發布與升級** | artifacts 具有來源 provenance、摘要、簽章、平台及外部依賴清單；指定版本安裝、更新、回退與離線部署可重現，文件按版本提供。連續兩個 RC 通過全部技術關卡，核心變更後重跑受影響驗收。 | 未達。[五平台安裝驗證](https://github.com/YanagiKH/Oxid/actions/runs/49026938082)已涵蓋 0.8.0 升級至 0.9.0、拒絕損壞封裝、回退、重裝與資料保存。Linux ARM64 以固定的 0.8.0 原始碼建置舊版，其餘平台使用已發布的 0.8.0 封裝。從第二個候選版起，發布流程會核對前一版的來源與簽章，再測試升級和回退。正式版會從最近兩個連號候選版分別測試。這些測試仍待實際候選版驗證。 |

## 六個正式應用與共通驗收

應用使用公開工具與介面，與 compiler fixtures 分開維護，並保存建置、部署、排錯、至少一輪跨版本升級及回退結果。

| 應用 | 必須驗證的能力 |
|---|---|
| 原生 CLI／資料處理工具 | Unicode、二進位檔案、串流、參數、錯誤處理、跨平台交付及大於 RAM 的資料流程。 |
| HTTPS／資料庫服務 | JSON、交易、連線池、並行 I/O、觀測、正常關閉與故障恢復。 |
| 背景工作程序 | 排程、執行緒、程序控制、signal、取消、重試與長時間資源穩定性。 |
| 跨語言原生函式庫 | C／Rust／Python ABI、資料所有權、callback 與打包整合。 |
| 原生 CPU 訓練應用 | MLP 與較複雜模型的 tensor、autograd、optimizer、資料流程、收斂與 checkpoint resume。 |
| Oxid compiler／工具鏈 | 自宿主、多模組專案、可重現重建與一般開發流程。 |

每個關卡同時適用以下技術要求：

- 穩定範圍沒有已知阻斷性的錯誤編譯、soundness、資料損毀或重大安全缺陷；保留正向、compile-fail、邊界、組合、fuzz 與永久回歸測試。compiler crash 應能保留證據及縮減輸入。
- unsafe、FFI、allocator、並行 runtime 與 artifact reader 經專項檢查，支援平台執行適用的 sanitizer／動態檢查。測試結果只說明已驗證範圍，不宣稱不存在任何缺陷。
- 效能比較先確認輸出、錯誤處理與安全語意等價；固定 corpus，保留環境、有效樣本、原始數據與信賴區間。CPU 訓練另量測梯度、收斂、記憶體及 time-to-quality；最佳化維持已承諾的 bounds／overflow／ownership 規則。
- 路線圖中的效能比值仍為建議預算（proposed）：相對 Rust 的時間幾何平均 ≤ 1.25、單項 ≤ 2、峰值 RSS ≤ 1.5，以及短測試至少 30 個有效樣本。驗收前須固定 workload、平台、量測方法與採用的門檻；沒有實測結果時不標示達標。

## 證據與發布判定

| 證據範圍 | 必須記錄 | 可支持的結論 |
|---|---|---|
| 歷史 | 當時 commit、工具版本、平台、命令與結果。 | 對應舊版本及已測範圍的結果。 |
| 目前開發版本 | 實際 commit 或明確標示的 worktree、輸入身分、建置、平台、命令、完整結果與產物摘要。 | 該版本在實際執行範圍內的結果；本地結果與 hosted CI 分別記錄。 |
| RC／正式發布 | tag 與 package version、實際發布 artifacts、來源與摘要，以及對應平台的驗收結果。 | 該發布版本具體交付能力與相容性。 |

目前 CI 將 `9ff8ef90a26f003f4616838dfc186fa3bfb6845c` 的歷史認證重播與當前 compiler／專案／native 回歸分開。歷史結果維持原有來源範圍；current 結果依其實際 commit 與平台判定，不能重新發出未執行的歷史私有認證。完整說明及重現命令見 [project workflow validation](architecture/project-workflow-validation.md)。

`scripts/check_release_gates.py` 檢查技術缺口清冊及 tag／`Cargo.toml` 版本一致性；完整 G1–G10 技術驗收尚未實作並取得通過結果前，stable v1 發布保持阻擋。修改清冊狀態、列出證據檔名或單獨取得 CI 綠燈，均不代替上述驗收。打包前，GitHub Actions 會核對同一次執行的提交版本、平台、必要工作與測試結果，並保留 `release-jobs.json`。如需重試，請重新執行整個工作流程，避免沿用上次的部分結果。

原始路線圖保留為 35,028 bytes，SHA-256 `09c787fd6ffe72db1d5aa1df9c49214b3e77e760d2689fe8e5d04405fa429b09`；本頁更新不改動其內容。
