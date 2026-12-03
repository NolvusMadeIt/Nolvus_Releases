//! Background work (also while the launcher sits in the tray): license renewal, update checks,
//! auto-install of signed updates (never while WoW runs), news, and a small heartbeat to the site.
//! It sleeps between rounds, so it costs next to nothing while idle.
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::sync::{Mutex, OnceLock};
use tauri::{AppHandle, Emitter};

pub const GAMES: [&str; 2] = ["retail", "forever"];
const ROUND_SECS: u64 = 30 * 60;
const WAIT_WOW_SECS: u64 = 120;
const GUIDE_SECS: u64 = 5 * 60;

fn wake() -> &'static tokio::sync::Notify { static N: OnceLock<tokio::sync::Notify> = OnceLock::new(); N.get_or_init(tokio::sync::Notify::new) }
fn last() -> &'static Mutex<Value> { static L: OnceLock<Mutex<Value>> = OnceLock::new(); L.get_or_init(|| Mutex::new(Value::Null)) }
fn pending() -> &'static Mutex<BTreeSet<String>> { static P: OnceLock<Mutex<BTreeSet<String>>> = OnceLock::new(); P.get_or_init(|| Mutex::new(BTreeSet::new())) }
fn busy() -> &'static tokio::sync::Mutex<()> { static B: OnceLock<tokio::sync::Mutex<()>> = OnceLock::new(); B.get_or_init(|| tokio::sync::Mutex::new(())) }

/// Ask the worker to run a round now (tray "Check for updates", sign-in).
pub fn check_now() { wake().notify_one(); }
pub fn last_status() -> Value { last().lock().map(|v| v.clone()).unwrap_or(Value::Null) }
pub fn pending_games() -> Vec<String> { pending().lock().map(|p| p.iter().cloned().collect()).unwrap_or_default() }

/// Is version a newer than b? (dotted numbers, letters allowed)
pub fn newer(a: &str, b: &str) -> bool {
    let pa: Vec<&str> = a.split(['.', '-']).collect();
    let pb: Vec<&str> = b.split(['.', '-']).collect();
    for i in 0..pa.len().max(pb.len()) {
        let (x, y) = (pa.get(i).copied().unwrap_or("0"), pb.get(i).copied().unwrap_or("0"));
        let nx: String = x.chars().take_while(|c| c.is_ascii_digit()).collect();
        let ny: String = y.chars().take_while(|c| c.is_ascii_digit()).collect();
        let (nx, ny) = (nx.parse::<u64>().unwrap_or(0), ny.parse::<u64>().unwrap_or(0));
        if nx != ny { return nx > ny; }
        if x != y { return x > y; }
    }
    false
}

/// Newest signed build per game, checked here (signature) and compared with what is installed.
pub async fn check_releases() -> Result<Value, String> {
    let r = crate::api::get("/api/releases").await?;
    let mut out = json!({ "configured": r["configured"], "checked": crate::license::now() });
    for g in GAMES {
        let rel = &r[g];
        let addons = crate::wow::addons_dir(g);
        let installed = crate::wow::installed_version(g);
        if rel.is_null() { out[g] = json!({ "available": false, "installed": installed, "gameFound": addons.is_some() }); continue; }
        let checked = serde_json::from_value::<crate::install::PackageSig>(rel["signature"].clone()).map_err(|_| "Release has no valid signature file".to_string())
            .and_then(|sig| crate::install::verify_manifest(g, rel["manifest"].as_str().unwrap_or(""), &sig));
        match checked {
            Err(e) => out[g] = json!({ "available": false, "error": e, "installed": installed, "gameFound": addons.is_some() }),
            Ok(m) => {
                let a2 = addons.clone();
                let m2 = m.clone();
                let folders = tauri::async_runtime::spawn_blocking(move || a2.map(|a| crate::install::status(&a, &m2)).unwrap_or_default()).await.unwrap_or_default();
                let chosen = crate::modules::chosen(crate::modules::saved_choice(g).as_ref(), addons.as_deref(), &m);
                let wanted = crate::modules::wanted(&m, &chosen);
                let differs = folders.iter().any(|f| wanted.contains(&f.name) && f.state != "ok");
                let newer_build = installed.as_deref().map(|i| newer(&m.version, i)).unwrap_or(true);
                let module_newer = folders.iter().any(|f| f.optional && wanted.contains(&f.name) && f.installed.is_some() && f.newer && f.state != "ok");
                let mut rows = serde_json::to_value(&folders).unwrap_or(Value::Null);
                if let Some(list) = rows.as_array_mut() {
                    for r in list.iter_mut() {
                        let name = r["name"].as_str().unwrap_or("").to_string();
                        r["wanted"] = json!(wanted.contains(&name));
                    }
                }
                let mods: Vec<Value> = crate::modules::modules(&m).into_iter().map(|(id, fs)| {
                    let rows: Vec<&crate::install::FolderStatus> = folders.iter().filter(|f| fs.contains(&f.name)).collect();
                    let there = rows.iter().any(|f| f.installed.is_some() || f.state != "missing");
                    let main = rows.first();
                    json!({
                        "id": id, "folders": fs, "chosen": chosen.contains(&id), "installed": there,
                        "title": main.map(|f| f.title.clone()).unwrap_or_default(),
                        "have": main.and_then(|f| f.installed.clone()), "version": main.map(|f| f.version.clone()).unwrap_or_default(),
                        "newer": there && rows.iter().any(|f| f.newer && f.state != "ok"),
                        "differs": there && rows.iter().any(|f| f.state != "ok"),
                    })
                }).collect();
                out[g] = json!({
                    "available": true, "version": m.version, "tester": rel["tester"], "notes": rel["notes"], "published": rel["published"],
                    "size": rel["size"], "folders": rows, "modules": mods, "installed": installed, "gameFound": addons.is_some(),
                    "differs": differs, "newer": (newer_build && differs) || module_newer,
                });
            }
        }
    }
    if let Ok(mut l) = last().lock() { *l = out.clone(); }
    crate::updates::sync(&out);
    Ok(out)
}

/// Download, check and install the newest signed build for one game: the core folders and the chosen modules.
pub async fn update_game(game: &str) -> Result<crate::install::InstallResult, String> { install_game(game, None).await }

/// Same, and `add` (a module id) joins the modules the player keeps.
pub async fn install_game(game: &str, add: Option<&str>) -> Result<crate::install::InstallResult, String> {
    let _guard = busy().lock().await;
    let d = crate::api::get(&format!("/api/download?game={game}")).await?;
    let sig: crate::install::PackageSig = serde_json::from_value(d["signature"].clone()).map_err(|_| "Release has no valid signature file")?;
    let m = crate::install::verify_manifest(game, d["manifest"].as_str().unwrap_or(""), &sig)?;    // 1. signed manifest
    if d["version"].as_str() != Some(m.version.as_str()) { return Err("The site offered a different version than the signed one. Nothing was installed.".into()); }
    let url = d["url"].as_str().ok_or("Bad release")?;
    let bytes = crate::install::download(url, &m).await?;                                          // 2. zip matches the signed sha256
    let files = crate::install::read_zip(&bytes, &m)?;                                              // 3. every file matches, Nolvus_* only
    drop(bytes);
    let t = crate::install::Target::for_game(game)?;
    let mut chosen = crate::modules::chosen(crate::modules::saved_choice(game).as_ref(), Some(&t.addons), &m);
    if let Some(id) = add {
        if !crate::modules::modules(&m).contains_key(id) { return Err("That module is not in the signed build".into()); }
        chosen.insert(id.to_string());
    }
    let wanted = crate::modules::wanted(&m, &chosen);
    let (a3, m3) = (t.addons.clone(), m.clone());
    let status = tauri::async_runtime::spawn_blocking(move || crate::install::status(&a3, &m3)).await.map_err(|e| e.to_string())?;
    let plan = crate::modules::plan(&status, &wanted);                                              // 4. only folders that need it
    let _ = crate::modules::save_choice(game, &chosen);
    if plan.is_empty() {
        if let Ok(mut p) = pending().lock() { p.remove(game); }
        return Ok(crate::install::InstallResult { version: m.version.clone(), action: "none".into(), files: 0, removed: 0, license: true });
    }
    let files = crate::modules::only(files, &plan);
    let g = game.to_string();
    let v = m.version.clone();
    let r = tauri::async_runtime::spawn_blocking(move || crate::install::install(&t, &g, &v, &files))
        .await.map_err(|e| e.to_string())??;                                                     // 5. install, undone from memory on error
    if let Ok(mut p) = pending().lock() { p.remove(game); }
    Ok(r)
}

pub async fn feed() -> Result<Value, String> {
    let res = crate::api::client().get(format!("{}/api/launcher/feed", crate::config::API_BASE)).send().await.map_err(|e| e.to_string())?;
    if !res.status().is_success() { return Err(crate::api::error_text(res).await); }
    res.json().await.map_err(|e| e.to_string())
}

async fn heartbeat(app: &AppHandle) {
    use tauri::Manager;
    let games: Vec<Value> = GAMES.iter().map(|g| json!({
        "game": g,
        "installed": crate::wow::installed_version(g),
        "clientVersion": crate::wow::client_version(g),
        "found": crate::wow::game_dir(g).is_some(),
    })).collect();
    let open = app.get_webview_window("main").map(|w| w.is_visible().unwrap_or(false)).unwrap_or(false);
    let _ = crate::api::post("/api/launcher/heartbeat", json!({
        "version": env!("CARGO_PKG_VERSION"), "device": crate::license::device_id(), "games": games, "open": open,
        "wowRunning": crate::wow::is_running(),
    })).await;
}

pub async fn poll_guides(app: &AppHandle) {
    use tauri::Manager;
    let open = app.get_webview_window("main").map(|w| w.is_visible().unwrap_or(false)).unwrap_or(false);
    let device = crate::license::device_id();
    let url = format!(
        "/api/launcher/guides?poll=1&device={}&version={}&wowRunning={}&open={}",
        url::form_urlencoded::byte_serialize(device.as_bytes()).collect::<String>(),
        env!("CARGO_PKG_VERSION"),
        if crate::wow::is_running() { 1 } else { 0 },
        if open { 1 } else { 0 }
    );
    let Ok(r) = crate::api::get(&url).await else { return; };
    let Some(jobs) = r["jobs"].as_array() else { return; };
    for job in jobs {
        let Some(job_id) = job["id"].as_i64() else { continue; };
        let group_id = job["groupId"].as_str().unwrap_or("");
        let title = job["title"].as_str().unwrap_or("Nolvus Guides");
        let count = job["count"].as_u64().unwrap_or(0) as u32;
        let payload = job["string"].as_str().unwrap_or("");
        if group_id.is_empty() || payload.is_empty() { continue; }
        let res = {
            let gid = group_id.to_string();
            let t = title.to_string();
            let s = payload.to_string();
            tauri::async_runtime::spawn_blocking(move || crate::guides::install_locked("forever", &gid, &t, count, &s))
                .await
                .map_err(|e| e.to_string())
                .and_then(|x| x)
        };
        match res {
            Ok(ir) => {
                let _ = crate::api::post("/api/launcher/guides", json!({
                    "action": "ack", "jobId": job_id, "status": "installed", "actionTaken": ir.action, "device": device,
                })).await;
                let _ = app.emit("nolvus://guides", json!({
                    "group": ir.group, "title": ir.title, "count": ir.count, "action": ir.action,
                    "summary": crate::guides::summary("forever"),
                }));
                let msg = match ir.action.as_str() {
                    "reload" => format!("{} ({} guides) installed. In game, type /reload.", ir.title, ir.count),
                    _ => format!("{} ({} guides) installed.", ir.title, ir.count),
                };
                crate::updates::show_toast(app, "Guides installed", &msg);
            }
            Err(e) => {
                let _ = crate::api::post("/api/launcher/guides", json!({
                    "action": "ack", "jobId": job_id, "status": "failed", "error": e, "device": device,
                })).await;
                let _ = app.emit("nolvus://note", json!({ "error": format!("Guides ({group_id}): {e}") }));
            }
        }
    }
}

/// Is a newer signed launcher out? (Tauri updater check only, nothing is downloaded.)
pub async fn check_launcher(app: &AppHandle) {
    use tauri_plugin_updater::UpdaterExt;
    let token = match crate::secure_store::load_token() { Some(t) => t, None => return };
    let up = match app.updater_builder().header("Authorization", format!("Bearer {token}")).and_then(|b| b.build()) { Ok(u) => u, Err(_) => return };
    match up.check().await {
        Ok(Some(u)) => crate::updates::set_launcher_update(Some(u.version)),
        Ok(None) => crate::updates::set_launcher_update(None),
        Err(_) => {}
    }
}

async fn round(app: &AppHandle) {
    crate::updates::set_round_busy(true);
    round_inner(app).await;
    crate::updates::set_round_busy(false);
}

async fn round_inner(app: &AppHandle) {
    heartbeat(app).await;
    crate::updates::sync_credits().await;
    check_launcher(app).await;
    if let Ok(st) = check_releases().await {
        let auto = crate::settings::load().auto_update;
        for g in GAMES {
            let s = &st[g];
            // Installs the addon on its own the first time (game folder found) and every newer version after that.
            let first = s["installed"].is_null() && s["gameFound"] == true;
            if !(auto && s["available"] == true && (first || (s["newer"] == true && s["installed"].is_string()))) { continue; }
            if crate::wow::is_running() {
                if let Ok(mut p) = pending().lock() { p.insert(g.to_string()); }
                continue;
            }
            match update_game(g).await {
                Ok(r) => { let _ = app.emit("nolvus://installed", json!({ "game": g, "result": r })); }
                Err(e) => { let _ = app.emit("nolvus://note", json!({ "error": format!("Update ({g}): {e}") })); }
            }
        }
        let _ = check_releases().await.map(|st| app.emit("nolvus://status", st));
    }
    if let Ok(f) = feed().await {
        let newest = f["news"][0]["slug"].as_str().unwrap_or("").to_string();
        let seen = crate::settings::load().seen_news;
        let _ = app.emit("nolvus://feed", json!({ "feed": f, "unseen": !newest.is_empty() && newest != seen }));
    }
}

async fn install_pending(app: &AppHandle) {
    crate::updates::set_round_busy(true);
    install_pending_inner(app).await;
    let _ = check_releases().await.map(|st| app.emit("nolvus://status", st));
    crate::updates::set_round_busy(false);
}

async fn install_pending_inner(app: &AppHandle) {
    for g in pending_games() {
        if crate::wow::is_running() { return; }
        match update_game(&g).await {
            Ok(r) => { let _ = app.emit("nolvus://installed", json!({ "game": g, "result": r })); }
            Err(e) => { let _ = app.emit("nolvus://note", json!({ "error": format!("Update ({g}): {e}") })); if let Ok(mut p) = pending().lock() { p.remove(&g); } }
        }
    }
}

pub fn start(app: AppHandle) {
    let app_guides = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_secs(10)).await;
        loop {
            let mut waiting = false;
            let st = crate::repo::status(true).await;
            let _ = app_guides.emit("nolvus://guides", json!({ "summary": st.clone() }));
            if crate::settings::load().auto_update {
                for g in st["groups"].as_array().cloned().unwrap_or_default() {
                    if !(g["installed"] == true && g["update"] == true) { continue; }
                    if crate::wow::is_running() { waiting = true; continue; }
                    let id = g["groupId"].as_str().unwrap_or("").to_string();
                    match crate::repo::sync(&id).await {
                        Ok(r) => {
                            let summary = crate::repo::status(false).await;
                            let _ = app_guides.emit("nolvus://guides", json!({ "group": r.group, "title": r.title, "files": r.files, "action": r.action, "summary": summary, "auto": true }));
                            crate::updates::show_toast(&app_guides, "Guides updated", &format!("{} guides were updated.", r.title));
                        }
                        Err(e) => { let _ = app_guides.emit("nolvus://note", json!({ "error": format!("Guides ({id}): {e}") })); }
                    }
                }
            }
            let secs = if waiting { WAIT_WOW_SECS } else { GUIDE_SECS };
            tokio::select! {
                _ = tokio::time::sleep(std::time::Duration::from_secs(secs)) => {}
                _ = wake().notified() => {}
            }
        }
    });    tauri::async_runtime::spawn(async {
        tokio::time::sleep(std::time::Duration::from_secs(20)).await;
        loop {
            if crate::secure_store::load_token().is_some() { let _ = crate::feedback::send_new().await; if crate::settings::load().collect_data { let _ = crate::collect::send_new().await; } }
            tokio::time::sleep(std::time::Duration::from_secs(600)).await;
        }
    });
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(std::time::Duration::from_secs(2)).await;
        let mut last_round: i64 = 0;
        loop {
            if crate::secure_store::load_token().is_some() {
                let now = crate::license::now();
                if now - last_round >= ROUND_SECS as i64 - 5 { round(&app).await; last_round = crate::license::now(); }
                else if !pending_games().is_empty() && !crate::wow::is_running() { install_pending(&app).await; }
            }
            let secs = if pending_games().is_empty() { ROUND_SECS } else { WAIT_WOW_SECS };
            tokio::select! {
                _ = tokio::time::sleep(std::time::Duration::from_secs(secs)) => {}
                _ = wake().notified() => { last_round = 0; }
            }
        }
    });
}

#[cfg(test)]
mod tests {
    use super::newer;
    #[test]
    fn versions() {
        assert!(newer("2.0.2", "2.0.1"));
        assert!(newer("2.1", "2.0.9"));
        assert!(!newer("2.0.1", "2.0.1"));
        assert!(newer("1.9.9zc", "1.9.9r"));
        assert!(!newer("2.0.1", "2.0.10"));
    }
}

/// Removes one module (backed up first) and drops it from the modules the player keeps.
pub async fn remove_module(game: &str, module: &str) -> Result<crate::modules::Removed, String> {
    let _guard = busy().lock().await;
    let d = crate::api::get(&format!("/api/download?game={game}")).await?;
    let sig: crate::install::PackageSig = serde_json::from_value(d["signature"].clone()).map_err(|_| "Release has no valid signature file")?;
    let m = crate::install::verify_manifest(game, d["manifest"].as_str().unwrap_or(""), &sig)?;
    let t = crate::install::Target::for_game(game)?;
    let mut chosen = crate::modules::chosen(crate::modules::saved_choice(game).as_ref(), Some(&t.addons), &m);
    let (m2, id) = (m.clone(), module.to_string());
    let r = tauri::async_runtime::spawn_blocking(move || crate::modules::remove(&t, &m2, &id)).await.map_err(|e| e.to_string())??;
    chosen.remove(module);
    crate::modules::save_choice(game, &chosen)?;
    Ok(r)
}
