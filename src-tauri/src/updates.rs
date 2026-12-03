//! Pending updates: the list the Forever addon reads at login or /reload (one line in the license slot file),
//! and the desktop reminder toast that repeats while updates are waiting.
use serde::Serialize;
use serde_json::Value;
use std::path::Path;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, OnceLock};
use tauri::AppHandle;

#[derive(Serialize, Clone, PartialEq, Debug)]
pub struct Item {
    /// "addon", "plugin", "module" or "launcher"
    pub kind: String,
    pub name: String,
    /// Addon folder (empty for the launcher)
    pub folder: String,
    pub game: String,
    pub have: String,
    pub new: String,
}

fn list() -> &'static Mutex<Vec<Item>> { static L: OnceLock<Mutex<Vec<Item>>> = OnceLock::new(); L.get_or_init(|| Mutex::new(Vec::new())) }
fn launcher_new() -> &'static Mutex<Option<String>> { static L: OnceLock<Mutex<Option<String>>> = OnceLock::new(); L.get_or_init(|| Mutex::new(None)) }
static ROUND_BUSY: AtomicBool = AtomicBool::new(false);

pub fn current() -> Vec<Item> { list().lock().map(|l| l.clone()).unwrap_or_default() }
pub fn set_round_busy(on: bool) { ROUND_BUSY.store(on, Ordering::SeqCst); }
pub fn set_launcher_update(v: Option<String>) {
    let v = v.filter(|v| crate::worker::newer(v, env!("CARGO_PKG_VERSION")));
    if let Ok(mut l) = launcher_new().lock() { *l = v; }
}

fn clean(s: &str, max: usize) -> String {
    s.chars().filter(|c| c.is_ascii_alphanumeric() || " ._-+()&'".contains(*c)).take(max).collect::<String>().trim().to_string()
}

/// What is waiting, from a check_releases() result: every folder of a newer signed build that differs from
/// what is installed (only for games where Nolvus Guides is installed), plus the launcher itself.
pub fn build(st: &Value, launcher: Option<&str>) -> Vec<Item> {
    let mut out = Vec::new();
    for g in crate::worker::GAMES {
        let s = &st[g];
        if !(s["available"] == true && s["newer"] == true && s["installed"].is_string()) { continue; }
        let build_v = s["version"].as_str().unwrap_or("");
        for f in s["folders"].as_array().map(|a| a.as_slice()).unwrap_or(&[]) {
            if f["state"].as_str().unwrap_or("ok") == "ok" { continue; }
            if f["wanted"] == false { continue; }
            let optional = f["optional"] == true;
            if optional && !f["installed"].is_string() { continue; }
            let folder = clean(f["name"].as_str().unwrap_or(""), 64);
            if folder.is_empty() { continue; }
            let title = f["title"].as_str().filter(|t| !t.trim().is_empty()).unwrap_or(&folder).to_string();
            let new = f["version"].as_str().filter(|v| !v.is_empty()).unwrap_or(build_v);
            out.push(Item {
                kind: if crate::config::MAIN_FOLDERS.contains(&folder.as_str()) { "addon".into() } else if optional { "module".into() } else { "plugin".into() },
                name: clean(&title, 48), folder, game: g.to_string(),
                have: clean(f["installed"].as_str().unwrap_or(""), 20), new: clean(new, 20),
            });
        }
    }
    if let Some(v) = launcher {
        out.push(Item { kind: "launcher".into(), name: "Nolvus Launcher".into(), folder: String::new(), game: String::new(),
            have: env!("CARGO_PKG_VERSION").into(), new: clean(v, 20) });
    }
    out.truncate(40);
    out
}

fn lua_s(s: &str) -> String { format!("\"{}\"", s.replace('\\', "").replace('"', "")) }

/// The one Lua line that hands the list to the addon, or None when nothing is waiting (the line is removed).
pub fn slot_line(items: &[Item], game: &str, at: i64) -> Option<String> {
    let mine: Vec<&Item> = items.iter().filter(|i| i.game == game || i.kind == "launcher").collect();
    if mine.is_empty() { return None; }
    let rows: Vec<String> = mine.iter().map(|i| format!("{{ k = {}, n = {}, f = {}, h = {}, v = {} }}",
        lua_s(&i.kind), lua_s(&i.name), lua_s(&i.folder), lua_s(&i.have), lua_s(&i.new))).collect();
    Some(format!("{}{{ at = {}, items = {{ {} }} }} end", crate::config::UPDATES_PREFIX, at, rows.join(", ")))
}

/// Writes (or removes) the update line in the slot file. Ok(false) when Nolvus Guides isn't installed.
/// WoW only reads addon files at login or /reload, so writing while the game runs is safe.
pub fn write_slot(addons: &Path, line: Option<&str>) -> Result<bool, String> { write_line(addons, crate::config::UPDATES_PREFIX, line) }

/// Writes (or removes) the one line starting with `prefix` in the slot file.
pub fn write_line(addons: &Path, prefix: &str, line: Option<&str>) -> Result<bool, String> {
    let file = addons.join(crate::config::SLOT_FILE);
    if !file.is_file() { return Ok(false); }
    let text = String::from_utf8_lossy(&std::fs::read(&file).map_err(|e| e.to_string())?).to_string();
    let eol = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let mut lines: Vec<String> = text.split('\n').map(|l| l.strip_suffix('\r').unwrap_or(l).to_string())
        .filter(|l| !l.starts_with(prefix)).collect();
    if let Some(line) = line {
        if lines.last().map(|l| l.is_empty()).unwrap_or(false) { lines.pop(); lines.push(line.to_string()); lines.push(String::new()); }
        else { lines.push(line.to_string()); }
    }
    let out = lines.join(eol);
    if out == text { return Ok(true); }
    let tmp = file.with_file_name("LevelingGuides.lua.nolvus-tmp");
    std::fs::write(&tmp, out.as_bytes()).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, &file).map_err(|e| e.to_string())?;
    Ok(true)
}

/// The credits line from the site's /api/launcher/credits answer, or None when it has no names.
pub fn credits_line(v: &Value) -> Option<String> {
    let list = |k: &str, n: usize| -> Vec<String> { v[k].as_array().map(|a| a.iter().filter_map(|x| x.as_str()).map(|s| s.chars().filter(|c| c.is_alphanumeric() || " ._-+()&'".contains(*c)).take(48).collect::<String>().trim().to_string()).filter(|s| !s.is_empty()).take(n).map(|s| lua_s(&s)).collect()).unwrap_or_default() };
    let (con, top) = (list("contributors", 300), list("top", 5));
    if con.is_empty() && top.is_empty() { return None; }
    Some(format!("{}{{ contributors = {{ {} }}, top = {{ {} }} }} end", crate::config::CREDITS_PREFIX, con.join(", "), top.join(", ")))
}

/// Fetches the credits and writes them into every installed Nolvus Guides (read on login or /reload).
pub async fn sync_credits() {
    let Ok(v) = crate::api::get("/api/launcher/credits").await else { return };
    let Some(line) = credits_line(&v) else { return };
    for g in crate::worker::GAMES {
        if let Some(a) = crate::wow::addons_dir(g) { let _ = write_line(&a, crate::config::CREDITS_PREFIX, Some(&line)); }
    }
}

/// Called after every update check: keeps the list and the Forever addon's copy of it current.
pub fn sync(st: &Value) {
    let launcher = launcher_new().lock().ok().and_then(|l| l.clone());
    let items = build(st, launcher.as_deref());
    let changed = list().lock().map(|l| *l != items).unwrap_or(true);
    for g in crate::config::UPDATE_LIST_GAMES {
        if let Some(a) = crate::wow::addons_dir(g) {
            let at = if changed { crate::license::now() } else { previous_at(&a).unwrap_or_else(crate::license::now) };
            let _ = write_slot(&a, slot_line(&items, g, at).as_deref());
        }
    }
    if let Ok(mut l) = list().lock() { *l = items; }
    wake().notify_one();
}

fn previous_at(addons: &Path) -> Option<i64> {
    let text = std::fs::read_to_string(addons.join(crate::config::SLOT_FILE)).ok()?;
    let l = text.lines().find(|l| l.starts_with(crate::config::UPDATES_PREFIX))?;
    l.split("at = ").nth(1)?.split(',').next()?.trim().parse().ok()
}

// ---------- reminder toast ----------

fn wake() -> &'static tokio::sync::Notify { static N: OnceLock<tokio::sync::Notify> = OnceLock::new(); N.get_or_init(tokio::sync::Notify::new) }
pub fn settings_changed() { wake().notify_one(); }

/// Same set of updates: remind every `minutes`. A new set (or a new version): remind right away.
pub fn toast_due(enabled: bool, minutes: u32, key: &str, last_key: &str, last_at: i64, now: i64) -> bool {
    if !enabled || key.is_empty() { return false; }
    if key != last_key { return true; }
    now - last_at >= minutes.max(1) as i64 * 60
}

pub fn key(items: &[Item]) -> String { items.iter().map(|i| format!("{}:{}:{}>{}", i.game, i.folder, i.have, i.new)).collect::<Vec<_>>().join(";") }

pub fn toast_text(items: &[Item], wow_running: bool, auto: bool) -> (String, String) {
    let title = if items.len() == 1 { "Nolvus update available".to_string() } else { format!("{} Nolvus updates available", items.len()) };
    let mut parts: Vec<String> = items.iter().take(3).map(|i| {
        if i.have.is_empty() { format!("{} {}", i.name, i.new) } else { format!("{} {} \u{2192} {}", i.name, i.have, i.new) }
    }).collect();
    if items.len() > 3 { parts.push(format!("and {} more", items.len() - 3)); }
    let addon_waiting = items.iter().any(|i| i.kind != "launcher");
    let hint = if addon_waiting && wow_running && auto { "Close WoW and the launcher installs it." }
        else { "Click to open the launcher and update." };
    (title, format!("{}\n{}", parts.join(", "), hint))
}

pub fn start(app: AppHandle) {
    tauri::async_runtime::spawn(async move {
        let (mut last_key, mut last_at) = (String::new(), 0i64);
        loop {
            let items = current();
            let k = key(&items);
            if k.is_empty() { last_key.clear(); }
            let s = crate::settings::load();
            let now = crate::license::now();
            set_tray_tip(&app, items.len());
            if !ROUND_BUSY.load(Ordering::SeqCst) && toast_due(s.update_toasts, s.toast_minutes, &k, &last_key, last_at, now) {
                let (t, b) = toast_text(&items, crate::wow::is_running(), s.auto_update);
                if !main_focused(&app) { show_toast(&app, &t, &b); }
                last_key = k;
                last_at = now;
            }
            tokio::select! {
                _ = tokio::time::sleep(std::time::Duration::from_secs(60)) => {}
                _ = wake().notified() => { tokio::time::sleep(std::time::Duration::from_secs(2)).await; }
            }
        }
    });
}

fn main_focused(app: &AppHandle) -> bool {
    use tauri::Manager;
    app.get_webview_window("main").map(|w| w.is_visible().unwrap_or(false) && w.is_focused().unwrap_or(false)).unwrap_or(false)
}

fn set_tray_tip(app: &AppHandle, n: usize) {
    static LAST: Mutex<usize> = Mutex::new(usize::MAX);
    if let Ok(mut l) = LAST.lock() { if *l == n { return; } *l = n; }
    if let Some(t) = app.tray_by_id("nolvus") {
        let tip = match n { 0 => "Nolvus Launcher".to_string(), 1 => "Nolvus Launcher: 1 update waiting".to_string(), n => format!("Nolvus Launcher: {n} updates waiting") };
        let _ = t.set_tooltip(Some(tip));
    }
}

/// Shows a Windows notification; clicking it opens the launcher window.
pub fn show_toast(app: &AppHandle, title: &str, body: &str) {
    let (app2, t, b) = (app.clone(), title.to_string(), body.to_string());
    let _ = app.run_on_main_thread(move || {
        let open = app2.clone();
        let _ = toast::show(&t, &b, false, Box::new(move || { let o = open.clone(); let _ = open.run_on_main_thread(move || crate::show_main(&o)); }));
    });
}

#[cfg(windows)]
pub mod toast {
    use windows::core::HSTRING;
    use windows::Data::Xml::Dom::XmlDocument;
    use windows::Foundation::TypedEventHandler;
    use windows::UI::Notifications::{ToastNotification, ToastNotificationManager};

    pub const AUMID: &str = "gg.nolvus.launcher";

    fn keep() -> &'static std::sync::Mutex<Option<ToastNotification>> {
        static K: std::sync::OnceLock<std::sync::Mutex<Option<ToastNotification>>> = std::sync::OnceLock::new();
        K.get_or_init(|| std::sync::Mutex::new(None))
    }

    fn esc(s: &str) -> String { s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;").replace('"', "&quot;") }

    /// Windows shows toasts only for a known app id: a launcher without an installer registers its own (per user).
    pub fn register() -> Result<(), String> {
        use winreg::enums::HKEY_CURRENT_USER;
        let icon = crate::paths::app_dir().join("toast-icon.png");
        let png: &[u8] = include_bytes!("../../ui/logo.png");
        if std::fs::read(&icon).map(|b| b != png).unwrap_or(true) { std::fs::write(&icon, png).map_err(|e| e.to_string())?; }
        let (k, _) = winreg::RegKey::predef(HKEY_CURRENT_USER)
            .create_subkey(format!(r"Software\Classes\AppUserModelId\{AUMID}")).map_err(|e| e.to_string())?;
        k.set_value("DisplayName", &"Nolvus Launcher").map_err(|e| e.to_string())?;
        k.set_value("IconUri", &icon.to_string_lossy().to_string()).map_err(|e| e.to_string())?;
        Ok(())
    }

    /// `quiet`: straight to the notification centre without a popup (used by the self test).
    pub fn show(title: &str, body: &str, quiet: bool, on_click: Box<dyn Fn() + Send + 'static>) -> Result<(), String> {
        register()?;
        let lines: String = body.split('\n').map(|l| format!("<text>{}</text>", esc(l))).collect();
        let xml = format!("<toast launch=\"open\"><visual><binding template=\"ToastGeneric\"><text>{}</text>{}</binding></visual></toast>", esc(title), lines);
        let doc = XmlDocument::new().map_err(|e| e.to_string())?;
        doc.LoadXml(&HSTRING::from(xml)).map_err(|e| e.to_string())?;
        let n = ToastNotification::CreateToastNotification(&doc).map_err(|e| e.to_string())?;
        n.SetTag(&HSTRING::from(if quiet { "selftest" } else { "updates" })).map_err(|e| e.to_string())?;
        n.SetGroup(&HSTRING::from("nolvus")).map_err(|e| e.to_string())?;
        if quiet { let _ = n.SetSuppressPopup(true); }
        n.Activated(&TypedEventHandler::new(move |_, _| { on_click(); Ok(()) })).map_err(|e| e.to_string())?;
        let notifier = ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(AUMID)).map_err(|e| e.to_string())?;
        if let Ok(h) = ToastNotificationManager::History() { let _ = h.RemoveGroupedTagWithId(&HSTRING::from("updates"), &HSTRING::from("nolvus"), &HSTRING::from(AUMID)); }
        notifier.Show(&n).map_err(|e| e.to_string())?;
        if let Ok(mut k) = keep().lock() { *k = Some(n); }
        Ok(())
    }

    /// 0 = enabled; anything else means Windows or the user turned notifications off for the launcher.
    pub fn setting() -> Result<i32, String> {
        let notifier = ToastNotificationManager::CreateToastNotifierWithId(&HSTRING::from(AUMID)).map_err(|e| e.to_string())?;
        notifier.Setting().map(|s| s.0).map_err(|e| e.to_string())
    }

    /// How many launcher toasts with this tag are in the notification centre.
    pub fn in_history(tag: &str) -> Result<usize, String> {
        let h = ToastNotificationManager::History().map_err(|e| e.to_string())?;
        let all = h.GetHistoryWithId(&HSTRING::from(AUMID)).map_err(|e| e.to_string())?;
        let mut n = 0;
        for t in all { if t.Tag().map(|x| x.to_string() == tag).unwrap_or(false) { n += 1; } }
        Ok(n)
    }

    pub fn remove(tag: &str) {
        if let Ok(h) = ToastNotificationManager::History() { let _ = h.RemoveGroupedTagWithId(&HSTRING::from(tag), &HSTRING::from("nolvus"), &HSTRING::from(AUMID)); }
    }
}

#[cfg(not(windows))]
pub mod toast {
    pub fn show(_t: &str, _b: &str, _quiet: bool, _c: Box<dyn Fn() + Send + 'static>) -> Result<(), String> { Ok(()) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn st() -> Value {
        json!({ "forever": { "available": true, "newer": true, "installed": "2.0.1", "version": "2.0.2", "folders": [
            { "name": "Nolvus_Guides", "title": "Nolvus Guides", "version": "2.0.2", "installed": "2.0.1", "state": "update" },
            { "name": "Nolvus_Nav_EK", "title": "Nolvus Nav \"EK\"", "version": "2.0.2", "installed": "2.0.1", "state": "update" },
            { "name": "Nolvus_Recorder", "title": "Nolvus Recorder", "version": "2.0.2", "installed": "2.0.2", "state": "ok" } ] },
            "retail": { "available": true, "newer": false, "installed": "2.0.1", "folders": [] } })
    }

    #[test]
    fn builds_list() {
        let l = build(&st(), Some("0.9.0"));
        assert_eq!(l.len(), 3);
        assert_eq!(l[0].kind, "addon");
        assert_eq!(l[1].kind, "plugin");
        assert_eq!(l[1].name, "Nolvus Nav EK");
        assert_eq!(l[2].kind, "launcher");
        assert!(build(&json!({ "forever": { "available": true, "newer": false, "installed": "2.0.1" } }), None).is_empty());
        assert!(build(&json!({ "forever": { "available": true, "newer": true, "installed": null, "folders": [{ "name": "Nolvus_Guides", "state": "missing" }] } }), None).is_empty());
    }

    #[test]
    fn modules_in_list() {
        let st = json!({ "forever": { "available": true, "newer": true, "installed": "2.0.1", "version": "2.0.2", "folders": [
            { "name": "Nolvus_Rares", "title": "Nolvus Guides Rares", "version": "2.0.2", "installed": "2.0.1", "state": "update", "optional": true, "wanted": true },
            { "name": "Nolvus_Talents", "title": "Nolvus Guides Talents", "version": "2.0.2", "installed": "2.0.1", "state": "update", "optional": true, "wanted": false },
            { "name": "Nolvus_Collections", "title": "Nolvus Guides Collections", "version": "2.0.2", "installed": null, "state": "missing", "optional": true, "wanted": true } ] } });
        let l = build(&st, None);
        assert_eq!(l.len(), 1);
        assert_eq!(l[0].kind, "module");
        assert_eq!(l[0].folder, "Nolvus_Rares");
    }

    #[test]
    fn line_and_file() {
        let l = build(&st(), None);
        let line = slot_line(&l, "forever", 1795000000).unwrap();
        assert!(line.starts_with(crate::config::UPDATES_PREFIX) && line.ends_with(" end"));
        assert!(line.contains("{ k = \"addon\", n = \"Nolvus Guides\", f = \"Nolvus_Guides\", h = \"2.0.1\", v = \"2.0.2\" }"));
        assert!(slot_line(&l, "retail", 1).is_none());
        assert!(slot_line(&[], "forever", 1).is_none());

        let d = std::env::temp_dir().join(format!("nlvupd{}", crate::license::now()));
        let core = d.join("Nolvus_Guides").join("Core");
        std::fs::create_dir_all(&core).unwrap();
        let f = core.join("LevelingGuides.lua");
        let orig = format!("local _, ns = ...\r\n{}nil end\r\n", crate::config::SLOT_PREFIX);
        std::fs::write(&f, &orig).unwrap();
        assert!(write_slot(&d, Some(&line)).unwrap());
        let t = std::fs::read_to_string(&f).unwrap();
        assert_eq!(t.matches("Q.updates = ").count(), 1);
        assert!(t.ends_with(" end\r\n"));
        assert_eq!(crate::install::normalize_slot(t.as_bytes()), orig.as_bytes());
        assert_eq!(previous_at(&d), Some(1795000000));
        assert!(write_slot(&d, Some(&line)).unwrap());
        assert_eq!(std::fs::read_to_string(&f).unwrap().matches("Q.updates = ").count(), 1);
        assert!(write_slot(&d, None).unwrap());
        assert_eq!(std::fs::read_to_string(&f).unwrap(), orig);
        let _ = std::fs::remove_dir_all(&d);
    }

    #[test]
    fn reminder_timer() {
        let k = "forever:Nolvus_Guides:2.0.1>2.0.2";
        assert!(!toast_due(false, 20, k, "", 0, 1000));
        assert!(!toast_due(true, 20, "", "", 0, 1000));
        assert!(toast_due(true, 20, k, "", 0, 1000));
        assert!(!toast_due(true, 20, k, k, 1000, 1000 + 19 * 60 + 59));
        assert!(toast_due(true, 20, k, k, 1000, 1000 + 20 * 60));
        assert!(!toast_due(true, 60, k, k, 1000, 1000 + 59 * 60));
        assert!(toast_due(true, 20, "forever:Nolvus_Guides:2.0.1>2.0.3", k, 1000, 1001));
    }

    #[test]
    fn toast_words() {
        let l = build(&st(), Some("0.9.0"));
        let (t, b) = toast_text(&l, true, true);
        assert_eq!(t, "3 Nolvus updates available");
        assert!(b.starts_with("Nolvus Guides 2.0.1 \u{2192} 2.0.2, "));
        assert!(b.ends_with("Close WoW and the launcher installs it."));
        let (_, b) = toast_text(&l[2..], true, true);
        assert!(b.ends_with("Click to open the launcher and update."));
    }
}
