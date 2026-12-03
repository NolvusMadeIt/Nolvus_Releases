//! `nolvus-launcher.exe --selftest <folder>`: checks a staged release against a COPY of an AddOns folder.
//! <folder>\release holds the zip, manifest and .sig; <folder>\AddOns is the copy. Nothing else is touched.
//! Writes <folder>\selftest.json and returns 0 when every check passes.
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

fn tree(root: &Path) -> BTreeMap<String, String> {
    fn walk(d: &Path, base: &Path, out: &mut BTreeMap<String, String>) {
        if let Ok(rd) = std::fs::read_dir(d) {
            for e in rd.flatten() {
                let p = e.path();
                if p.is_dir() { walk(&p, base, out); }
                else if let Ok(r) = p.strip_prefix(base) {
                    out.insert(r.to_string_lossy().replace('\\', "/"), hex::encode(Sha256::digest(std::fs::read(&p).unwrap_or_default())));
                }
            }
        }
    }
    let mut out = BTreeMap::new();
    walk(root, root, &mut out);
    out
}

pub fn run(dir: Option<PathBuf>) -> i32 {
    let dir = match dir { Some(d) => d, None => return 2 };
    let mut checks: Vec<Value> = Vec::new();
    let mut ok_all = true;
    let mut check = |name: &str, ok: bool, detail: String| { if !ok { ok_all = false; } checks.push(json!({ "check": name, "ok": ok, "detail": detail })); };

    let rel = dir.join("release");
    let find = |suffix: &str| std::fs::read_dir(&rel).ok().and_then(|rd| rd.flatten().map(|e| e.path()).find(|p| p.to_string_lossy().ends_with(suffix)));
    let (zip_p, man_p, sig_p) = (find(".zip"), find(".manifest.json"), find(".manifest.json.sig"));
    let addons = dir.join("AddOns");
    if zip_p.is_none() || man_p.is_none() || sig_p.is_none() || !addons.is_dir() {
        let _ = std::fs::write(dir.join("selftest.json"), b"{\"error\":\"release files or AddOns copy missing\"}");
        return 2;
    }
    let zip = std::fs::read(zip_p.unwrap()).unwrap_or_default();
    let man = std::fs::read_to_string(man_p.unwrap()).unwrap_or_default();
    let sig: crate::install::PackageSig = match serde_json::from_slice(&std::fs::read(sig_p.unwrap()).unwrap_or_default()) {
        Ok(s) => s, Err(_) => { let _ = std::fs::write(dir.join("selftest.json"), b"{\"error\":\"bad sig file\"}"); return 2; }
    };
    let game = sig.game.clone();

    // Tampering must be refused
    let bad_man = man.replacen("\"files\"", "\"files\" ", 1);
    check("tampered manifest refused", crate::install::verify_manifest(&game, &bad_man, &sig).is_err(), String::new());
    let mut bad_sig = sig.clone();
    bad_sig.version = format!("{}x", sig.version);
    check("wrong version in signature refused", crate::install::verify_manifest(&game, &man, &bad_sig).is_err(), String::new());

    let m = match crate::install::verify_manifest(&game, &man, &sig) {
        Ok(m) => { check("signature verified with the built-in package key", true, format!("{} {}", m.game, m.version)); m }
        Err(e) => { check("signature verified with the built-in package key", false, e); return finish(&dir, checks, false); }
    };
    let mut bad_zip = zip.clone();
    if let Some(b) = bad_zip.get_mut(100) { *b ^= 1; }
    check("tampered zip refused", crate::install::check_zip_bytes(&bad_zip, &m).is_err(), String::new());
    check("zip matches the signed sha256", crate::install::check_zip_bytes(&zip, &m).is_ok(), m.zip.sha256.clone());
    let files = match crate::install::read_zip(&zip, &m) {
        Ok(f) => { check("every file matches the signed list", f.len() == m.files.len(), format!("{} files", f.len())); f }
        Err(e) => { check("every file matches the signed list", false, e); return finish(&dir, checks, false); }
    };

    let before = tree(&addons);
    let st0 = crate::install::status(&addons, &m);
    let differ0: Vec<String> = st0.iter().filter(|s| s.state != "ok").map(|s| format!("{} ({} changed, {} missing)", s.name, s.changed, s.missing)).collect();
    check("status before install", true, if differ0.is_empty() { "all folders match".into() } else { differ0.join("; ") });

    let t = crate::install::Target { addons: addons.clone() };
    match crate::install::install(&t, &game, &m.version, &files) {
        Ok(r) => check("install into the copy", true, format!("{} files written, {} removed", r.files, r.removed)),
        Err(e) => { check("install into the copy", false, e); return finish(&dir, checks, false); }
    }
    let st1 = crate::install::status(&addons, &m);
    check("status after install: everything up to date", st1.iter().all(|s| s.state == "ok"), format!("{} folders", st1.len()));

    let after = tree(&addons);
    let tops: Vec<String> = m.folders.iter().map(|f| format!("{}/", f.name)).collect();
    let other_changed = before.iter().filter(|(k, _)| !tops.iter().any(|t| k.starts_with(t))).filter(|(k, v)| after.get(*k) != Some(v)).count();
    check("other addon folders untouched", other_changed == 0, format!("{other_changed} changed"));

    let fake_sig = "0".repeat(128);
    let wrote = crate::license::write_slot(&addons, "v=1\nkid=1\ngame=F\nacct=selftest\ntier=member\nmods=\nchars=*\niat=1\nexp=2\ngrace=0\nwm=wself", &fake_sig);
    let slot = std::fs::read_to_string(addons.join(crate::config::SLOT_FILE)).unwrap_or_default();
    check("license written into the slot Core/Leveling.lua reads", wrote == Ok(true) && slot.matches("Q.license = { p = ").count() == 1, String::new());
    let st2 = crate::install::status(&addons, &m);
    check("a written license doesn't count as a changed file", st2.iter().all(|s| s.state == "ok"), String::new());

    let mut fake = json!({});
    fake[game.as_str()] = json!({ "available": true, "newer": true, "installed": "0.0.1", "version": m.version,
        "folders": [{ "name": "Nolvus_Guides", "title": "Nolvus Guides", "version": m.version, "installed": "0.0.1", "state": "update" }] });
    let items = crate::updates::build(&fake, Some("9.9.9"));
    let line = crate::updates::slot_line(&items, &game, 1);
    let wrote = line.as_deref().map(|l| crate::updates::write_slot(&addons, Some(l)));
    let slot = std::fs::read_to_string(addons.join(crate::config::SLOT_FILE)).unwrap_or_default();
    check("update list written next to the license", wrote == Some(Ok(true)) && slot.matches("Q.updates = ").count() == 1 && slot.matches("Q.license = { p = ").count() == 1,
        format!("{} items", items.len()));
    let st3 = crate::install::status(&addons, &m);
    check("the update list doesn't count as a changed file", st3.iter().all(|s| s.state == "ok"), String::new());
    let cleared = crate::updates::write_slot(&addons, None);
    let slot2 = std::fs::read_to_string(addons.join(crate::config::SLOT_FILE)).unwrap_or_default();
    check("empty list removes the line, license kept", cleared == Ok(true) && !slot2.contains("Q.updates = ") && slot2.matches("Q.license = { p = ").count() == 1, String::new());

    check("no backup copies made", !dir.join("backups").exists(), String::new());
    finish(&dir, checks, ok_all)
}

fn finish(dir: &Path, checks: Vec<Value>, ok: bool) -> i32 {
    let _ = std::fs::write(dir.join("selftest.json"), serde_json::to_vec_pretty(&json!({ "ok": ok, "launcher": env!("CARGO_PKG_VERSION"), "checks": checks })).unwrap_or_default());
    if ok { 0 } else { 1 }
}

/// `nolvus-launcher.exe --toast-test <folder>`: registers the launcher's notification id, puts one silent
/// notification straight into the notification centre (no popup), checks Windows kept it, then removes it.
/// Writes <folder>\toasttest.json.
#[cfg(windows)]
pub fn toast(dir: Option<PathBuf>) -> i32 {
    let dir = match dir { Some(d) => d, None => return 2 };
    let mut checks: Vec<Value> = Vec::new();
    let mut ok_all = true;
    let mut check = |name: &str, ok: bool, detail: String| { if !ok { ok_all = false; } checks.push(json!({ "check": name, "ok": ok, "detail": detail })); };
    let reg = crate::updates::toast::register();
    check("notification id registered for this user", reg.is_ok(), reg.err().unwrap_or_default());
    let wv = unsafe {
        let mut v = windows::core::PWSTR::null();
        webview2_com_sys::Microsoft::Web::WebView2::Win32::GetAvailableCoreWebView2BrowserVersionString(windows::core::PCWSTR::null(), &mut v)
            .map(|_| if v.is_null() { String::new() } else { v.to_string().unwrap_or_default() })
    };
    let here = std::env::current_exe().ok().and_then(|p| p.parent().map(|d| d.join("WebView2Loader.dll").is_file())).unwrap_or(false);
    check("built-in WebView2 loader finds the WebView2 runtime (no DLL next to the exe)", !here && matches!(&wv, Ok(v) if !v.is_empty()),
        match &wv { Ok(v) => format!("runtime {v}"), Err(e) => e.to_string() });
    let setting = match crate::updates::toast::setting() { Ok(v) => format!("{v} (0 = enabled)"), Err(e) => format!("not reported for apps without an installer: {e}") };
    checks_note(&dir, &setting);
    let shown = crate::updates::toast::show("Nolvus Launcher", "Self test", true, Box::new(|| {}));
    check("notification accepted by Windows", shown.is_ok(), shown.err().unwrap_or_default());
    std::thread::sleep(std::time::Duration::from_millis(1500));
    match crate::updates::toast::in_history("selftest") {
        Ok(n) => check("notification is in the notification centre", n >= 1, format!("{n} found")),
        Err(e) => check("notification is in the notification centre", false, e),
    }
    crate::updates::toast::remove("selftest");
    let left = crate::updates::toast::in_history("selftest").unwrap_or(99);
    check("test notification removed again", left == 0, format!("{left} left"));
    let _ = std::fs::write(dir.join("toasttest.json"), serde_json::to_vec_pretty(&json!({ "ok": ok_all, "launcher": env!("CARGO_PKG_VERSION"), "checks": checks })).unwrap_or_default());
    if ok_all { 0 } else { 1 }
}
#[cfg(windows)]
fn checks_note(dir: &Path, text: &str) { let _ = std::fs::write(dir.join("toastsetting.txt"), text); }
#[cfg(not(windows))]
pub fn toast(_dir: Option<PathBuf>) -> i32 { 2 }
