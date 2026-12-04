# APIstein v2.0

APIstein is a local-first desktop workbench for API debugging, history replay and Mock servers. It runs on Windows x64, keeps everything in a local SQLite file, and works without an account, a network connection or an AI model key.

APIstein was built from scratch with Kiro using an existing technical specification and an interaction prototype. The [project spec](.kiro/specs/apistein-v2/requirements.md) covers FR-01 through FR-73.

## What you can do

| Area | Capability |
| --- | --- |
| Import | OpenAPI 3.x / Swagger 2.0 (file, URL, pasted text), read-only Java / Spring Boot source scan with a confirmation card, Postman collections, cURL, Markdown / text documents, screenshots (needs a vision model) |
| Catalog | Generated requests with realistic bodies, assertions and starter anomaly cases, three-state merge on re-import that keeps your assertions, auth, anomaly matrix and stress settings |
| Debugger | Params / Headers (inherited vs custom) / Auth / Body / assertions / extractors, drafts that survive navigation, `Ctrl+S`, `Ctrl+Enter`, `Ctrl+K`, folder batch runner |
| Mock | Multi-port Axum servers, AND/OR rule chains, `{{req.*}}` / `{{$uuid}}` templates, slow and fault presets (one-shot 503 fires once under concurrency), proxy pass-through, LAN sharing guarded by `X-APIstein-Mock-Key` |
| Anomaly tests | Matrix derived locally as Patch overrides, CSV / JSON case import, four built-in fuzz dictionaries plus `.txt`, concurrent idempotency with a Tokio barrier, verdicts per case |
| Stress tests | Constant / ramp / spike VU models, QPS cap, HDR percentiles, shared datasets with four consumption strategies, streamed >5 MiB files, in-memory login token pool, safety confirmation, 1-second circuit breaker |
| Observability | Dual-axis QPS / error curve, status ring, latency histogram, slow-endpoint board, click-through drill-down to a single redacted call, batch comparison and Markdown report |
| History | Immutable redacted snapshots, filters, replay, load-into-canvas, archive, convert to Mock |
| Settings | Seven categories: models (keys in the OS credential store), memory, environments, network / SSL / proxy, stress guard, storage / Git sync, appearance / language / shortcuts |
| Extras | AI copilot with schema-validated diffs, local fallbacks and two-level memory (long-term entries persist and export to `memory.md`; short-term session memory and the last 6 dialogue rounds live for one run and are dropped on exit, on "Clear current session" or when the switch is turned off), screenshot annotator with real pixel mosaic, zh-CN / en-US switching, three themes |

## Try the Windows demo

1. Extract the Windows x64 release ZIP and open `APIstein.exe`. To switch to English, click the language indicator at the bottom of the window.
2. In **Agent → OpenAPI / Swagger**, choose the bundled [fictional order specification](fixtures/orders.openapi.json). Keep the five endpoints and the linked local Mock selected.
3. Click **Build offline (0 tokens)**, review the changes, and confirm. The app starts the Mock on your computer.
4. Under **APIs**, send **Buyer login**, then **Create order**. The order request returns HTTP 201.
5. Close and reopen the app. Turn the order service back on under **Mock**, open the original **Create order** entry in **History**, and click **Replay**. The result shows HTTP 201 and a new history entry.

## Drag and drop

Drop a local item anywhere on the window while the Agent import page is open (or from any page: the app switches to it). The import card is highlighted while you drag.

- A **directory** switches to "Local code directory", fills the path and runs only the read-only probe. You see the confirmation card (framework, excluded gateways, blocked secret patterns). Nothing is read until you press confirm, and the engine refuses `ai.scanCode` without `confirmed: true`.
- An **OpenAPI** file (`.json`, `.yaml`, `.yml`) switches to the OpenAPI tab, fills the path and parses it. A **Postman** collection (`.json`) and a **Markdown / text** document (`.md`, `.txt`) do the same on their tabs.
- Only the first dropped item is used. Other file types are rejected with a message.

## Security model

- API keys, secret environment values, auth tokens and the LAN key live in Windows Credential Manager (`keyring`). SQLite stores only `keyring:` references.
- History, Mock logs, LLM prompts and Git sync files go through one redaction layer (`Authorization`, `Cookie`, `Set-Cookie`, `X-Api-Key`, `X-Token`, secret values, sensitive dataset columns, plus your own header list).
- The stress token pool is memory only (`Zeroizing<String>`) and is wiped when a run ends.
- The UI talks to Rust only through `invoke('dispatch')`. No management HTTP port exists. Mock listeners bind `127.0.0.1` unless LAN sharing is on, and sharing is switched off on every start and exit.
- Source scans are read-only, exclude gateways, build output, tests and secret files, and `ai.scanCode` refuses to run without `confirmed: true`.

## Build and test

Requirements: Windows x64, Rust stable (MSVC), Node 20+, WebView2 runtime.

```powershell
cd src-tauri; cargo check; cargo test
cd ui;        npm install; npm run build        # vue-tsc --noEmit && vite build
cd ui;        npm run check:i18n                # every t('key') exists in zh-CN and en-US
# desktop build (from the repository root)
ui\node_modules\.bin\tauri.cmd build --no-bundle   # exe in src-tauri\target\release (or CARGO_TARGET_DIR)
```

End-to-end tests drive the real executable through WebView2 remote debugging (Playwright CDP) and read SQLite directly:

```powershell
cd e2e; npm install
node --experimental-sqlite golden.mjs   # import -> Mock -> send -> redacted history -> restart -> replay
node --experimental-sqlite full.mjs     # every major view
# set EXE=... and DATA=... to point at another build / data directory
```

## Data location

The release build stores data in `data\apistein.sqlite3` next to the exe (datasets in `data\datasets`, upgrade backups in `data\backups`). At start it creates and deletes a probe file there; if the folder is not writable (for example under `Program Files`) it falls back to `%LOCALAPPDATA%\APIstein\data`. Settings > Storage shows the path in use. Debug builds use `%LOCALAPPDATA%\APIstein-dev\data`. `APISTEIN_DATA_DIR` overrides all of these.

## Repository layout

```
ui/            Vue 3 + TypeScript + Pinia + Vite front end
src-tauri/     Tauri 2 shell + Rust engine (src/core: db, mock, http, stress, dataset, scanner, llm ...)
fixtures/      Fictional order service: OpenAPI spec, Java repo, CSV / TXT / Postman / cURL samples
e2e/           Playwright-over-CDP tests for the packaged app
.kiro/         Specs (requirements, design, tasks), steering and hooks used to build this
```

## Known limits

See "Pending verification" in `.kiro/specs/apistein-v2/tasks.md`. In short: real OS-level drag-and-drop is not automated (the e2e test emits the same Tauri drag-drop events at the JS boundary), native file dialogs and LAN access from a second machine are not automated, real model providers were exercised only through a local OpenAI-compatible stub, and streamed CSV rows cannot contain line breaks inside quoted cells.

## How Kiro was used

The Kiro spec links the original requirements to [design decisions](.kiro/specs/apistein-v2/design.md) and [implementation tasks and test results](.kiro/specs/apistein-v2/tasks.md). For example, the order demo above exercises the requirement to replay a saved request after a restart. The [steering files](.kiro/steering) record project conventions, and the [hook definitions](.kiro/hooks) cover redaction, language keys, and requirements coverage.
