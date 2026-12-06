use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::atomic::Ordering;
use std::sync::Arc;
use tauri::webview::{NewWindowResponse, PageLoadEvent};
use tauri::{Manager, WebviewUrl, WebviewWindowBuilder, WindowEvent};
use tauri_plugin_dialog::DialogExt;

mod api;
mod game;
mod host;
mod locale;
mod log;
mod paths;
mod process;
mod state;
mod steam;
mod store;
mod tray;
mod vdf;

use state::AppCtx;

const INJECT_JS: &str = include_str!("inject.js");
const DEFAULT_WIDTH: f64 = 1160.0;
const DEFAULT_HEIGHT: f64 = 700.0;
const MIN_WIDTH: f64 = 800.0;
const MIN_HEIGHT: f64 = 500.0;

fn main() {
    tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, argv, _cwd| {
            log::info("[hub] second instance started, focusing existing window");
            if let Some(ctx) = app.try_state::<AppCtx>() {
                let ctx = ctx.inner().clone();
                ctx.set_protocol_from_args(&argv);
                if ctx.passed_checks.load(Ordering::SeqCst) {
                    if let Some(url) = ctx.protocol() {
                        ctx.handle_protocol(&url);
                    }
                }
                ctx.show_window();
            } else if let Some(window) = app.get_webview_window("main") {
                let _ = window.show();
                let _ = window.set_focus();
            }
        }))
        .plugin(tauri_plugin_dialog::init())
        .setup(setup)
        .invoke_handler(tauri::generate_handler![
            ipc_invoke,
            ipc_send,
            toggle_fullscreen
        ])
        .run(tauri::generate_context!())
        .expect("error while running Shinri Hub");
}

fn setup(app: &mut tauri::App) -> Result<(), Box<dyn std::error::Error>> {
    log::init();

    let store = Arc::new(store::Store::load());

    let language_ok = store
        .get_string("language")
        .map(|value| locale::is_supported(&value))
        .unwrap_or(false);
    if !language_ok {
        store.set("language", Value::String(locale::language_code()));
    }

    let region_ok = store
        .get_string("region")
        .map(|value| matches!(value.as_str(), "cis" | "eu"))
        .unwrap_or(false);
    if !region_ok {
        let region = api::detect_region_blocking();
        store.set("region", Value::String(region));
    }

    let exe_dir = std::env::current_exe()
        .ok()
        .and_then(|path| path.parent().map(|dir| dir.to_path_buf()));
    let resource_dir = app.path().resource_dir().ok();
    let box_path = paths::find_box(exe_dir.as_deref(), resource_dir.as_deref());
    match &box_path {
        Some(path) => log::info(&format!("[hub] shinri.box at {}", path.display())),
        None => log::warn("[hub] host.shinri.box not found"),
    }

    let argv: Vec<String> = std::env::args().collect();
    let ctx = AppCtx {
        app: app.handle().clone(),
        store,
        api: Arc::new(api::Api::new()),
        game: Arc::new(game::GameManager::new()),
        window: Arc::new(std::sync::Mutex::new(None)),
        tray_ok: Arc::new(std::sync::atomic::AtomicBool::new(false)),
        passed_checks: Arc::new(std::sync::atomic::AtomicBool::new(false)),
        protocol: Arc::new(std::sync::Mutex::new(find_protocol(&argv))),
        box_path,
    };
    app.manage(ctx.clone());

    let window = build_window(app, &ctx)?;
    {
        let mut slot = ctx.window.lock().unwrap();
        *slot = Some(window.clone());
    }

    window.on_window_event({
        let ctx = ctx.clone();
        move |event| match event {
            WindowEvent::CloseRequested { api, .. } => {
                api.prevent_close();
                ctx.close_requested();
            }
            WindowEvent::Resized(_) => ctx.save_window_bounds(),
            _ => {}
        }
    });

    match tray::create(app.handle(), paths::icon_path(exe_dir.as_deref(), resource_dir.as_deref()))
    {
        Ok(()) => {
            ctx.tray_ok.store(true, Ordering::SeqCst);
        }
        Err(error) => {
            log::error(&format!("[tray] failed to create tray: {error}"));
        }
    }

    ctx.game.scan(&ctx, false);
    log::info("[hub] ready");
    Ok(())
}

fn find_protocol(argv: &[String]) -> Option<String> {
    argv.iter()
        .find(|arg| arg.starts_with("st://"))
        .cloned()
}

fn build_window(
    app: &mut tauri::App,
    ctx: &AppCtx,
) -> tauri::Result<tauri::WebviewWindow> {
    let (mut width, mut height) = match ctx.store.get("windowBounds") {
        Value::Object(map) => (
            map.get("width")
                .and_then(Value::as_u64)
                .unwrap_or(DEFAULT_WIDTH as u64) as f64,
            map.get("height")
                .and_then(Value::as_u64)
                .unwrap_or(DEFAULT_HEIGHT as u64) as f64,
        ),
        _ => (DEFAULT_WIDTH, DEFAULT_HEIGHT),
    };
    width = width.max(MIN_WIDTH);
    height = height.max(MIN_HEIGHT);

    let fullscreen = ctx.store.get_bool("windowFullScreen").unwrap_or(false);

    let icon = paths::icon_path(
        std::env::current_exe()
            .ok()
            .and_then(|path| path.parent().map(|dir| dir.to_path_buf()))
            .as_deref(),
        app.path().resource_dir().ok().as_deref(),
    );

    let ctx_page = ctx.clone();
    let mut builder = WebviewWindowBuilder::new(
        app,
        "main",
        WebviewUrl::App("index.html".into()),
    )
    .title(locale::app_name())
    .inner_size(width, height)
    .min_inner_size(MIN_WIDTH, MIN_HEIGHT)
    .decorations(false)
    .resizable(true)
    .fullscreen(fullscreen)
    .visible(false)
    .initialization_script(INJECT_JS)
    .on_navigation(is_local_url)
    .on_new_window(|url, _| {
        if matches!(url.scheme(), "http" | "https") {
            if let Err(error) = open::that(url.as_str()) {
                log::warn(&format!("[hub] failed to open {url}: {error}"));
            }
        }
        NewWindowResponse::Deny
    })
    .on_page_load(move |window, payload| {
        if payload.event() == PageLoadEvent::Finished {
            log::info("[hub] page loaded, showing window");
            let _ = window.show();
            let _ = window.set_focus();
            ctx_page.emit_args("hubWindowVisible", vec![json!(true)]);
            maybe_autolaunch(&ctx_page);
        }
    });

    if let Some(path) = icon.as_ref() {
        match tauri::image::Image::from_path(path) {
            Ok(image) => builder = builder.icon(image)?,
            Err(error) => log::warn(&format!("[hub] window icon failed: {error}")),
        }
    }

    builder.build()
}

fn is_local_url(url: &tauri::Url) -> bool {
    match url.scheme() {
        "tauri" | "file" => true,
        "http" | "https" => matches!(url.host_str(), Some("tauri.localhost")),
        _ => false,
    }
}

/* ------------------------------------------------------------------ IPC -- */

#[tauri::command]
async fn ipc_invoke(
    app: tauri::AppHandle,
    channel: String,
    args: Vec<Value>,
) -> Result<Value, String> {
    log::info(&format!("[ipc] invoke {channel} {}", short(&args)));
    let ctx = state::state_of(&app).inner().clone();
    let result = dispatch(&ctx, &channel, &args).await;
    if let Err(error) = &result {
        log::error(&format!("[ipc] {channel} failed: {error}"));
    }
    result
}

fn short(args: &[Value]) -> String {
    let text = Value::Array(args.to_vec()).to_string();
    if text.len() > 200 {
        format!("{}…", &text[..200])
    } else {
        text
    }
}

/// Debug helper: `ST_AUTOLAUNCH=1 ./shinri-hub` starts the game automatically
/// a few seconds after the window is ready, used to verify the launch flow.
fn maybe_autolaunch(ctx: &AppCtx) {
    let enabled = matches!(
        std::env::var("ST_AUTOLAUNCH").as_deref(),
        Ok("1") | Ok("true")
    );
    if !enabled {
        return;
    }
    log::info("[hub] ST_AUTOLAUNCH enabled, starting game in 3s");
    let ctx = ctx.clone();
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_secs(3));
        match ctx.game.start_process(&ctx) {
            Ok(()) => log::info("[autolaunch] started"),
            Err(error) => log::error(&format!("[autolaunch] {error}")),
        }
    });
}

#[tauri::command]
fn ipc_send(app: tauri::AppHandle, channel: String, args: Vec<Value>) {
    log::info(&format!("[ipc] send {channel} {}", short(&args)));
    let ctx = state::state_of(&app).inner().clone();
    match channel.as_str() {
        "window-control" => match args.first().and_then(Value::as_str) {
            Some("close") => ctx.close_requested(),
            Some("minimize") => ctx.minimize_window(),
            Some("quit") => ctx.quit_app(),
            other => log::warn(&format!("[ipc] unknown window-control {other:?}")),
        },
        other => log::warn(&format!("[ipc] unknown send channel {other}")),
    }
}

#[tauri::command]
fn toggle_fullscreen(app: tauri::AppHandle) {
    state::state_of(&app).toggle_fullscreen();
}

async fn dispatch(ctx: &AppCtx, channel: &str, args: &[Value]) -> Result<Value, String> {
    match channel {
        "store" => store_call(ctx, args),

        "localeChanged" => {
            ctx.rebuild_tray_menu();
            Ok(Value::Null)
        }

        "openDialog" => {
            let options = args.first().cloned().unwrap_or(Value::Null);
            let ctx = ctx.clone();
            let value = tauri::async_runtime::spawn_blocking(move || {
                open_dialog_blocking(&ctx, &options)
            })
            .await
            .map_err(|error| error.to_string())?;
            Ok(value)
        }

        "createShortcut" => {
            let target = args
                .first()
                .and_then(Value::as_str)
                .unwrap_or("Desktop")
                .to_string();
            let ctx = ctx.clone();
            tauri::async_runtime::spawn_blocking(move || {
                create_shortcut(&ctx, &target)
            })
                .await
                .map_err(|error| error.to_string())?
                .map_err(|error: std::io::Error| error.to_string())?;
            Ok(Value::Null)
        }

        "openLogsFolder" => {
            let dir = paths::logs_dir();
            std::fs::create_dir_all(&dir).map_err(|error| error.to_string())?;
            open::that(&dir).map_err(|error| error.to_string())?;
            Ok(json!(dir.to_string_lossy()))
        }

        "openHostFolder" => {
            let fallback = args
                .first()
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let target = open_host_folder(ctx, fallback)?;
            Ok(json!(target.to_string_lossy()))
        }

        "getAppVersion" => Ok(json!(env!("CARGO_PKG_VERSION"))),

        "getProtocol" => Ok(ctx
            .protocol()
            .map(Value::String)
            .unwrap_or(Value::Null)),

        "handleProtocol" => {
            if let Some(url) = args.first().and_then(Value::as_str) {
                ctx.handle_protocol(url);
            }
            Ok(Value::Null)
        }

        "passedChecks" => {
            ctx.set_passed_checks();
            Ok(Value::Null)
        }

        "checkRequirements" => Ok(requirements_failure()),

        "findSteam" => Ok(crate::steam::find_steam(&ctx.store)
            .map(|path| json!(path.to_string_lossy()))
            .unwrap_or(Value::Null)),

        "isSteamDirectory" => Ok(json!(
            args.first()
                .and_then(Value::as_str)
                .map(|path| crate::steam::is_steam_directory(std::path::Path::new(path)))
                .unwrap_or(false)
        )),

        "findGmod" => Ok(crate::steam::find_gmod(&ctx.store)
            .map(|path| json!(path.to_string_lossy()))
            .unwrap_or(Value::Null)),

        "isGmodDirectory" => Ok(json!(
            args.first()
                .and_then(Value::as_str)
                .map(|path| crate::steam::is_gmod_directory(std::path::Path::new(path)))
                .unwrap_or(false)
        )),

        "getGmodPid" => Ok(json!(ctx.game.get_pid())),

        "startGmod" => {
            let ctx = ctx.clone();
            let game = ctx.game.clone();
            let result = tauri::async_runtime::spawn_blocking(move || {
                game.start_process(&ctx)
            })
            .await
            .map_err(|error| error.to_string())?;
            result.map(|()| Value::Null)
        }

        "cancelGmodLaunch" => {
            ctx.game.cancel_launch();
            Ok(Value::Null)
        }

        "checkStApiHealth" => {
            let region = current_region(ctx);
            let base = ctx.api.check_health(&region).await;
            Ok(base.map(Value::String).unwrap_or(Value::Null))
        }

        "stApiGet" => {
            let region = current_region(ctx);
            let path = args.first().and_then(Value::as_str).unwrap_or("");
            let value = ctx.api.get(&region, path).await;
            Ok(value.unwrap_or(Value::Null))
        }

        "isHubWindowVisible" => Ok(json!(
            ctx.window()
                .and_then(|window| window.is_visible().ok())
                .unwrap_or(false)
        )),

        "isHubFullScreen" => Ok(json!(
            ctx.window()
                .and_then(|window| window.is_fullscreen().ok())
                .unwrap_or(false)
        )),

        other => {
            log::warn(&format!("[ipc] unknown channel {other}"));
            Err(format!("unknown channel: {other}"))
        }
    }
}

fn current_region(ctx: &AppCtx) -> String {
    ctx.store
        .get_string("region")
        .filter(|value| matches!(value.as_str(), "cis" | "eu"))
        .unwrap_or_else(|| "cis".to_string())
}

fn store_call(ctx: &AppCtx, args: &[Value]) -> Result<Value, String> {
    let action = args.first().and_then(Value::as_str).unwrap_or("");
    match action {
        "get" => {
            let key = args.get(1).and_then(Value::as_str).unwrap_or("");
            Ok(ctx.store.get(key))
        }
        "set" => {
            let key = args
                .get(1)
                .and_then(Value::as_str)
                .unwrap_or("")
                .to_string();
            let value = args.get(2).cloned().unwrap_or(Value::Null);
            if key.is_empty() {
                return Ok(Value::Null);
            }
            let region_changed = key == "region" && ctx.store.get("region") != value;
            ctx.store.set(&key, value);
            if region_changed {
                ctx.api.reset();
                let ctx = ctx.clone();
                tauri::async_runtime::spawn(async move {
                    let region = current_region(&ctx);
                    let base = ctx.api.check_health(&region).await;
                    ctx.emit_api_base(base);
                });
            }
            Ok(Value::Null)
        }
        _ => Ok(Value::Null),
    }
}

fn requirements_failure() -> Value {
    if std::env::consts::ARCH == "x86_64" {
        return Value::Null;
    }
    json!({
        "code": "OS_ARCH",
        "os": "x32",
        "cpu": if cfg!(target_arch = "x86_64") { "x64" } else { "x32" }
    })
}

fn open_dialog_blocking(ctx: &AppCtx, options: &Value) -> Value {
    let properties = options.get("properties").and_then(Value::as_array);
    let open_directory = properties
        .map(|list| {
            list.iter()
                .any(|item| item.as_str() == Some("openDirectory"))
        })
        .unwrap_or(false);
    let default_path = options
        .get("defaultPath")
        .and_then(Value::as_str)
        .filter(|path| !path.is_empty());

    let mut builder = ctx.app.dialog().file();
    if let Some(path) = default_path {
        builder = builder.set_directory(path);
    }

    let picked = if open_directory {
        builder.blocking_pick_folder()
    } else {
        builder.blocking_pick_file()
    };

    match picked.and_then(|path| path.as_path().map(|p| p.to_path_buf())) {
        Some(path) => json!({ "canceled": false, "filePaths": [path.to_string_lossy()] }),
        None => json!({ "canceled": true, "filePaths": [] }),
    }
}

fn open_host_folder(ctx: &AppCtx, fallback: bool) -> Result<PathBuf, String> {
    let gmod = ctx
        .store
        .get_string("gmodPath")
        .filter(|value| !value.is_empty())
        .ok_or("HOST_FOLDER_MISSING")?;
    let gmod = PathBuf::from(gmod);
    if !gmod.is_dir() {
        return Err("HOST_FOLDER_MISSING".to_string());
    }
    let host = paths::host_dir_for_gmod(&gmod);
    let target = if host.is_dir() {
        host
    } else if fallback {
        gmod
    } else {
        return Err("HOST_FOLDER_MISSING".to_string());
    };
    open::that(&target).map_err(|error| error.to_string())?;
    Ok(target)
}

fn create_shortcut(ctx: &AppCtx, target: &str) -> std::io::Result<()> {
    let base = if target == "Desktop" {
        locale::desktop_dir()
    } else {
        paths::home_dir()
    };
    std::fs::create_dir_all(&base)?;

    let language = ctx
        .store
        .get_string("language")
        .filter(|value| locale::is_supported(value))
        .unwrap_or_else(locale::language_code);
    let name = locale::app_name();
    let comment = locale::shortcut_description(&language);
    let executable = std::env::current_exe()?;

    let mut lines = vec![
        "[Desktop Entry]".to_string(),
        "Type=Application".to_string(),
        format!("Name={name}"),
        format!("Comment={comment}"),
        format!("Exec=\"{}\" %U", executable.to_string_lossy()),
        "Terminal=false".to_string(),
        "StartupNotify=true".to_string(),
        "Categories=Game;".to_string(),
        "MimeType=x-scheme-handler/st;".to_string(),
        format!("StartupWMClass={name}"),
    ];
    if let Some(icon) = paths::icon_path(None, None) {
        lines.push(format!("Icon={}", icon.display()));
    }

    let path = base.join(format!("{name}.desktop"));
    std::fs::write(&path, format!("{}\n", lines.join("\n")))?;

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(&path, std::fs::Permissions::from_mode(0o755));
    }

    log::info(&format!("[shortcut] wrote {}", path.display()));
    Ok(())
}
