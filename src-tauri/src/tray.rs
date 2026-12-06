use tauri::menu::{Menu, MenuEvent, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::AppHandle;

use crate::log;

pub const TRAY_ID: &str = "st-hub-tray";

fn build_menu(app: &AppHandle, code: &str) -> tauri::Result<Menu<tauri::Wry>> {
    let (show_label, quit_label) = crate::locale::tray_labels(code);
    let show = tauri::menu::MenuItem::with_id(app, "tray-show", show_label, true, None::<&str>)?;
    let quit = tauri::menu::MenuItem::with_id(app, "tray-quit", quit_label, true, None::<&str>)?;
    let separator = PredefinedMenuItem::separator(app)?;
    Menu::with_items(app, &[&show, &separator, &quit])
}

fn handle_menu_event(app: &AppHandle, event: MenuEvent) {
    let ctx = crate::state::state_of(app);
    match event.id.0.as_str() {
        "tray-show" => ctx.show_window(),
        "tray-quit" => ctx.quit_app(),
        _ => {}
    }
}

pub fn create(app: &AppHandle, icon_path: Option<std::path::PathBuf>) -> tauri::Result<()> {
    let code = crate::locale::language_code();
    let menu = build_menu(app, &code)?;

    let mut builder = TrayIconBuilder::with_id(TRAY_ID)
        .menu(&menu)
        .tooltip(crate::locale::app_name())
        .show_menu_on_left_click(false)
        .on_menu_event(|app, event| handle_menu_event(app, event))
        .on_tray_icon_event(|tray, event| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = event
            {
                let app = tray.app_handle();
                crate::state::state_of(app).show_window();
            }
        });

    if let Some(path) = icon_path {
        match tauri::image::Image::from_path(&path) {
            Ok(image) => {
                builder = builder.icon(image);
            }
            Err(error) => log::warn(&format!("[tray] failed to load icon: {error}")),
        }
    }

    builder.build(app)?;
    log::info("[tray] tray icon created");
    Ok(())
}

pub fn update_menu(app: &AppHandle, code: &str) {
    let Ok(menu) = build_menu(app, code) else {
        log::warn("[tray] failed to rebuild tray menu");
        return;
    };
    if let Some(tray) = app.tray_by_id(TRAY_ID) {
        if let Err(error) = tray.set_menu(Some(menu)) {
            log::warn(&format!("[tray] failed to set menu: {error}"));
        }
    }
}
