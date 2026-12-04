pub mod core;

use core::util::AppError;
use core::Core;
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::Arc;
use tauri::{Emitter, Manager, WindowEvent};
use tauri_plugin_dialog::DialogExt;

struct AppState {
    core: Arc<Core>,
}

fn resolve_data_dir() -> PathBuf {
    if let Ok(d) = std::env::var("APISTEIN_DATA_DIR") {
        if !d.trim().is_empty() {
            return PathBuf::from(d);
        }
    }
    if cfg!(debug_assertions) {
        let base = std::env::var("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(|_| std::env::temp_dir());
        return base.join("APIstein-dev").join("data");
    }
    // Release: prefer `<exe dir>\data` (portable). When that location is read-only (for example
    // Program Files), fall back to `%LOCALAPPDATA%\APIstein\data`.
    let local = std::env::var("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(|_| std::env::temp_dir()).join("APIstein").join("data");
    match std::env::current_exe().ok().and_then(|p| p.parent().map(|d| d.join("data"))) {
        Some(beside_exe) => {
            let (dir, fell_back) = core::util::choose_data_dir(&beside_exe, &local);
            if fell_back {
                eprintln!("APIstein: {} is not writable, using {}", beside_exe.display(), dir.display());
            }
            dir
        }
        None => local,
    }
}

async fn pick(app: &tauri::AppHandle, kind: &str, title: &str, exts: Vec<String>, default_name: &str) -> Option<PathBuf> {
    let app = app.clone();
    let kind = kind.to_string();
    let title = title.to_string();
    let default_name = default_name.to_string();
    tauri::async_runtime::spawn_blocking(move || {
        let mut b = app.dialog().file().set_title(title);
        if !exts.is_empty() {
            let refs: Vec<&str> = exts.iter().map(|s| s.as_str()).collect();
            b = b.add_filter("Supported files", &refs);
        }
        let res = match kind.as_str() {
            "dir" => b.blocking_pick_folder(),
            "save" => b.set_file_name(default_name).blocking_save_file(),
            _ => b.blocking_pick_file(),
        };
        res.and_then(|p| p.into_path().ok())
    })
    .await
    .ok()
    .flatten()
}

#[tauri::command]
async fn dispatch(app: tauri::AppHandle, state: tauri::State<'_, AppState>, action: String, payload: Option<Value>) -> Result<Value, AppError> {
    let payload = payload.unwrap_or(Value::Null);
    let core = state.core.clone();
    match action.as_str() {
        "ai.pickCodeSource" => {
            let mode = core::util::s_or(&payload, "mode", "dir").to_string();
            let path = if mode == "files" { pick(&app, "file", "Select source files", vec!["java".into(), "json".into(), "yaml".into(), "yml".into(), "md".into(), "txt".into()], "").await } else { pick(&app, "dir", "Select a code directory", vec![], "").await };
            Ok(json!({"paths": path.map(|p| vec![p.to_string_lossy().to_string()]).unwrap_or_default()}))
        }
        "app.pickFile" => {
            let exts: Vec<String> = core::util::arr(&payload, "exts").iter().filter_map(|v| v.as_str().map(String::from)).collect();
            let path = pick(&app, "file", core::util::s_or(&payload, "title", "Select a file"), exts, "").await;
            Ok(json!({"path": path.map(|p| p.to_string_lossy().to_string())}))
        }
        "app.saveText" => {
            let name = core::util::s_or(&payload, "filename", "export.txt").to_string();
            let content = core::util::s_or(&payload, "content", "").to_string();
            let ext = std::path::Path::new(&name).extension().map(|e| e.to_string_lossy().to_string()).into_iter().collect::<Vec<_>>();
            match pick(&app, "save", "Save file", ext, &name).await {
                Some(p) => {
                    std::fs::write(&p, content.as_bytes()).map_err(AppError::from)?;
                    Ok(json!({"path": p.to_string_lossy()}))
                }
                None => Ok(json!({"path": null})),
            }
        }
        "app.saveBase64" => {
            let name = core::util::s_or(&payload, "filename", "export.png").to_string();
            let data = core::util::s_or(&payload, "base64", "").to_string();
            let ext = std::path::Path::new(&name).extension().map(|e| e.to_string_lossy().to_string()).into_iter().collect::<Vec<_>>();
            use base64::Engine;
            let bytes = base64::engine::general_purpose::STANDARD.decode(data.as_bytes()).map_err(|e| AppError::bad(e.to_string()))?;
            match pick(&app, "save", "Save file", ext, &name).await {
                Some(p) => {
                    std::fs::write(&p, bytes).map_err(AppError::from)?;
                    Ok(json!({"path": p.to_string_lossy()}))
                }
                None => Ok(json!({"path": null})),
            }
        }
        "capture.window" => {
            let w = app.get_webview_window("main").ok_or_else(|| AppError::internal("main window not found"))?;
            core::capture::capture_window(&w)
        }
        _ => core.dispatch(&action, payload).await,
    }
}

pub fn run() {
    tauri::Builder::default()
        .plugin(tauri_plugin_dialog::init())
        .setup(|app| {
            let handle = app.handle().clone();
            let emit: core::Emitter = Arc::new(move |event: &str, payload: Value| {
                let _ = handle.emit(event, payload);
            });
            let core = Core::open(resolve_data_dir(), emit).map_err(|e| format!("failed to open the database: {}", e))?;
            app.manage(AppState { core });
            Ok(())
        })
        .on_window_event(|window, event| {
            if let WindowEvent::CloseRequested { api, .. } = event {
                api.prevent_close();
                let app = window.app_handle().clone();
                tauri::async_runtime::spawn(async move {
                    let core = app.state::<AppState>().core.clone();
                    core.shutdown().await;
                    app.exit(0);
                });
            }
        })
        .invoke_handler(tauri::generate_handler![dispatch])
        .run(tauri::generate_context!())
        .expect("error while running APIstein");
}
