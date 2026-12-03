//! Optional addon modules (Rares, Talents, Dungeons, Collections, Studio Writer, Professions...).
//! The core folders always install; a module installs only when the player picked it. The pick is saved
//! per game. Every module comes from the same signed build as the core, so one signature covers all of it.
use crate::install::{FolderStatus, Manifest, Target};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};

/// Module ids in a signed build, with the folders of each.
pub fn modules(m: &Manifest) -> BTreeMap<String, Vec<String>> {
    let mut out: BTreeMap<String, Vec<String>> = BTreeMap::new();
    for f in &m.folders {
        if f.optional && !f.module.is_empty() { out.entry(f.module.clone()).or_default().push(f.name.clone()); }
    }
    out
}

/// Modules with at least one folder in the AddOns folder.
#[cfg_attr(not(test), allow(dead_code))]
pub fn installed(addons: &Path, m: &Manifest) -> BTreeSet<String> {
    modules(m).into_iter().filter(|(_, fs)| fs.iter().any(|f| addons.join(f).is_dir())).map(|(id, _)| id).collect()
}

/// The modules to keep installed: the saved pick, else all of them. Before modules were split out their
/// features were part of the core folder, so an update without a saved pick installs every module and nobody
/// loses a feature they had.
pub fn chosen(saved: Option<&Vec<String>>, _addons: Option<&Path>, m: &Manifest) -> BTreeSet<String> {
    let all = modules(m);
    if let Some(list) = saved { return list.iter().filter(|id| all.contains_key(*id)).cloned().collect(); }
    all.into_keys().collect()
}

pub fn saved_choice(game: &str) -> Option<Vec<String>> { crate::settings::load().modules.get(game).cloned() }

pub fn save_choice(game: &str, list: &BTreeSet<String>) -> Result<(), String> {
    let mut s = crate::settings::load();
    s.modules.insert(game.to_string(), list.iter().cloned().collect());
    crate::settings::save(&s)
}

/// Folders that belong on disk: every core folder plus the folders of the chosen modules.
pub fn wanted(m: &Manifest, chosen: &BTreeSet<String>) -> BTreeSet<String> {
    m.folders.iter().filter(|f| !f.optional || chosen.contains(&f.module)).map(|f| f.name.clone()).collect()
}

/// Per-folder decision: only wanted folders that are missing or differ from the signed build get written.
pub fn plan(status: &[FolderStatus], wanted: &BTreeSet<String>) -> BTreeSet<String> {
    status.iter().filter(|f| wanted.contains(&f.name) && f.state != "ok").map(|f| f.name.clone()).collect()
}

/// Keeps only the files of the given folders.
pub fn only(files: BTreeMap<PathBuf, Vec<u8>>, folders: &BTreeSet<String>) -> BTreeMap<PathBuf, Vec<u8>> {
    files.into_iter().filter(|(p, _)| p.components().next().map(|c| folders.contains(&c.as_os_str().to_string_lossy().to_string())).unwrap_or(false)).collect()
}

#[derive(Serialize)]
pub struct Removed { pub module: String, pub folders: Vec<String>, pub action: String }

/// Deletes a module's folders straight away. No backup copy is made.
pub fn remove(t: &Target, m: &Manifest, module: &str) -> Result<Removed, String> {
    let all = modules(m);
    let folders = all.get(module).ok_or("That module is not in the signed build")?;
    let there: Vec<String> = folders.iter().filter(|f| crate::install::folder_ok(f) && !crate::config::MAIN_FOLDERS.contains(&f.as_str()) && t.addons.join(f).is_dir()).cloned().collect();
    for f in &there {
        std::fs::remove_dir_all(t.addons.join(f)).map_err(|e| format!("{f}: {e}"))?;
    }
    let action = if there.is_empty() { "none" } else if crate::wow::is_running() { "restart" } else { "none" };
    Ok(Removed { module: module.into(), folders: there, action: action.into() })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::install::{Folder, ZipInfo};

    fn folder(name: &str, module: &str) -> Folder {
        Folder { name: name.into(), version: "2.0.1".into(), title: name.into(), files: 1, bytes: 1, optional: !module.is_empty(), module: module.into() }
    }
    fn manifest() -> Manifest {
        Manifest { format: "NLVMAN1".into(), game: "forever".into(), version: "2.0.1".into(), built: String::new(),
            zip: ZipInfo { name: "z".into(), size: 1, sha256: "0".repeat(64) },
            folders: vec![folder("Nolvus_Guides", ""), folder("Nolvus_Pack", ""), folder("Nolvus_Rares", "rares"),
                folder("Nolvus_Professions", "professions"), folder("Nolvus_Professions_Horde", "professions"), folder("Nolvus_StudioWriter", "studiowriter")],
            files: vec![] }
    }
    fn st(name: &str, state: &str) -> FolderStatus {
        FolderStatus { name: name.into(), title: name.into(), version: "2.0.1".into(), installed: None, state: state.into(), changed: 0, missing: 0, extra: 0, optional: false, module: String::new(), newer: false }
    }
    fn tmp(tag: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("nolvus-mod-test-{tag}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn groups_modules() {
        let m = modules(&manifest());
        assert_eq!(m.len(), 3);
        assert_eq!(m["professions"], vec!["Nolvus_Professions".to_string(), "Nolvus_Professions_Horde".to_string()]);
    }
    #[test]
    fn first_install_takes_all_and_saved_pick_wins() {
        let m = manifest();
        assert_eq!(chosen(None, None, &m).len(), 3);
        let saved = vec!["rares".to_string(), "gone".to_string()];
        let c = chosen(Some(&saved), None, &m);
        assert_eq!(c.into_iter().collect::<Vec<_>>(), vec!["rares".to_string()]);
    }
    #[test]
    fn installed_lists_modules_on_disk() {
        let m = manifest();
        let a = tmp("keep");
        std::fs::create_dir_all(a.join("Nolvus_Guides")).unwrap();
        std::fs::create_dir_all(a.join("Nolvus_Professions_Horde")).unwrap();
        assert_eq!(installed(&a, &m).into_iter().collect::<Vec<_>>(), vec!["professions".to_string()]);
        assert_eq!(chosen(None, Some(&a), &m).len(), 3);
        let _ = std::fs::remove_dir_all(&a);
    }
    #[test]
    fn wanted_and_plan() {
        let m = manifest();
        let c: BTreeSet<String> = ["rares".to_string()].into_iter().collect();
        let w = wanted(&m, &c);
        assert!(w.contains("Nolvus_Guides") && w.contains("Nolvus_Pack") && w.contains("Nolvus_Rares"));
        assert!(!w.contains("Nolvus_Professions") && !w.contains("Nolvus_StudioWriter"));
        let status = vec![st("Nolvus_Guides", "ok"), st("Nolvus_Pack", "update"), st("Nolvus_Rares", "missing"), st("Nolvus_StudioWriter", "missing")];
        let p = plan(&status, &w);
        assert_eq!(p.into_iter().collect::<Vec<_>>(), vec!["Nolvus_Pack".to_string(), "Nolvus_Rares".to_string()]);
    }
    #[test]
    fn only_keeps_folders() {
        let mut files = BTreeMap::new();
        files.insert(PathBuf::from("Nolvus_Guides/a.lua"), vec![1]);
        files.insert(PathBuf::from("Nolvus_Rares/b.lua"), vec![2]);
        let keep: BTreeSet<String> = ["Nolvus_Rares".to_string()].into_iter().collect();
        let out = only(files, &keep);
        assert_eq!(out.len(), 1);
        assert!(out.contains_key(&PathBuf::from("Nolvus_Rares/b.lua")));
    }
    #[test]
    fn remove_deletes_without_backup() {
        let m = manifest();
        let a = tmp("rm-addons");
        std::fs::create_dir_all(a.join("Nolvus_Guides")).unwrap();
        std::fs::create_dir_all(a.join("Nolvus_Professions")).unwrap();
        std::fs::write(a.join("Nolvus_Professions/Guides.lua"), b"x").unwrap();
        let t = Target { addons: a.clone() };
        let r = remove(&t, &m, "professions").unwrap();
        assert_eq!(r.folders, vec!["Nolvus_Professions".to_string()]);
        assert!(!a.join("Nolvus_Professions").exists());
        assert!(a.join("Nolvus_Guides").is_dir());
        let left: Vec<_> = std::fs::read_dir(&a).unwrap().flatten().map(|e| e.file_name()).collect();
        assert_eq!(left.len(), 1);
        assert!(remove(&t, &m, "nope").is_err());
        let _ = std::fs::remove_dir_all(&a);
    }
}
