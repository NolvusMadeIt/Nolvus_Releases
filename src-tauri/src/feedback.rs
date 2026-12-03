//! In-game feedback: the addon saves reports in NolvusDB.feedback (SavedVariables, written on /reload or
//! log out). This reads them and sends new ones to the site, which files them on the Nolvus project.
use serde_json::json;
use std::collections::BTreeSet;

#[derive(Debug, Clone, PartialEq)]
pub struct Item { pub id: String, pub kind: String, pub text: String, pub chr: String, pub ver: String, pub at: i64, pub title: String, pub report: String, pub shots: Vec<i64> }

/// The entries of `["feedback"] = { {...}, ... }` in a SavedVariables file.
pub fn parse(src: &str) -> Vec<Item> {
    let Some(start) = src.find("[\"feedback\"] = {") else { return vec![] };
    let b = src.as_bytes();
    let mut i = start + "[\"feedback\"] = {".len();
    let (mut out, mut depth, mut from) = (Vec::new(), 0i32, 0usize);
    while i < b.len() {
        match b[i] {
            b'"' => { i += 1; while i < b.len() && b[i] != b'"' { if b[i] == b'\\' { i += 1; } i += 1; } }
            b'{' => { if depth == 0 { from = i; } depth += 1; }
            b'}' => { if depth == 0 { break; } depth -= 1; if depth == 0 { if let Some(it) = entry(&src[from..=i]) { out.push(it); } } }
            _ => {}
        }
        i += 1;
    }
    out
}

fn entry(s: &str) -> Option<Item> {
    let get = |k: &str| -> Option<String> {
        let p = s.find(&format!("[\"{k}\"] = "))? + k.len() + 7;
        let r = &s[p..];
        if let Some(r) = r.strip_prefix('"') {
            let (mut v, mut it) = (String::new(), r.chars());
            while let Some(c) = it.next() {
                match c {
                    '"' => return Some(v),
                    '\\' => match it.next()? { 'n' => v.push('\n'), 't' => v.push('\t'), 'r' => {}, '\n' => v.push('\n'), o => v.push(o) },
                    c => v.push(c),
                }
            }
            None
        } else { Some(r.chars().take_while(|c| c.is_ascii_digit() || *c == '-').collect()) }
    };
    let id = get("id")?;
    if id.is_empty() || id.len() > 40 { return None; }
    Some(Item { id, kind: get("kind").unwrap_or_default(), text: get("text").unwrap_or_default(), chr: get("char").unwrap_or_default(),
        ver: get("ver").unwrap_or_default(), at: get("at").and_then(|v| v.parse().ok()).unwrap_or(0),
        title: get("title").unwrap_or_default(), report: get("report").unwrap_or_default(), shots: shots(s) })
}

fn shots(s: &str) -> Vec<i64> {
    let Some(p) = s.find("[\"shots\"] = {") else { return vec![] };
    let r = &s[p + 12..];
    let r = &r[..r.find('}').unwrap_or(r.len())];
    r.split(|c: char| !c.is_ascii_digit()).filter_map(|n| n.parse().ok()).filter(|n: &i64| *n > 1_000_000_000).take(3).collect()
}

fn sent_file() -> std::path::PathBuf { crate::paths::data_dir().join("feedback-sent.json") }

/// The game's screenshot files taken at the times the addon recorded (up to 3).
fn find_shots(dir: &std::path::Path, times: &[i64]) -> Vec<std::path::PathBuf> {
    let Ok(rd) = std::fs::read_dir(dir.join("Screenshots")) else { return vec![] };
    let files: Vec<(std::path::PathBuf, i64)> = rd.flatten().filter_map(|e| {
        let p = e.path();
        let ext = p.extension()?.to_str()?.to_ascii_lowercase();
        if ext != "jpg" && ext != "jpeg" && ext != "png" { return None; }
        let t = e.metadata().ok()?.modified().ok()?.duration_since(std::time::UNIX_EPOCH).ok()?.as_secs() as i64;
        Some((p, t))
    }).collect();
    let mut out = Vec::new();
    for t in times.iter().take(3) {
        if let Some((p, _)) = files.iter().filter(|(p, ft)| *ft >= t - 3 && *ft <= t + 20 && !out.contains(p)).min_by_key(|(_, ft)| (ft - t).abs()) { out.push(p.clone()); }
    }
    out
}

async fn upload_shot(game: &str, id: &str, n: usize, path: &std::path::Path) -> Result<(), String> {
    let bytes = std::fs::read(path).map_err(|e| e.to_string())?;
    if bytes.len() > 4_000_000 { return Ok(()); }
    let mime = if path.extension().and_then(|e| e.to_str()).map(|e| e.eq_ignore_ascii_case("png")).unwrap_or(false) { "image/png" } else { "image/jpeg" };
    let token = crate::secure_store::load_token().ok_or("NOT_SIGNED_IN")?;
    let res = crate::api::client().post(format!("{}/api/feedback/shot?game={game}&id={id}&n={n}", crate::config::API_BASE))
        .bearer_auth(token).header("Content-Type", mime).body(bytes).send().await.map_err(|e| e.to_string())?;
    if !res.status().is_success() { return Err(crate::api::error_text(res).await); }
    Ok(())
}

/// Sends queued reports (with their screenshots) the site hasn't taken yet. Remembers which went through;
/// anything that fails is tried again next round. Returns how many were sent.
pub async fn send_new() -> Result<usize, String> {
    let mut sent: BTreeSet<String> = std::fs::read(sent_file()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    let mut count = 0;
    let mut last_err = None;
    for g in crate::worker::GAMES {
        let Some(dir) = crate::wow::game_dir(g) else { continue };
        let Ok(accts) = std::fs::read_dir(dir.join("WTF").join("Account")) else { continue };
        let mut items: Vec<Item> = Vec::new();
        for a in accts.flatten() {
            let Ok(src) = std::fs::read_to_string(a.path().join("SavedVariables").join("Nolvus_Guides.lua")) else { continue };
            for it in parse(&src) { if !sent.contains(&it.id) && !items.iter().any(|x| x.id == it.id) { items.push(it); } }
        }
        for it in items.into_iter().take(10) {
            let files = find_shots(&dir, &it.shots);
            let mut ok = true;
            for (n, f) in files.iter().enumerate() {
                if let Err(e) = upload_shot(g, &it.id, n + 1, f).await { last_err = Some(e); ok = false; break; }
            }
            if !ok { continue; }
            let body = json!({ "game": g, "items": [{ "id": it.id, "kind": it.kind, "text": it.text, "title": it.title, "report": it.report,
                "char": it.chr, "ver": it.ver, "at": it.at, "shots": files.len() }] });
            match crate::api::post("/api/feedback", body).await {
                Ok(r) => if r["accepted"].as_array().map(|a| a.iter().any(|v| v.as_str() == Some(it.id.as_str()))).unwrap_or(false) { sent.insert(it.id.clone()); count += 1; },
                Err(e) => last_err = Some(e),
            }
        }
    }
    while sent.len() > 1000 { let f = sent.iter().next().cloned().unwrap(); sent.remove(&f); }
    let _ = std::fs::write(sent_file(), serde_json::to_vec(&sent).unwrap_or_default());
    match (count, last_err) { (0, Some(e)) => Err(e), _ => Ok(count) }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn reads_saved_variables() {
        let src = "NolvusDB = {\n[\"x\"] = 1,\n[\"feedback\"] = {\n{\n[\"text\"] = \"it {broke} \\\"here\\\"\\\nline 2\",\n[\"id\"] = \"1795-12\",\n[\"kind\"] = \"bug\",\n[\"at\"] = 1795,\n[\"char\"] = \"Moa-Realm\",\n}, -- [1]\n{\n[\"id\"] = \"1796-1\",\n[\"kind\"] = \"idea\",\n[\"text\"] = \"more\",\n}, -- [2]\n},\n[\"y\"] = { [\"id\"] = \"no\" },\n}\n";
        let l = parse(src);
        assert_eq!(l.len(), 2);
        assert_eq!(l[0].text, "it {broke} \"here\"\nline 2");
        assert_eq!((l[0].id.as_str(), l[0].kind.as_str(), l[0].at, l[0].chr.as_str()), ("1795-12", "bug", 1795, "Moa-Realm"));
        assert_eq!(l[1].kind, "idea");
        assert!(parse("NolvusDB = {}").is_empty());
        let r = parse("[\"feedback\"] = {\n{\n[\"shots\"] = {\n1795040000, -- [1]\n1795040010, -- [2]\n},\n[\"report\"] = \"**What** x\\\n```\\\nlog\",\n[\"id\"] = \"9-9\",\n[\"title\"] = \"T\",\n},\n}");
        assert_eq!(r[0].shots, vec![1795040000, 1795040010]);
        assert_eq!((r[0].report.as_str(), r[0].title.as_str()), ("**What** x\n```\nlog", "T"));
    }
}
