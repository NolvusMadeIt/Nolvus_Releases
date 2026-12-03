//! Guides straight from the public Nolvus repo: the Alliance or Horde guide folder plus the shared guides folder.
//! The launcher compares every file with the repo (git blob hash), downloads only what differs, and keeps the folders current.
use futures_util::StreamExt;
use serde_json::{json, Value};
use sha1::{Digest, Sha1};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, OnceLock};

const REPO: &str = "NolvusMadeIt/Nolvus_Forever";
const BRANCH: &str = "main";
const SHARED: &str = "NolvusQuests_Guides";
const GAME: &str = "forever";
const TREE_TTL: i64 = 120;

pub const GROUPS: [(&str, &str, &str); 2] = [
    ("alliance", "Alliance", "NolvusQuests_Guides_Alliance"),
    ("horde", "Horde", "NolvusQuests_Guides_Horde"),
];

const ADDON: &str = "addon";
const PREFIX: &str = "NolvusQuests";

fn is_guide_folder(top: &str) -> bool { top == SHARED || GROUPS.iter().any(|g| g.2 == top) }

fn folders(group: &str, remote: &BTreeMap<String, String>) -> Option<Vec<String>> {
    if group == ADDON {
        let tops: BTreeSet<String> = remote.keys().filter_map(|k| k.split('/').next()).filter(|t| !is_guide_folder(t)).map(|t| t.to_string()).collect();
        return Some(tops.into_iter().collect());
    }
    GROUPS.iter().find(|g| g.0 == group).map(|g| vec![SHARED.to_string(), g.2.to_string()])
}

fn busy() -> &'static tokio::sync::Mutex<()> { static B: OnceLock<tokio::sync::Mutex<()>> = OnceLock::new(); B.get_or_init(|| tokio::sync::Mutex::new(())) }
fn cache() -> &'static Mutex<Option<(i64, BTreeMap<String, String>)>> { static C: OnceLock<Mutex<Option<(i64, BTreeMap<String, String>)>>> = OnceLock::new(); C.get_or_init(|| Mutex::new(None)) }

fn client() -> reqwest::Client {
    reqwest::Client::builder()
        .user_agent(concat!("NolvusLauncher/", env!("CARGO_PKG_VERSION")))
        .timeout(std::time::Duration::from_secs(120))
        .build()
        .expect("http client")
}

pub fn blob_sha(data: &[u8]) -> String {
    let mut h = Sha1::new();
    h.update(format!("blob {}\0", data.len()).as_bytes());
    h.update(data);
    hex::encode(h.finalize())
}

fn path_ok(p: &str, allowed: &[String]) -> bool {
    let top = p.split('/').next().unwrap_or("");
    allowed.iter().any(|a| a == top) && p.contains('/') && !p.contains('\\') && !p.contains(':')
        && p.split('/').all(|s| !s.is_empty() && s != "." && s != "..")
}

/// path -> blob sha for every file in the guide folders (cached for a couple of minutes).
async fn tree(force: bool) -> Result<BTreeMap<String, String>, String> {
    let now = crate::license::now();
    if !force {
        if let Some((t, m)) = cache().lock().map_err(|e| e.to_string())?.as_ref() { if now - *t < TREE_TTL { return Ok(m.clone()); } }
    }
    let url = format!("https://api.github.com/repos/{REPO}/git/trees/{BRANCH}?recursive=1");
    let res = client().get(url).header("Accept", "application/vnd.github+json").send().await.map_err(|_| "Could not reach GitHub. Check the connection.".to_string())?;
    if res.status() == 403 || res.status() == 429 { return Err("GitHub asked the launcher to slow down. It will try again shortly.".into()); }
    if !res.status().is_success() { return Err(format!("GitHub answered {}", res.status())); }
    let v: Value = res.json().await.map_err(|e| e.to_string())?;
    if v["truncated"] == true { return Err("The repo listing was too large to read.".into()); }
    let mut m = BTreeMap::new();
    for e in v["tree"].as_array().cloned().unwrap_or_default() {
        if e["type"] != "blob" { continue; }
        let (p, s) = (e["path"].as_str().unwrap_or(""), e["sha"].as_str().unwrap_or(""));
        let top = p.split('/').next().unwrap_or("").to_string();
        if top.starts_with(PREFIX) && path_ok(p, &[top]) { m.insert(p.to_string(), s.to_string()); }
    }
    *cache().lock().map_err(|e| e.to_string())? = Some((now, m.clone()));
    Ok(m)
}

fn local_files(addons: &Path, folder: &str) -> BTreeMap<String, PathBuf> {
    fn walk(base: &Path, dir: &Path, out: &mut BTreeMap<String, PathBuf>) {
        if let Ok(rd) = std::fs::read_dir(dir) {
            for e in rd.flatten() {
                let p = e.path();
                if p.is_dir() { walk(base, &p, out); }
                else if let Ok(rel) = p.strip_prefix(base) { out.insert(rel.to_string_lossy().replace('\\', "/"), p); }
            }
        }
    }
    let mut out = BTreeMap::new();
    let root = addons.join(folder);
    if root.is_dir() { walk(addons, &root, &mut out); }
    out
}

struct Plan { download: Vec<String>, stale: Vec<PathBuf>, new_folder: bool, toc_changed: bool }

fn plan(addons: &Path, remote: &BTreeMap<String, String>, group: &str) -> Plan {
    let mut p = Plan { download: vec![], stale: vec![], new_folder: false, toc_changed: false };
    for folder in folders(group, remote).unwrap_or_default() {
        if !addons.join(&folder).is_dir() { p.new_folder = true; }
        let local = local_files(addons, &folder);
        let prefix = format!("{folder}/");
        for (path, sha) in remote.iter().filter(|(k, _)| k.starts_with(&prefix)) {
            let same = local.get(path).and_then(|f| std::fs::read(f).ok()).map(|d| blob_sha(&d) == *sha).unwrap_or(false);
            if !same {
                p.download.push(path.clone());
                if path.to_ascii_lowercase().ends_with(".toc") { p.toc_changed = true; }
            }
        }
        for (path, file) in &local {
            if !remote.contains_key(path) && !path.ends_with(".nolvus-tmp") { p.stale.push(file.clone()); }
        }
    }
    p
}

fn installed_on_disk(addons: &Path, group: &str) -> bool {
    if group == ADDON { return addons.join(PREFIX).is_dir() && crate::wow::toc_version(&addons.join(PREFIX)).is_some(); }
    GROUPS.iter().find(|g| g.0 == group).map(|g| addons.join(g.2).is_dir() && crate::wow::toc_version(&addons.join(g.2)).is_some()).unwrap_or(false)
}

/// Every group with what is on disk and whether the repo has something newer.
pub async fn status(force: bool) -> Value {
    let addons = crate::wow::addons_dir(GAME);
    let remote = tree(force).await;
    let err = remote.as_ref().err().cloned();
    let mut groups = vec![];
    for (id, title, folder) in GROUPS {
        let Some(a) = addons.clone() else { groups.push(json!({ "groupId": id, "title": title, "installed": false, "update": false })); continue };
        let installed = installed_on_disk(&a, id);
        let version = crate::wow::toc_version(&a.join(folder));
        let mut update = false;
        let mut changed = 0usize;
        if let (true, Ok(r)) = (installed, remote.as_ref()) {
            let (r2, a2, g2) = (r.clone(), a.clone(), id.to_string());
            let pl = tauri::async_runtime::spawn_blocking(move || plan(&a2, &r2, &g2)).await.ok();
            if let Some(pl) = pl { changed = pl.download.len() + pl.stale.len(); update = changed > 0; }
        }
        groups.push(json!({ "groupId": id, "title": title, "installed": installed, "version": version, "update": update, "changed": changed }));
    }
    if let Some(a) = addons.clone() {
        let installed = installed_on_disk(&a, ADDON);
        let version = crate::wow::toc_version(&a.join(PREFIX));
        let mut update = false;
        let mut changed = 0usize;
        if let (true, Ok(r)) = (installed, remote.as_ref()) {
            let (r2, a2) = (r.clone(), a.clone());
            let pl = tauri::async_runtime::spawn_blocking(move || plan(&a2, &r2, ADDON)).await.ok();
            if let Some(pl) = pl { changed = pl.download.len() + pl.stale.len(); update = changed > 0; }
        }
        groups.push(json!({ "groupId": ADDON, "title": "Addon", "installed": installed, "version": version, "update": update, "changed": changed }));
    }
    json!({ "groups": groups, "gameFound": addons.is_some(), "error": err, "checked": crate::license::now() })
}

pub struct Synced { pub group: String, pub title: String, pub files: usize, pub removed: usize, pub action: String }

/// Installs or updates one group's folders from the repo.
pub async fn sync(group: &str) -> Result<Synced, String> {
    let _g = busy().lock().await;
    let title = if group == ADDON { "Addon".to_string() } else { GROUPS.iter().find(|g| g.0 == group).map(|g| g.1).unwrap_or("Guides").to_string() };
    let addons = crate::wow::addons_dir(GAME).ok_or("Game folder not found. Set it in Settings.")?;
    let remote = tree(true).await?;
    let allowed = folders(group, &remote).ok_or("Unknown guide group")?;
    let (r2, a2, g2) = (remote.clone(), addons.clone(), group.to_string());
    let pl = tauri::async_runtime::spawn_blocking(move || plan(&a2, &r2, &g2)).await.map_err(|e| e.to_string())?;
    if group != ADDON && !remote.keys().any(|k| k.starts_with(&format!("{}/", allowed[1]))) { return Err("These guides are not in the repo yet.".into()); }

    let c = client();
    let results: Vec<Result<(String, Vec<u8>), String>> = futures_util::stream::iter(pl.download.iter().cloned().map(|path| {
        let c = c.clone();
        let want = remote.get(&path).cloned().unwrap_or_default();
        async move {
            if !path_ok(&path, &[path.split('/').next().unwrap_or("").to_string()]) { return Err(format!("Bad path {path}")); }
            let mut u = url::Url::parse("https://raw.githubusercontent.com").map_err(|e| e.to_string())?;
            { let mut seg = u.path_segments_mut().map_err(|_| "bad url".to_string())?; for s in ["NolvusMadeIt", "Nolvus_Forever", BRANCH].into_iter().chain(path.split('/')) { seg.push(s); } }
            let mut last = String::new();
            for _ in 0..3 {
                match c.get(u.clone()).send().await {
                    Ok(r) if r.status().is_success() => match r.bytes().await {
                        Ok(b) if blob_sha(&b) == want => return Ok((path, b.to_vec())),
                        Ok(_) => last = format!("{path}: download did not match the repo yet"),
                        Err(e) => last = e.to_string(),
                    },
                    Ok(r) => last = format!("{path}: {}", r.status()),
                    Err(e) => last = e.to_string(),
                }
                tokio::time::sleep(std::time::Duration::from_secs(2)).await;
            }
            Err(last)
        }
    })).buffer_unordered(8).collect().await;

    let mut files = vec![];
    for r in results { files.push(r?); }
    let (a3, stale, n) = (addons.clone(), pl.stale.clone(), files.len());
    let removed = tauri::async_runtime::spawn_blocking(move || -> Result<usize, String> {
        for (path, data) in &files {
            let target = a3.join(path);
            if let Some(parent) = target.parent() { std::fs::create_dir_all(parent).map_err(|e| e.to_string())?; }
            let tmp = target.with_file_name(format!("{}.nolvus-tmp", target.file_name().unwrap().to_string_lossy()));
            std::fs::write(&tmp, data).map_err(|e| format!("{path}: {e}"))?;
            std::fs::rename(&tmp, &target).map_err(|e| format!("{path}: {e}"))?;
        }
        let mut gone = 0;
        for f in &stale { if std::fs::remove_file(f).is_ok() { gone += 1; } }
        Ok(gone)
    }).await.map_err(|e| e.to_string())??;

    let action = if n == 0 && removed == 0 { "none" } else if !crate::wow::is_running() { "none" } else if pl.new_folder || pl.toc_changed { "restart" } else { "reload" };
    Ok(Synced { group: group.into(), title, files: n, removed, action: action.into() })
}

/// Groups that are installed on disk (these are the ones kept up to date).
pub fn installed_groups() -> Vec<String> {
    let Some(a) = crate::wow::addons_dir(GAME) else { return vec![] };
    GROUPS.iter().filter(|g| installed_on_disk(&a, g.0)).map(|g| g.0.to_string()).collect()
}

#[cfg(test)]
mod tests {
    #[test]
    fn git_blob_hash() { assert_eq!(super::blob_sha(b"hello\n"), "ce013625030ba8dba906f756967f9e9ca394464a"); }
}
