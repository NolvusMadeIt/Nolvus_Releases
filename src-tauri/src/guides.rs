//! Account-locked (!NLVG2!) guide delivery: stores installed groups locally and writes
//! Nolvus_Guides/Core/InstalledGuides.lua (NolvusModuleQueue.lockedGuides), or falls back
//! to SavedVariables only while WoW is closed.
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::Path;

#[derive(Deserialize, Serialize, Clone)]
pub struct CachedGuide {
    pub id: String,
    pub group_id: String,
    pub title: String,
    pub count: u32,
    pub text: String,
    pub updated_at: i64,
}

#[derive(Serialize)]
pub struct InstallGuidesResult {
    pub group: String,
    pub title: String,
    pub count: u32,
    pub action: String,
}

fn cache_file(game: &str) -> std::path::PathBuf {
    crate::paths::data_dir().join(format!("guides-{game}.json"))
}

fn load_map(game: &str) -> BTreeMap<String, CachedGuide> {
    std::fs::read(cache_file(game))
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default()
}

fn save_map(game: &str, map: &BTreeMap<String, CachedGuide>) -> Result<(), String> {
    let bytes = serde_json::to_vec_pretty(map).map_err(|e| e.to_string())?;
    std::fs::write(cache_file(game), bytes).map_err(|e| e.to_string())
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

pub fn normalize_slot(data: &[u8]) -> Vec<u8> {
    let text = String::from_utf8_lossy(data);
    let eol = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let lines: Vec<String> = text
        .split('\n')
        .map(|l| l.strip_suffix('\r').unwrap_or(l))
        .filter(|l| !l.starts_with(crate::config::INSTALLED_GUIDES_PREFIX))
        .map(|l| l.to_string())
        .collect();
    lines.join(eol).into_bytes()
}

fn slot_line(map: &BTreeMap<String, CachedGuide>) -> Option<String> {
    if map.is_empty() { return None; }
    let entries: Vec<String> = map
        .values()
        .map(|g| {
            format!(
                "[{}] = {{ id = {}, title = {}, text = {}, updatedAt = {} }}",
                lua_str(&g.id),
                lua_str(&g.id),
                lua_str(&g.title),
                lua_str(&g.text),
                g.updated_at
            )
        })
        .collect();
    Some(format!("{}{{ {} }} end", crate::config::INSTALLED_GUIDES_PREFIX, entries.join(", ")))
}

pub fn write_slot(addons: &Path, map: &BTreeMap<String, CachedGuide>) -> Result<bool, String> {
    let file = addons.join(crate::config::INSTALLED_GUIDES_FILE);
    if !file.is_file() { return Ok(false); }
    let text = String::from_utf8_lossy(&std::fs::read(&file).map_err(|e| e.to_string())?).to_string();
    let eol = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let mut lines: Vec<String> = text
        .split('\n')
        .map(|l| l.strip_suffix('\r').unwrap_or(l))
        .filter(|l| !l.starts_with(crate::config::INSTALLED_GUIDES_PREFIX))
        .map(|l| l.to_string())
        .collect();
    if let Some(line) = slot_line(map) {
        if lines.last().map(|l| l.is_empty()).unwrap_or(false) {
            lines.pop();
            lines.push(line);
            lines.push(String::new());
        } else {
            lines.push(line);
        }
    }
    let out = lines.join(eol);
    if out == text { return Ok(true); }
    let tmp = file.with_file_name("InstalledGuides.lua.nolvus-tmp");
    std::fs::write(&tmp, out.as_bytes()).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, &file).map_err(|e| e.to_string())?;
    Ok(true)
}

pub fn write_cached(game: &str, addons: &Path) -> Result<bool, String> {
    let map = load_map(game);
    if map.is_empty() { return Ok(false); }
    write_slot(addons, &map)
}

fn write_savedvars_fallback(game: &str, entry: &CachedGuide) -> Result<bool, String> {
    let game_dir = crate::wow::game_dir(game).ok_or("WoW game folder not found.")?;
    let acct_dir = game_dir.join("WTF").join("Account");
    if !acct_dir.is_dir() { return Err("WTF\\Account folder not found. Log into WoW once first, or update Nolvus Guides.".into()); }
    let mut wrote = false;
    for acct in std::fs::read_dir(&acct_dir).map_err(|e| e.to_string())?.flatten() {
        let sv_dir = acct.path().join("SavedVariables");
        let sv_file = sv_dir.join("Nolvus_Guides.lua");
        if !sv_file.is_file() { continue; }
        let raw = std::fs::read_to_string(&sv_file).map_err(|e| e.to_string())?;
        let marker_start = format!("-- NOLVUS_LAUNCHER_GUIDE_BEGIN {}\n", entry.id);
        let marker_end = format!("-- NOLVUS_LAUNCHER_GUIDE_END {}\n", entry.id);
        let block = format!(
            "{marker_start}NolvusDB = NolvusDB or {{}}\nNolvusDB.lockedGuides = NolvusDB.lockedGuides or {{}}\nNolvusDB.lockedGuides[{id}] = {{ id = {id}, title = {title}, text = {text}, updatedAt = {at} }}\n{marker_end}",
            id = lua_str(&entry.id),
            title = lua_str(&entry.title),
            text = lua_str(&entry.text),
            at = entry.updated_at
        );
        let cleaned = if let (Some(a), Some(b)) = (raw.find(&marker_start), raw.find(&marker_end)) {
            format!("{}{}", &raw[..a], &raw[b + marker_end.len()..])
        } else {
            raw
        };
        let sep = if cleaned.ends_with('\n') || cleaned.is_empty() { "" } else { "\n" };
        let next = format!("{cleaned}{sep}{block}");
        let tmp = sv_dir.join("Nolvus_Guides.lua.nolvus-tmp");
        std::fs::write(&tmp, next.as_bytes()).map_err(|e| e.to_string())?;
        std::fs::rename(&tmp, &sv_file).map_err(|e| e.to_string())?;
        wrote = true;
    }
    Ok(wrote)
}

pub fn install_locked(game: &str, group_id: &str, title: &str, count: u32, text: &str) -> Result<InstallGuidesResult, String> {
    if !text.trim_start().starts_with("!NLVG2!") {
        return Err("Site returned an invalid account-locked guide string.".into());
    }
    let addons = crate::wow::addons_dir(game).ok_or("WoW Forever folder not found. Set it in Settings.")?;
    if !addons.join("Nolvus_Guides").is_dir() {
        return Err("Nolvus Guides addon is not installed yet. Click Install in the Addons tab first.".into());
    }
    let entry = CachedGuide {
        id: format!("group:{group_id}"),
        group_id: group_id.to_string(),
        title: title.to_string(),
        count,
        text: text.trim().to_string(),
        updated_at: crate::license::now(),
    };
    let mut map = load_map(game);
    map.insert(entry.id.clone(), entry.clone());
    save_map(game, &map)?;

    let action = if write_slot(&addons, &map)? {
        if crate::wow::is_running() { "reload" } else { "none" }
    } else {
        if crate::wow::is_running() {
            return Err("Close World of Warcraft first, or update Nolvus Guides to install guides while WoW is running.".into());
        }
        let wrote = write_savedvars_fallback(game, &entry)?;
        if !wrote {
            return Err("Could not find SavedVariables/Nolvus_Guides.lua. Log into WoW once or update Nolvus Guides.".into());
        }
        "none"
    };

    Ok(InstallGuidesResult {
        group: group_id.to_string(),
        title: title.to_string(),
        count,
        action: action.to_string(),
    })
}

pub fn summary(game: &str) -> Value {
    let map = load_map(game);
    let items: Vec<Value> = map
        .values()
        .map(|g| json!({
            "id": g.id,
            "groupId": g.group_id,
            "title": g.title,
            "count": g.count,
            "updatedAt": g.updated_at,
        }))
        .collect();
    json!({ "game": game, "groups": items })
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn slot_roundtrip_and_normalize() {
        let d = std::env::temp_dir().join(format!("nlvguides{}", crate::license::now()));
        let core = d.join("Nolvus_Guides").join("Core");
        std::fs::create_dir_all(&core).unwrap();
        let f = core.join("InstalledGuides.lua");
        let orig = "-- Managed by Nolvus Launcher.\r\nlocal _, ns = ...\r\n";
        std::fs::write(&f, orig).unwrap();
        let mut map = BTreeMap::new();
        map.insert("group:horde".into(), CachedGuide {
            id: "group:horde".into(),
            group_id: "horde".into(),
            title: "Nolvus Guides - Horde".into(),
            count: 23,
            text: "!NLVG2!ABC==".into(),
            updated_at: 1795622000,
        });
        assert!(write_slot(&d, &map).unwrap());
        let written = std::fs::read_to_string(&f).unwrap();
        assert!(written.contains("Q.lockedGuides = {"));
        assert!(written.contains("group:horde"));
        assert_eq!(normalize_slot(written.as_bytes()), orig.as_bytes());
        let _ = std::fs::remove_dir_all(&d);
    }
}
