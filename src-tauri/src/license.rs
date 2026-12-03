//! Daily Nolvus guide license: fetched from the site, cached, and written into the slot
//! Core/Leveling.lua reads (NolvusModuleQueue.license in Core/LevelingGuides.lua).
use serde_json::{json, Value};
use std::path::Path;

fn cache_file(game: &str) -> std::path::PathBuf { crate::paths::data_dir().join(format!("license-{game}.json")) }

/// A random id for this PC, kept in %APPDATA%\NolvusLauncher\device.id (the site counts PCs per account).
pub fn device_id() -> String {
    let f = crate::paths::app_dir().join("device.id");
    if let Ok(s) = std::fs::read_to_string(&f) {
        let s = s.trim().to_string();
        if s.len() >= 8 && s.len() <= 128 && s.chars().all(|c| c.is_ascii_alphanumeric() || "._:-".contains(c)) { return s; }
    }
    use rand::RngCore;
    let mut b = [0u8; 16];
    rand::thread_rng().fill_bytes(&mut b);
    let id = format!("nlv-{}", hex::encode(b));
    let _ = std::fs::write(&f, &id);
    id
}

pub fn cached(game: &str) -> Option<Value> {
    std::fs::read(cache_file(game)).ok().and_then(|b| serde_json::from_slice(&b).ok())
}
pub fn clear_cache() { for g in ["retail", "forever"] { let _ = std::fs::remove_file(cache_file(g)); } }

fn unix(iso: Option<&str>) -> i64 {
    // "2026-11-18T09:00:00.000Z" -> seconds; 0 when unreadable.
    let s = match iso { Some(s) if s.len() >= 19 => s, _ => return 0 };
    let n = |a: usize, b: usize| s.get(a..b).and_then(|x| x.parse::<i64>().ok()).unwrap_or(0);
    let (y, mo, d, h, mi, se) = (n(0, 4), n(5, 7), n(8, 10), n(11, 13), n(14, 16), n(17, 19));
    let (y2, m2) = if mo <= 2 { (y - 1, mo + 9) } else { (y, mo - 3) };
    let era = y2.div_euclid(400);
    let yoe = y2 - era * 400;
    let doy = (153 * m2 + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    (era * 146097 + doe - 719468) * 86400 + h * 3600 + mi * 60 + se
}
pub fn now() -> i64 { std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs() as i64).unwrap_or(0) }

/// True when there is no license yet or it is past its refresh time (12 hours after it was issued).
pub fn due(game: &str) -> bool {
    match cached(game) {
        None => true,
        Some(v) => now() >= unix(v["refreshAfter"].as_str()),
    }
}

fn lua_str(s: &str) -> String {
    let mut o = String::with_capacity(s.len() + 2);
    o.push('"');
    for c in s.chars() {
        match c {
            '\\' => o.push_str("\\\\"),
            '"' => o.push_str("\\\""),
            '\n' => o.push_str("\\n"),
            '\r' => o.push_str("\\r"),
            c if (c as u32) < 32 => {}
            c => o.push(c),
        }
    }
    o.push('"');
    o
}

/// The one Lua line that hands the license to the addon.
pub fn slot_line(p: &str, s: &str) -> Result<String, String> {
    if p.len() > 8192 || !p.starts_with("v=1\n") { return Err("The site sent an unreadable license".into()); }
    if s.len() != 128 || !s.chars().all(|c| c.is_ascii_hexdigit()) { return Err("The site sent an unreadable license".into()); }
    Ok(format!("{}{{ p = {}, s = \"{}\" }} end", crate::config::SLOT_PREFIX, lua_str(p), s.to_ascii_lowercase()))
}

/// Writes the license line into the slot file (replacing the old one). Returns false when Nolvus Guides isn't installed.
pub fn write_slot(addons: &Path, p: &str, s: &str) -> Result<bool, String> {
    let file = addons.join(crate::config::SLOT_FILE);
    if !file.is_file() { return Ok(false); }
    let line = slot_line(p, s)?;
    let text = String::from_utf8_lossy(&std::fs::read(&file).map_err(|e| e.to_string())?).to_string();
    let eol = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let mut done = false;
    let mut lines: Vec<String> = Vec::new();
    for l in text.split('\n').map(|l| l.strip_suffix('\r').unwrap_or(l)) {
        if l.starts_with(crate::config::SLOT_PREFIX) {
            if !done { lines.push(line.clone()); done = true; }
            continue;
        }
        lines.push(l.to_string());
    }
    if !done {
        if lines.last().map(|l| l.is_empty()).unwrap_or(false) { lines.pop(); lines.push(line); lines.push(String::new()); }
        else { lines.push(line); }
    }
    let out = lines.join(eol);
    if out == text { return Ok(true); }
    let tmp = file.with_file_name("LevelingGuides.lua.nolvus-tmp");
    std::fs::write(&tmp, out.as_bytes()).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, &file).map_err(|e| e.to_string())?;
    Ok(true)
}

/// After an install: put the cached license back into the fresh slot file.
pub fn write_cached(game: &str, addons: &Path) -> Result<bool, String> {
    let v = match cached(game) { Some(v) => v, None => return Ok(false) };
    let (p, s) = (v["license"]["p"].as_str().unwrap_or(""), v["license"]["s"].as_str().unwrap_or(""));
    if p.is_empty() { return Ok(false); }
    write_slot(addons, p, s)
}

/// Gets a fresh license from the site and writes it into the game's addon.
pub async fn refresh(game: &str) -> Result<Value, String> {
    let r = crate::api::post("/api/license", json!({ "game": game, "device": device_id() })).await?;
    let (p, s) = (r["license"]["p"].as_str().unwrap_or(""), r["license"]["s"].as_str().unwrap_or(""));
    slot_line(p, s)?;
    let keep = json!({
        "license": { "p": p, "s": s }, "game": game, "tier": r["tier"], "modules": r["modules"],
        "expires": r["expires"], "graceUntil": r["graceUntil"], "refreshAfter": r["refreshAfter"], "at": now(),
    });
    let _ = std::fs::write(cache_file(game), serde_json::to_vec_pretty(&keep).unwrap_or_default());
    let written = match crate::wow::addons_dir(game) { Some(a) => write_slot(&a, p, s)?, None => false };
    Ok(json!({ "game": game, "tier": keep["tier"], "modules": keep["modules"], "expires": keep["expires"], "graceUntil": keep["graceUntil"], "written": written }))
}

/// What the UI shows about the current license.
pub fn summary(game: &str) -> Value {
    match cached(game) {
        None => json!({ "game": game, "has": false }),
        Some(v) => json!({ "game": game, "has": true, "tier": v["tier"], "modules": v["modules"], "expires": v["expires"], "graceUntil": v["graceUntil"], "due": due(game) }),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn iso_parse() { assert_eq!(unix(Some("1970-01-02T00:00:00.000Z")), 86400); assert_eq!(unix(Some("2026-11-18T09:00:00.000Z")), 1794992400); }
    #[test]
    fn slot_write_replaces_and_appends() {
        let d = std::env::temp_dir().join(format!("nlvslot{}", now()));
        let core = d.join("Nolvus_Guides").join("Core");
        std::fs::create_dir_all(&core).unwrap();
        let f = core.join("LevelingGuides.lua");
        std::fs::write(&f, format!("local _, ns = ...\r\n{}nil end\r\n", crate::config::SLOT_PREFIX)).unwrap();
        let sig = "a".repeat(128);
        assert!(write_slot(&d, "v=1\nkid=1\ngame=F", &sig).unwrap());
        let t = std::fs::read_to_string(&f).unwrap();
        assert!(t.contains("Q.license = { p = \"v=1\\nkid=1\\ngame=F\", s = \"aaaa"));
        assert_eq!(t.matches("Q.license").count(), 1);
        assert!(t.ends_with(" end\r\n"));
        std::fs::write(&f, "local _, ns = ...\n").unwrap();
        assert!(write_slot(&d, "v=1\nkid=1", &sig).unwrap());
        let t = std::fs::read_to_string(&f).unwrap();
        assert!(t.starts_with("local _, ns = ...\ndo local Q") && t.ends_with("end\n"));
        let _ = std::fs::remove_dir_all(&d);
    }
}
