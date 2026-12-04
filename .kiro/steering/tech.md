---
inclusion: always
---
# 技术栈与工程约定

- 前端 `ui/`：Vue 3 + TypeScript + Pinia + Vite。`npm run build` = `vue-tsc --noEmit && vite build`。
- 后端 `src-tauri/`：Tauri 2、Tokio、Reqwest、Axum（仅 Mock）、rusqlite（bundled，WAL + 外键）、hdrhistogram、keyring、zeroize。
- 前端操作只走 `invoke('dispatch', { action, payload })`；压测实时帧走 Tauri Event 单向推送；不开管理 HTTP 端口。
- Rust 业务逻辑放在与 Tauri 无关的 `Core`（`src-tauri/src/core`），`dispatch` 是它的薄入口，这样 `cargo test` 能用真实 SQLite 与真实 Axum/Reqwest 验证。
- 数据目录：发布版 `exe 目录\data\apistein.sqlite3`；调试版 `%LOCALAPPDATA%\APIstein-dev\data`；环境变量 `APISTEIN_DATA_DIR` 可覆盖（测试用）。
- 验收命令：`cd src-tauri; cargo check; cargo test`，`cd ui; npm run build`。
- 13px 桌面密度；路径、状态码、耗时用等宽字体 + `tabular-nums`；默认主题 `glacier`，另有 `aurora`、`sapphire`。
