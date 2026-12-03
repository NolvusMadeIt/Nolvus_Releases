// Nolvus Launcher: Discord sign-in, daily license, signed addon installs and updates, news. Lives in the tray.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod api;
mod auth;
mod config;
mod install;
mod license;
mod modules;
mod feedback;
mod guides;
mod repo;
mod chars;
mod collect;
mod paths;
mod secure_store;
mod selftest;
mod settings;
mod updates;
mod worker;
mod wow;

use serde_json::{json, Value};
use tauri::{AppHandle, Emitter, Manager};

fn check_game(g: &str) -> Result<(), String> { if worker::GAMES.contains(&g) { Ok(()) } else { Err("Unknown game".into()) } }

#[tauri::command]
async fn session() -> Result<Value, String> {
    if secure_store::load_token().is_none() { return Ok(json!({ "signedIn": false })); }
    match api::get("/api/me").await {
        Ok(me) => Ok(json!({ "signedIn": true, "me": me })),
        Err(e) if e == "NOT_SIGNED_IN" => Ok(json!({ "signedIn": false })),
        Err(e) => Ok(json!({ "signedIn": true, "offline": true, "error": e })),
    }
}

#[tauri::command]
async fn login(app: AppHandle) -> Result<Value, String> {
    use tauri_plugin_opener::OpenerExt;
    let app2 = app.clone();
    auth::login(move |url| app.opener().open_url(url, None::<&str>).map_err(|e| e.to_string())).await?;
    if let Some(w) = app2.get_webview_window("main") {
        let _ = w.unminimize();
        let _ = w.show();
        if w.set_focus().is_err() || !w.is_focused().unwrap_or(false) {
            let _ = w.request_user_attention(Some(tauri::UserAttentionType::Informational));
        }
    }
    worker::check_now();
    session().await
}

#[tauri::command]
async fn logout() -> Result<(), String> {
    if let Some(t) = secure_store::load_token() {
        let _ = api::client().post(format!("{}/api/auth/logout", config::API_BASE)).bearer_auth(t).send().await;
    }
    secure_store::clear_token();
    license::clear_cache();
    Ok(())
}

#[tauri::command]
fn games() -> Value {
    let s = settings::load();
    let list: Vec<Value> = worker::GAMES.iter().map(|g| {
        json!({
            "game": g,
            "detected": wow::detect(g),
            "dir": wow::game_dir(g).map(|p| p.to_string_lossy().to_string()),
            "installed": wow::installed_version(g),
            "clientVersion": wow::client_version(g),
            "playExe": s.play_exe.get(*g),
            "license": license::summary(g),
        })
    }).collect();
    json!({ "games": list, "wowRunning": wow::is_running(), "pending": worker::pending_games(), "version": env!("CARGO_PKG_VERSION") })
}

#[tauri::command]
async fn releases() -> Result<Value, String> { worker::check_releases().await }

#[tauri::command]
fn last_status() -> Value { worker::last_status() }

#[tauri::command]
async fn update(game: String) -> Result<install::InstallResult, String> {
    check_game(&game)?;
    if wow::is_running() { return Err("Close World of Warcraft first. The launcher installs the update as soon as the game is closed.".into()); }
    let r = worker::update_game(&game).await?;
    Ok(r)
}

#[tauri::command]
async fn module_get(game: String, module: String) -> Result<install::InstallResult, String> {
    check_game(&game)?;
    if wow::is_running() { return Err("Close World of Warcraft first, then get the module.".into()); }
    let r = worker::install_game(&game, Some(&module)).await?;
    let _ = worker::check_releases().await;
    Ok(r)
}

#[tauri::command]
async fn module_remove(game: String, module: String) -> Result<modules::Removed, String> {
    check_game(&game)?;
    if wow::is_running() { return Err("Close World of Warcraft first, then remove the module.".into()); }
    let r = worker::remove_module(&game, &module).await?;
    let _ = worker::check_releases().await;
    Ok(r)
}

#[tauri::command]
async fn renew_license(game: String) -> Result<Value, String> { check_game(&game)?; license::refresh(&game).await }

#[tauri::command]
async fn install_guide_group(app: AppHandle, group: String) -> Result<Value, String> {
    let r = repo::sync(&group).await?;
    let summary = repo::status(false).await;
    let _ = app.emit("nolvus://guides", json!({ "group": r.group, "title": r.title, "files": r.files, "action": r.action, "summary": summary }));
    Ok(json!({ "group": r.group, "title": r.title, "files": r.files, "removed": r.removed, "action": r.action, "summary": summary }))
}

#[tauri::command]
async fn installed_guide_groups() -> Value { repo::status(false).await }

#[tauri::command]
async fn modules(game: String) -> Result<Value, String> { check_game(&game)?; api::get(&format!("/api/modules?game={game}")).await }

#[tauri::command]
async fn feed() -> Result<Value, String> { worker::feed().await }

#[tauri::command]
fn set_game_dir(game: String, dir: String) -> Result<Value, String> {
    check_game(&game)?;
    let found = wow::normalize_game_dir(&game, &std::path::PathBuf::from(&dir))
        .ok_or_else(|| format!("That doesn't look like a WoW game folder. Pick the {} folder.", wow::folder_for(&game)))?;
    let dir = found.to_string_lossy().to_string();
    let mut s = settings::load();
    s.game_dirs.insert(game, dir);
    settings::save(&s)?;
    Ok(games())
}

#[tauri::command]
fn set_play_exe(game: String, exe: String) -> Result<Value, String> {
    check_game(&game)?;
    let p = std::path::PathBuf::from(&exe);
    if !p.is_file() || !p.extension().map(|e| e.eq_ignore_ascii_case("exe")).unwrap_or(false) { return Err("Pick an .exe file".into()); }
    let mut s = settings::load();
    s.play_exe.insert(game, exe);
    settings::save(&s)?;
    Ok(games())
}

#[tauri::command]
fn get_settings() -> Value {
    let s = settings::load();
    let c = collect::status();
    json!({ "closeToTray": s.close_to_tray, "startWithWindows": s.start_with_windows, "autoUpdate": s.auto_update, "seenNews": s.seen_news,
            "updateToasts": s.update_toasts, "toastMinutes": s.toast_minutes, "toastChoices": settings::TOAST_MINUTES,
            "collectData": s.collect_data,
            "collectStatus": { "lastUpload": c.last_upload, "npcs": c.npcs, "vendors": c.vendors, "givers": c.givers, "quests": c.quests, "error": c.error } })
}

#[tauri::command]
fn set_setting(key: String, value: Value) -> Result<Value, String> {
    let mut s = settings::load();
    match key.as_str() {
        "closeToTray" => s.close_to_tray = value.as_bool().ok_or("Bad value")?,
        "autoUpdate" => s.auto_update = value.as_bool().ok_or("Bad value")?,
        "startWithWindows" => { let on = value.as_bool().ok_or("Bad value")?; settings::apply_start_with_windows(on)?; s.start_with_windows = on; }
        "seenNews" => s.seen_news = value.as_str().unwrap_or("").chars().take(100).collect(),
        "updateToasts" => s.update_toasts = value.as_bool().ok_or("Bad value")?,
        "toastMinutes" => {
            let m = value.as_u64().or_else(|| value.as_str().and_then(|v| v.parse().ok())).ok_or("Bad value")? as u32;
            if !settings::TOAST_MINUTES.contains(&m) { return Err("Bad value".into()); }
            s.toast_minutes = m;
        }
        "collectData" => s.collect_data = value.as_bool().ok_or("Bad value")?,
        _ => return Err("Unknown setting".into()),
    }
    settings::save(&s)?;
    updates::settings_changed();
    Ok(get_settings())
}

#[tauri::command]
async fn collect_now() -> Result<Value, String> {
    let st = collect::send_new().await?;
    Ok(json!({ "lastUpload": st.last_upload, "npcs": st.npcs, "vendors": st.vendors, "givers": st.givers, "quests": st.quests, "error": st.error }))
}

/// What is waiting to be updated (the same list the Forever addon gets).
#[tauri::command]
fn pending_updates() -> Vec<updates::Item> { updates::current() }

/// Settings > Notifications > Test: shows one notification now.
#[tauri::command]
fn test_toast(app: AppHandle) {
    updates::show_toast(&app, "Nolvus Launcher", "Notifications are on. You'll see one like this while updates are waiting.");
}

/// Play: Battle.net starts the game and logs it in (--exec="launch_uid ..."). Without Battle.net,
/// the exe picked in Settings, else the game's Wow.exe. Only when the user presses Play.
#[tauri::command]
fn play(game: String) -> Result<(), String> {
    check_game(&game)?;
    let uid = if game == "forever" { "wowf" } else { "wow" };
    let (exe, args): (std::path::PathBuf, Vec<String>) = if let Some(b) = battle_net() {
        (b, vec![format!("--exec=launch_uid {uid}")])
    } else if let Some(e) = settings::load().play_exe.get(&game).cloned() {
        (std::path::PathBuf::from(e), vec![])
    } else {
        (wow::game_dir(&game).map(|d| d.join("Wow.exe")).filter(|p| p.is_file()).ok_or("Battle.net and Wow.exe were not found. Pick what Play should start in Settings.")?, vec![])
    };
    std::process::Command::new(&exe).args(&args).current_dir(exe.parent().unwrap_or(std::path::Path::new("."))).spawn().map_err(|e| e.to_string())?;
    Ok(())
}

fn battle_net() -> Option<std::path::PathBuf> {
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        if let Ok(o) = std::process::Command::new("reg").args(["query", r"HKCR\battlenet\shell\open\command", "/ve"]).creation_flags(0x0800_0000).output() {
            let t = String::from_utf8_lossy(&o.stdout);
            if let Some(i) = t.find('"') { if let Some(j) = t[i + 1..].find('"') {
                let p = std::path::PathBuf::from(&t[i + 1..i + 1 + j]);
                if p.is_file() { return Some(p); }
            } }
        }
    }
    [r"C:\Program Files (x86)\Battle.net\Battle.net.exe", r"C:\Program Files\Battle.net\Battle.net.exe"].iter().map(std::path::PathBuf::from).find(|p| p.is_file())
}

#[tauri::command]
fn local_characters() -> Value { chars::list() }

#[tauri::command]
fn open_link(url: String, app: AppHandle) -> Result<(), String> {
    use tauri_plugin_opener::OpenerExt;
    let ok = url.starts_with("https://discord.gg/") || url.starts_with("https://discord.com/invite/") || url.starts_with(&format!("{}/", config::API_BASE));
    if !ok { return Err("That link can't be opened from the launcher".into()); }
    app.opener().open_url(url, None::<&str>).map_err(|e| e.to_string())
}

/// Puts the new Nolvus.exe (signature already checked by the updater) where the running one is:
/// the running exe is renamed to .old, removed on the next start.
fn replace_self(bytes: &[u8]) -> Result<(), String> {
    if bytes.len() < 1_000_000 || &bytes[..2] != b"MZ" { return Err("The update is not a Nolvus.exe".into()); }
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let old = exe.with_extension("exe.old");
    let new = exe.with_extension("exe.new");
    std::fs::write(&new, bytes).map_err(|e| e.to_string())?;
    let _ = std::fs::remove_file(&old);
    std::fs::rename(&exe, &old).map_err(|e| { let _ = std::fs::remove_file(&new); e.to_string() })?;
    if let Err(e) = std::fs::rename(&new, &exe) { let _ = std::fs::rename(&old, &exe); return Err(e.to_string()); }
    Ok(())
}

/// Launcher self-update: signed Nolvus.exe (Ed25519, checked by the updater), swapped in place.
#[tauri::command]
async fn check_self_update(app: AppHandle, install_now: bool) -> Result<Value, String> {
    use tauri_plugin_updater::UpdaterExt;
    let token = secure_store::load_token().ok_or("NOT_SIGNED_IN")?;
    let updater = app.updater_builder()
        .header("Authorization", format!("Bearer {token}")).map_err(|e| e.to_string())?
        .build().map_err(|e| e.to_string())?;
    match updater.check().await.map_err(|e| e.to_string())? {
        None => { updates::set_launcher_update(None); Ok(json!({ "available": false })) }
        Some(u) => {
            updates::set_launcher_update(Some(u.version.clone()));
            if install_now {
                let bytes = u.download(|_, _| {}, || {}).await.map_err(|e| e.to_string())?;
                replace_self(&bytes)?;
                let exe = std::env::current_exe().map_err(|e| e.to_string())?;
                std::process::Command::new(&exe).spawn().map_err(|e| e.to_string())?;
                app.exit(0);
            }
            Ok(json!({ "available": true, "version": u.version, "notes": u.body }))
        }
    }
}

#[tauri::command]
fn wow_running() -> bool { wow::is_running() }

#[tauri::command]
fn check_now() { worker::check_now(); }

#[tauri::command]
fn quit(app: AppHandle) { app.exit(0); }

/// Opens the window (it is closed, not just hidden, while in the tray, so it uses no memory there).
pub(crate) fn show_main(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.unminimize();
        let _ = w.show();
        let _ = w.set_focus();
        return;
    }
    if let Some(cfg) = app.config().app.windows.first().cloned() {
        if let Ok(b) = tauri::WebviewWindowBuilder::from_config(app, &cfg) { let _ = b.build(); }
    }
}

fn tray(app: &tauri::App) -> tauri::Result<()> {
    use tauri::menu::{Menu, MenuItem, PredefinedMenuItem};
    use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
    let open = MenuItem::with_id(app, "open", "Open", true, None::<&str>)?;
    let check = MenuItem::with_id(app, "check", "Check for updates", true, None::<&str>)?;
    let sep = PredefinedMenuItem::separator(app)?;
    let quit = MenuItem::with_id(app, "quit", "Quit", true, None::<&str>)?;
    let menu = Menu::with_items(app, &[&open, &check, &sep, &quit])?;
    let mut b = TrayIconBuilder::with_id("nolvus").tooltip("Nolvus Launcher").menu(&menu).show_menu_on_left_click(false)
        .on_menu_event(|app, e| match e.id.as_ref() {
            "open" => show_main(app),
            "check" => worker::check_now(),
            "quit" => app.exit(0),
            _ => {}
        })
        .on_tray_icon_event(|t, e| {
            if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = e { show_main(t.app_handle()); }
        });
    if let Some(icon) = app.default_window_icon() { b = b.icon(icon.clone()); }
    b.build(app)?;
    Ok(())
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.get(1).map(|a| a == "--toast-test").unwrap_or(false) {
        std::process::exit(selftest::toast(args.get(2).map(std::path::PathBuf::from)));
    }
    if args.get(1).map(|a| a == "--send-feedback").unwrap_or(false) {
        let r = tauri::async_runtime::block_on(feedback::send_new());
        println!("{}", match &r { Ok(n) => format!("sent {n}"), Err(e) => format!("error: {e}") });
        std::process::exit(if r.is_ok() { 0 } else { 1 });
    }
    if args.get(1).map(|a| a == "--selftest").unwrap_or(false) {
        let code = selftest::run(args.get(2).map(std::path::PathBuf::from));
        std::process::exit(code);
    }
    let start_hidden = args.iter().any(|a| a == "--tray") && !args.iter().any(|a| a.starts_with("nolvus:"));

    let app = tauri::Builder::default()
        .plugin(tauri_plugin_single_instance::init(|app, _args, _cwd| show_main(app)))
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_updater::Builder::new().build())
        .invoke_handler(tauri::generate_handler![
            session, login, logout, games, releases, last_status, update, module_get, module_remove, renew_license, install_guide_group, installed_guide_groups, modules, feed,
            set_game_dir, set_play_exe, get_settings, set_setting, play, local_characters, open_link,
            check_self_update, wow_running, check_now, quit, pending_updates, test_toast, collect_now
        ])
        .setup(move |app| {
            if let Ok(e) = std::env::current_exe() { let _ = std::fs::remove_file(e.with_extension("exe.old")); }
            install::drop_old_backups();
            settings::register_shell();
            tray(app)?;
            if !start_hidden { show_main(app.handle()); }
            worker::start(app.handle().clone());
            updates::start(app.handle().clone());
            Ok(())
        })
        .build(tauri::generate_context!())
        .expect("error while starting Nolvus Launcher");

    app.run(|_app, event| {
        // Closing the window keeps the launcher in the tray unless "Close completely" is picked.
        if let tauri::RunEvent::ExitRequested { code, api, .. } = event {
            if code.is_none() && settings::load().close_to_tray { api.prevent_exit(); }
        }
    });
}
