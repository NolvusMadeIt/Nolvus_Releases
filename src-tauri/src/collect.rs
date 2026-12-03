//! World data: reads Nolvus_Collector SavedVariables and sends new rows to the site.
use serde_json::{json, Value};
use std::collections::BTreeSet;
use std::path::Path;

const MAX_BATCH: usize = 2000;
const MAX_BODY: usize = 262144;

#[derive(Debug, Clone, PartialEq)]
pub struct Rec {
    pub kind: String,
    pub id: i64,
    pub name: String,
    pub level: i64,
    pub role: String,
    pub ent: String,
    pub map: i64,
    pub x: f64,
    pub y: f64,
    pub items: String,
    pub line: String,
}

fn parse_lines_block(src: &str) -> Vec<String> {
    let Some(start) = src.find("[\"lines\"] = {") else { return vec![] };
    let b = src.as_bytes();
    let mut i = start + "[\"lines\"] = {".len();
    let (mut out, mut depth) = (Vec::new(), 0i32);
    while i < b.len() {
        match b[i] {
            b'"' => {
                i += 1;
                let mut v = String::new();
                while i < b.len() && b[i] != b'"' {
                    if b[i] == b'\\' {
                        i += 1;
                        if i >= b.len() { break; }
                        match b[i] {
                            b'n' => v.push('\n'),
                            b't' => v.push('\t'),
                            b'r' => {},
                            o => v.push(o as char),
                        }
                    } else {
                        v.push(b[i] as char);
                    }
                    i += 1;
                }
                if depth == 0 && !v.is_empty() { out.push(v); }
            }
            b'{' => depth += 1,
            b'}' => { if depth == 0 { break; } depth -= 1; if depth == 0 { break; } }
            _ => {}
        }
        i += 1;
    }
    out
}

fn rec(line: &str) -> Option<Rec> {
    let p: Vec<&str> = line.split('\t').collect();
    if p.is_empty() || p[0].len() > 2 { return None; }
    let kind = p[0].to_string();
    let get_i = |n: usize| p.get(n).and_then(|s| s.parse::<i64>().ok()).unwrap_or(0);
    let get_f = |n: usize| p.get(n).and_then(|s| s.parse::<f64>().ok()).unwrap_or(0.0);
    let get_s = |n: usize| p.get(n).unwrap_or(&"").chars().take(120).collect::<String>();
    let r = match kind.as_str() {
        "n" | "o" if p.len() >= 7 => Rec { kind, id: get_i(1), name: get_s(2), level: get_i(3), role: String::new(), ent: String::new(), map: get_i(4), x: get_f(5), y: get_f(6), items: String::new(), line: line.to_string() },
        "v" if p.len() >= 6 => Rec { kind, id: get_i(1), name: String::new(), level: 0, role: String::new(), ent: String::new(), map: get_i(2), x: get_f(3), y: get_f(4), items: get_s(5), line: line.to_string() },
        "g" if p.len() >= 8 => Rec { kind, id: get_i(1), name: String::new(), level: 0, role: get_s(2), ent: get_s(3), map: get_i(5), x: get_f(6), y: get_f(7), items: String::new(), line: line.to_string() }.with_ent_id(get_i(4)),
        "q" if p.len() >= 6 => Rec { kind, id: get_i(1), name: String::new(), level: 0, role: get_s(2), ent: String::new(), map: get_i(3), x: get_f(4), y: get_f(5), items: String::new(), line: line.to_string() },
        _ => return None,
    };
    if r.id <= 0 && r.kind != "q" && r.kind != "g" { return None; }
    if r.kind == "g" && (r.id <= 0 || get_i_line(line, 4) <= 0) { return None; }
    if r.kind == "q" && r.id <= 0 { return None; }
    Some(r)
}

impl Rec {
    fn with_ent_id(mut self, id: i64) -> Self { self.level = id; self }
}

fn get_i_line(line: &str, n: usize) -> i64 {
    line.split('\t').nth(n).and_then(|s| s.parse().ok()).unwrap_or(0)
}

pub fn parse(src: &str) -> Vec<Rec> {
    let mut out = Vec::new();
    let mut seen = BTreeSet::new();
    for line in parse_lines_block(src) {
        if let Some(r) = rec(&line) {
            if seen.insert(r.line.clone()) { out.push(r); }
        }
    }
    out
}

fn sent_file() -> std::path::PathBuf { crate::paths::data_dir().join("collect-sent.json") }
fn status_file() -> std::path::PathBuf { crate::paths::data_dir().join("collect-status.json") }

#[derive(serde::Serialize, serde::Deserialize, Clone, Default)]
pub struct Status {
    pub last_upload: String,
    pub npcs: u64,
    pub vendors: u64,
    pub givers: u64,
    pub quests: u64,
    pub error: String,
}

pub fn status() -> Status {
    std::fs::read(status_file()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
}

fn save_status(s: &Status) {
    let _ = std::fs::write(status_file(), serde_json::to_vec_pretty(s).unwrap_or_default());
}

fn to_json(r: &Rec) -> Value {
    let mut o = json!({ "k": r.kind, "id": r.id, "map": r.map, "x": r.x, "y": r.y, "line": r.line });
    if !r.name.is_empty() { o["name"] = json!(r.name); }
    if r.kind == "g" { o["nid"] = json!(r.level); }
    else if r.level != 0 { o["level"] = json!(r.level); }
    if !r.role.is_empty() { o["role"] = json!(r.role); }
    if !r.ent.is_empty() { o["ent"] = json!(r.ent); }
    if !r.items.is_empty() { o["items"] = json!(r.items); }
    o
}

fn gather() -> Vec<(String, Rec)> {
    let mut out = Vec::new();
    let mut seen = BTreeSet::new();
    for g in crate::worker::GAMES {
        if g != "forever" { continue; }
        let Some(dir) = crate::wow::game_dir(g) else { continue };
        let Ok(accts) = std::fs::read_dir(dir.join("WTF").join("Account")) else { continue };
        for a in accts.flatten() {
            let path = a.path().join("SavedVariables").join("Nolvus_Collector.lua");
            let Ok(src) = std::fs::read_to_string(&path) else { continue };
            for it in parse(&src) {
                if seen.insert(it.line.clone()) { out.push((g.to_string(), it)); }
            }
        }
    }
    out
}

/// Sends new collector rows when the setting is on. Remembers what already went through.
pub async fn send_new() -> Result<Status, String> {
    let mut st = status();
    if !crate::settings::load().collect_data { return Ok(st); }
    let mut sent: BTreeSet<String> = std::fs::read(sent_file()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    let items: Vec<(String, Rec)> = gather().into_iter().filter(|(_, r)| !sent.contains(&r.line)).collect();
    if items.is_empty() { st.error.clear(); save_status(&st); return Ok(st); }

    let mut last_err = None;
    let mut i = 0;
    while i < items.len() {
        let game = items[i].0.clone();
        let mut batch = Vec::new();
        let mut bytes = 64usize;
        while i < items.len() && items[i].0 == game && batch.len() < MAX_BATCH {
            let v = to_json(&items[i].1);
            let n = serde_json::to_vec(&v).map(|b| b.len()).unwrap_or(80);
            if !batch.is_empty() && bytes + n > MAX_BODY { break; }
            bytes += n;
            batch.push((items[i].1.line.clone(), v, items[i].1.kind.clone()));
            i += 1;
        }
        let body = json!({ "game": game, "records": batch.iter().map(|(_, v, _)| v.clone()).collect::<Vec<_>>() });
        match crate::api::post("/api/collect", body).await {
            Ok(r) => {
                let accepted = r["accepted"].as_u64().unwrap_or(batch.len() as u64);
                if r["ok"] == true || accepted > 0 {
                    for (line, _, kind) in &batch {
                        sent.insert(line.clone());
                        match kind.as_str() {
                            "n" | "o" => st.npcs += 1,
                            "v" => st.vendors += 1,
                            "g" => st.givers += 1,
                            "q" => st.quests += 1,
                            _ => {}
                        }
                    }
                    st.last_upload = chrono_now();
                    st.error.clear();
                } else {
                    last_err = Some(r["error"].as_str().unwrap_or("Upload was refused").to_string());
                }
            }
            Err(e) => { last_err = Some(e); break; }
        }
    }
    while sent.len() > 20000 { let f = sent.iter().next().cloned().unwrap(); sent.remove(&f); }
    let _ = std::fs::write(sent_file(), serde_json::to_vec(&sent).unwrap_or_default());
    if let Some(e) = last_err { st.error = e.chars().take(200).collect(); }
    save_status(&st);
    if !st.error.is_empty() && st.last_upload.is_empty() { Err(st.error.clone()) } else { Ok(st) }
}

fn chrono_now() -> String {
    let t = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0);
    format!("{t}")
}

#[allow(dead_code)]
pub fn has_file(dir: &Path) -> bool {
    std::fs::read_dir(dir.join("WTF").join("Account")).ok().map(|rd| rd.flatten().any(|a| a.path().join("SavedVariables").join("Nolvus_Collector.lua").is_file())).unwrap_or(false)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reads_saved_variables() {
        let src = "NolvusCollectorDB = {\n[\"v\"] = 1,\n[\"lines\"] = {\n\"n\\t197\\tMarshal McBride\\t1\\t1429\\t48.9\\t41.6\", -- [1]\n\"v\\t197\\t1429\\t48.9\\t41.6\\t159,1179\",\n\"g\\t7\\ts\\tc\\t197\\t1429\\t48.9\\t41.6\",\n\"q\\t7\\ta\\t1429\\t48.9\\t41.6\",\n},\n}\n";
        let l = parse(src);
        assert_eq!(l.len(), 4);
        assert_eq!((l[0].kind.as_str(), l[0].id, l[0].name.as_str(), l[0].map), ("n", 197, "Marshal McBride", 1429));
        assert!((l[0].x - 48.9).abs() < 0.01);
        assert_eq!(l[1].items, "159,1179");
        assert_eq!((l[2].role.as_str(), l[2].ent.as_str(), l[2].level), ("s", "c", 197));
        assert_eq!((l[3].role.as_str(), l[3].map), ("a", 1429));
        assert!(parse("NolvusCollectorDB = {}").is_empty());
    }
}
