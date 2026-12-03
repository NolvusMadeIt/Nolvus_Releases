use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::path::Path;

fn unq(s: &str) -> String { s.trim().trim_end_matches(',').trim().trim_matches('"').to_string() }

fn kv(line: &str) -> Option<(String, String)> {
    let l = line.trim();
    if !l.starts_with("[\"") { return None; }
    let end = l.find("\"] = ")?;
    Some((l[2..end].to_string(), l[end + 5..].to_string()))
}

fn parse_alts(text: &str) -> BTreeMap<String, BTreeMap<String, String>> {
    let mut out = BTreeMap::new();
    let mut in_alts = false;
    let mut in_chars = false;
    let mut stack: Vec<String> = Vec::new();
    let mut cur_name = String::new();
    let mut tab: BTreeMap<String, String> = BTreeMap::new();
    let mut cur: BTreeMap<String, String> = BTreeMap::new();
    for raw in text.lines() {
        let line = raw.trim();
        if !in_alts {
            if line == "[\"alts\"] = {" { in_alts = true; }
            continue;
        }
        if !in_chars {
            if line == "[\"chars\"] = {" { in_chars = true; stack.clear(); }
            continue;
        }
        if line.starts_with('}') {
            if stack.is_empty() { break; }
            let closed = stack.pop().unwrap_or_default();
            if stack.is_empty() {
                if !cur_name.is_empty() { out.insert(cur_name.clone(), std::mem::take(&mut cur)); }
            } else if stack.len() == 2 && stack[1] == "tabs" && closed.is_empty() {
                if !cur.contains_key("guideTitle") && tab.contains_key("title") {
                    for k in ["title", "step", "count", "id"] {
                        if let Some(v) = tab.get(k) { cur.insert(format!("guide_{}", k), v.clone()); }
                    }
                    if let Some(t) = tab.get("title") { cur.insert("guideTitle".into(), t.clone()); }
                }
                tab.clear();
            }
            continue;
        }
        if line.ends_with('{') {
            let key = kv(line).map(|(k, _)| k).unwrap_or_default();
            if stack.is_empty() { cur_name = key.clone(); cur.clear(); }
            stack.push(key);
            if stack.len() == 1 { stack[0] = cur_name.clone(); }
            continue;
        }
        if let Some((k, v)) = kv(line) {
            if stack.len() == 1 { cur.insert(k, unq(&v)); }
            else if stack.len() == 3 && stack[1] == "tabs" { tab.insert(k, unq(&v)); }
        }
    }
    out
}

fn matches_folder(key: &str, folder: &str) -> bool {
    let k = key.to_lowercase();
    let f = folder.to_lowercase();
    k.replace(' ', "-") == f || k == f || k.starts_with(&format!("{}-", f))
}

fn subdirs(p: &Path) -> Vec<(String, std::path::PathBuf)> {
    std::fs::read_dir(p).map(|rd| rd.flatten().filter(|e| e.path().is_dir())
        .map(|e| (e.file_name().to_string_lossy().to_string(), e.path())).collect()).unwrap_or_default()
}

pub fn list() -> Value {
    let mut cards: Vec<Value> = Vec::new();
    for game in crate::worker::GAMES {
        let Some(dir) = crate::wow::game_dir(game) else { continue };
        let acc_root = dir.join("WTF").join("Account");
        for (acct, acct_path) in subdirs(&acc_root) {
            let alts = std::fs::read(acct_path.join("SavedVariables").join("NolvusQuests.lua"))
                .map(|b| parse_alts(&String::from_utf8_lossy(&b))).unwrap_or_default();
            for (realm, realm_path) in subdirs(&acct_path) {
                if realm.eq_ignore_ascii_case("SavedVariables") { continue; }
                for (name, char_path) in subdirs(&realm_path) {
                    if !char_path.join("SavedVariables").is_dir() { continue; }
                    let alt = alts.iter().find(|(k, _)| matches_folder(k, &name)).map(|(_, v)| v);
                    let g = |k: &str| alt.and_then(|a| a.get(k)).cloned();
                    let n = |k: &str| g(k).and_then(|v| v.parse::<f64>().ok());
                    let shown = g("name").unwrap_or_else(|| name.replace('-', " "));
                    cards.push(json!({
                        "game": game, "account": acct, "realm": realm, "folder": name, "name": shown,
                        "class": g("class"), "race": g("race"), "faction": g("faction"),
                        "level": n("level"), "zone": g("zone"), "xp": n("xp"), "xpMax": n("xpMax"),
                        "money": n("money"), "seen": n("seen"),
                        "guide": g("guideTitle").map(|t| json!({ "title": t, "step": n("guide_step"), "count": n("guide_count") })),
                        "hasData": alt.is_some(),
                    }));
                }
            }
        }
    }
    cards.sort_by(|a, b| {
        let sa = a["seen"].as_f64().unwrap_or(0.0);
        let sb = b["seen"].as_f64().unwrap_or(0.0);
        sb.partial_cmp(&sa).unwrap_or(std::cmp::Ordering::Equal)
            .then_with(|| a["name"].as_str().unwrap_or("").cmp(b["name"].as_str().unwrap_or("")))
    });
    json!({ "characters": cards })
}
