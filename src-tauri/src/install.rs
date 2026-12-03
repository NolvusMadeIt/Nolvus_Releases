//! Signed install: verify the signed manifest -> download -> check every file -> install (no backup copies; a failed write is undone from memory).
use ed25519_dalek::{Signature, VerifyingKey};
use futures_util::StreamExt;
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::{BTreeMap, BTreeSet};
use std::io::Read;
use std::path::{Component, Path, PathBuf};

#[derive(Deserialize, Clone)]
pub struct PackageSig { pub format: String, pub game: String, pub version: String, pub sha256: String, pub sig: String }

#[derive(Deserialize, Serialize, Clone)]
pub struct ZipInfo { pub name: String, pub size: u64, pub sha256: String }
#[derive(Deserialize, Serialize, Clone)]
pub struct Folder { pub name: String, #[serde(default)] pub version: String, #[serde(default)] pub title: String, #[serde(default)] pub files: usize, #[serde(default)] pub bytes: u64,
    /// Optional module folder (the player picks which modules to install); empty module = always installed.
    #[serde(default)] pub optional: bool, #[serde(default)] pub module: String }
#[derive(Deserialize, Serialize, Clone)]
pub struct MFile { pub path: String, pub size: u64, pub sha256: String }
#[derive(Deserialize, Serialize, Clone)]
pub struct Manifest { pub format: String, pub game: String, pub version: String, #[serde(default)] pub built: String, pub zip: ZipInfo, pub folders: Vec<Folder>, pub files: Vec<MFile> }

#[derive(Serialize)]
pub struct InstallResult {
    pub version: String,
    /// "none" (game closed), "reload" (/reload is enough) or "restart" (quit WoW fully and start it again)
    pub action: String,
    pub files: usize,
    pub removed: usize,
    pub license: bool,
}

/// Where one install goes: the AddOns folder.
pub struct Target { pub addons: PathBuf }
impl Target {
    pub fn for_game(game: &str) -> Result<Target, String> {
        let addons = crate::wow::addons_dir(game).ok_or("Game folder not found. Set it in Settings.")?;
        Ok(Target { addons })
    }
}

fn sha_hex(b: &[u8]) -> String { hex::encode(Sha256::digest(b)) }
fn is_hex64(s: &str) -> bool { s.len() == 64 && s.chars().all(|c| c.is_ascii_hexdigit()) }

pub fn folder_ok(top: &str) -> bool {
    crate::config::ADDON_PREFIXES.iter().any(|p| top.starts_with(p))
        && top.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
        && !top.to_ascii_lowercase().contains("launcher")
}
fn rel_ok(p: &str) -> bool {
    let top = p.split('/').next().unwrap_or("");
    folder_ok(top) && !p.contains('\\') && !p.contains(':') && p.split('/').all(|s| !s.is_empty() && s != "." && s != "..")
}

/// Checks the signed manifest: Ed25519 over "NLVMAN1\n<game>\n<version>\n<sha256 of the manifest text>".
pub fn verify_manifest(game: &str, manifest_text: &str, s: &PackageSig) -> Result<Manifest, String> {
    if s.format != "NLVMAN1" || s.game != game { return Err("Signature is for a different game or format. Nothing was installed.".into()); }
    let sha = sha_hex(manifest_text.as_bytes());
    if !s.sha256.eq_ignore_ascii_case(&sha) { return Err("The build's file list does not match its signature. Nothing was installed.".into()); }
    let pk: [u8; 32] = hex::decode(crate::config::PACKAGE_PUBKEY_HEX).ok().and_then(|v| v.try_into().ok()).ok_or("Launcher has no package key")?;
    let key = VerifyingKey::from_bytes(&pk).map_err(|_| "Launcher package key is invalid")?;
    use base64::Engine;
    let sig_bytes: [u8; 64] = base64::engine::general_purpose::STANDARD.decode(&s.sig).ok().and_then(|v| v.try_into().ok()).ok_or("Bad signature")?;
    let msg = format!("NLVMAN1\n{}\n{}\n{}", game, s.version, sha);
    key.verify_strict(msg.as_bytes(), &Signature::from_bytes(&sig_bytes))
        .map_err(|_| "Signature check FAILED. This build was not signed by Nolvus; nothing was installed.".to_string())?;
    let m: Manifest = serde_json::from_str(manifest_text).map_err(|_| "The build's file list is unreadable")?;
    if m.format != "NLVMAN1" || m.game != game || m.version != s.version { return Err("The build's file list is for a different game or version".into()); }
    if !is_hex64(&m.zip.sha256) || m.files.is_empty() { return Err("The build's file list is incomplete".into()); }
    for f in &m.files {
        if !rel_ok(&f.path) || !is_hex64(&f.sha256) { return Err(format!("The build lists a file outside the Nolvus addon folders: {}", f.path)); }
    }
    Ok(m)
}

pub async fn download(url: &str, m: &Manifest) -> Result<Vec<u8>, String> {
    if m.zip.size > crate::config::MAX_ZIP_BYTES { return Err("Download is too large".into()); }
    let res = reqwest::Client::builder().https_only(true).timeout(std::time::Duration::from_secs(900)).build().map_err(|e| e.to_string())?
        .get(url).send().await.map_err(|e| e.to_string())?;
    if !res.status().is_success() { return Err(format!("Download failed ({})", res.status())); }
    let mut buf = Vec::with_capacity(m.zip.size as usize);
    let mut stream = res.bytes_stream();
    while let Some(chunk) = stream.next().await {
        let chunk = chunk.map_err(|e| e.to_string())?;
        if buf.len() as u64 + chunk.len() as u64 > m.zip.size { return Err("Download is larger than the signed build".into()); }
        buf.extend_from_slice(&chunk);
    }
    check_zip_bytes(&buf, m)?;
    Ok(buf)
}

pub fn check_zip_bytes(buf: &[u8], m: &Manifest) -> Result<(), String> {
    if buf.len() as u64 != m.zip.size || !sha_hex(buf).eq_ignore_ascii_case(&m.zip.sha256) {
        return Err("Downloaded file does not match the signed build. Nothing was installed.".into());
    }
    Ok(())
}

/// Reads the zip into memory. Every file must be listed in the signed manifest with the same sha256,
/// and every listed file must be in the zip. Only Nolvus_* folders, no path tricks.
pub fn read_zip(bytes: &[u8], m: &Manifest) -> Result<BTreeMap<PathBuf, Vec<u8>>, String> {
    let want: BTreeMap<&str, &MFile> = m.files.iter().map(|f| (f.path.as_str(), f)).collect();
    let mut z = zip::ZipArchive::new(std::io::Cursor::new(bytes)).map_err(|e| e.to_string())?;
    let mut files = BTreeMap::new();
    let mut total: u64 = 0;
    for i in 0..z.len() {
        let mut f = z.by_index(i).map_err(|e| e.to_string())?;
        if f.is_dir() { continue; }
        let name = f.name().to_string();
        let rel = f.enclosed_name().ok_or("Zip has an unsafe path")?;
        if rel.components().any(|c| !matches!(c, Component::Normal(_))) || !rel_ok(&name) { return Err(format!("Zip has a file outside the Nolvus addon folders: {name}")); }
        let entry = want.get(name.as_str()).ok_or_else(|| format!("Zip has a file the signed list doesn't: {name}"))?;
        total += f.size();
        if total > 4 * crate::config::MAX_ZIP_BYTES { return Err("Zip is too large when unpacked".into()); }
        let mut data = Vec::with_capacity(f.size() as usize);
        f.read_to_end(&mut data).map_err(|e| e.to_string())?;
        if data.len() as u64 != entry.size || !sha_hex(&data).eq_ignore_ascii_case(&entry.sha256) { return Err(format!("{name} does not match the signed build. Nothing was installed.")); }
        files.insert(rel, data);
    }
    if files.len() != want.len() { return Err("Zip is missing files from the signed build. Nothing was installed.".into()); }
    Ok(files)
}

fn list_files(root: &Path, base: &Path, out: &mut BTreeSet<PathBuf>) {
    if let Ok(rd) = std::fs::read_dir(root) {
        for e in rd.flatten() {
            let p = e.path();
            let ft = match e.file_type() { Ok(t) => t, Err(_) => continue };
            if ft.is_symlink() { continue; }
            if ft.is_dir() { list_files(&p, base, out); } else if let Ok(r) = p.strip_prefix(base) { out.insert(r.to_path_buf()); }
        }
    }
}
fn key(rel: &Path) -> String { rel.components().map(|c| c.as_os_str().to_string_lossy().to_string()).collect::<Vec<_>>().join("/") }

/// The license slot file with its license line(s) emptied and the update list line removed, so it can be compared with the signed build.
pub fn normalize_slot(data: &[u8]) -> Vec<u8> {
    let text = String::from_utf8_lossy(data);
    let eol = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let lines: Vec<String> = text.split('\n').map(|l| l.strip_suffix('\r').unwrap_or(l))
        .filter(|l| !l.starts_with(crate::config::UPDATES_PREFIX) && !l.starts_with(crate::config::CREDITS_PREFIX))
        .map(|l| if l.starts_with(crate::config::SLOT_PREFIX) { format!("{}nil end", crate::config::SLOT_PREFIX) } else { l.to_string() }).collect();
    lines.join(eol).into_bytes()
}

/// Installs `files` into the AddOns folder. Returns what the player must do next.
pub fn install(t: &Target, game: &str, version: &str, files: &BTreeMap<PathBuf, Vec<u8>>) -> Result<InstallResult, String> {
    let addons = &t.addons;
    std::fs::create_dir_all(addons).map_err(|e| e.to_string())?;
    let tops: BTreeSet<String> = files.keys().filter_map(|p| p.components().next()).map(|c| c.as_os_str().to_string_lossy().to_string()).collect();
    if tops.iter().any(|t| !folder_ok(t)) { return Err("Refused: the build has a folder that is not a Nolvus addon".into()); }

    let mut old = BTreeSet::new();
    for top in &tops { list_files(&addons.join(top), addons, &mut old); }

    // Restart is needed when WoW must re-read the file list: new files or a changed .toc
    let mut restart = false;
    for (rel, data) in files {
        if !old.contains(rel) { restart = true; }
        else if rel.extension().map(|e| e.eq_ignore_ascii_case("toc")).unwrap_or(false) {
            if std::fs::read(addons.join(rel)).map(|d| &d != data).unwrap_or(true) { restart = true; }
        }
    }

    let gone: Vec<PathBuf> = old.iter().filter(|r| !files.contains_key(*r)).cloned().collect();
    let mut undo: Vec<(PathBuf, Option<Vec<u8>>)> = Vec::new();
    let result = (|| -> Result<usize, String> {
        let mut n = 0;
        for (rel, data) in files {
            let target = addons.join(rel);
            undo.push((target.clone(), std::fs::read(&target).ok()));
            if let Some(parent) = target.parent() { std::fs::create_dir_all(parent).map_err(|e| e.to_string())?; }
            let tmp = target.with_file_name(format!("{}.nolvus-tmp", target.file_name().unwrap().to_string_lossy()));
            std::fs::write(&tmp, data).map_err(|e| format!("{}: {e}", rel.display()))?;
            std::fs::rename(&tmp, &target).map_err(|e| format!("{}: {e}", rel.display()))?;
            n += 1;
        }
        for rel in &gone { let _ = std::fs::remove_file(addons.join(rel)); }
        Ok(n)
    })();

    match result {
        Ok(n) => {
            let mut legacy = 0usize;
            if tops.contains("NolvusQuests") {
                if let Ok(rd) = std::fs::read_dir(addons) {
                    for e in rd.flatten() {
                        let name = e.file_name().to_string_lossy().to_string();
                        if name.starts_with(crate::config::LEGACY_PREFIX) && folder_ok(&name) && !tops.contains(&name) && e.path().is_dir()
                            && std::fs::remove_dir_all(e.path()).is_ok() { legacy += 1; }
                    }
                }
                if legacy > 0 { restart = true; }
            }
            let license = crate::license::write_cached(game, addons).unwrap_or(false);
            let _ = crate::guides::write_cached(game, addons);
            let action = if !crate::wow::is_running() { "none" } else if restart { "restart" } else { "reload" };
            Ok(InstallResult { version: version.into(), action: action.into(), files: n, removed: gone.len() + legacy, license })
        }
        Err(e) => {
            for (p, before) in undo.iter().rev() {
                match before { Some(b) => { let _ = std::fs::write(p, b); } None => { let _ = std::fs::remove_file(p); } }
            }
            Err(format!("Install failed and was undone: {e}"))
        }
    }
}

/// Deletes the backups folder older launchers made (%LOCALAPPDATA%\NolvusLauncher\backups). This launcher makes none.
pub fn drop_old_backups() {
    let _ = std::fs::remove_dir_all(crate::paths::data_dir().join("backups"));
}

/// sha256 of a file, remembered by size + modified time so repeated checks don't re-read big files.
fn cached_sha(p: &Path, md: &std::fs::Metadata) -> String {
    use std::sync::{Mutex, OnceLock};
    static C: OnceLock<Mutex<std::collections::HashMap<PathBuf, (u64, std::time::SystemTime, String)>>> = OnceLock::new();
    let c = C.get_or_init(|| Mutex::new(Default::default()));
    let mt = md.modified().unwrap_or(std::time::UNIX_EPOCH);
    if let Some((len, t, h)) = c.lock().ok().and_then(|m| m.get(p).cloned()) { if len == md.len() && t == mt { return h; } }
    let h = sha_hex(&std::fs::read(p).unwrap_or_default());
    if let Ok(mut m) = c.lock() { m.insert(p.to_path_buf(), (md.len(), mt, h.clone())); }
    h
}

/// Compares what is installed with a signed build, folder by folder (the addon and its plugins).
#[derive(Serialize)]
pub struct FolderStatus { pub name: String, pub title: String, pub version: String, pub installed: Option<String>, pub state: String, pub changed: usize, pub missing: usize, pub extra: usize,
    pub optional: bool, pub module: String, pub newer: bool }

pub fn status(addons: &Path, m: &Manifest) -> Vec<FolderStatus> {
    let mut out = Vec::new();
    for f in &m.folders {
        let dir = addons.join(&f.name);
        let installed = crate::wow::toc_version(&dir);
        if !dir.is_dir() { out.push(FolderStatus { name: f.name.clone(), title: f.title.clone(), version: f.version.clone(), installed, state: "missing".into(), changed: 0, missing: f.files, extra: 0, optional: f.optional, module: f.module.clone(), newer: false }); continue; }
        let mut have = BTreeSet::new();
        list_files(&dir, addons, &mut have);
        let mut have: BTreeSet<String> = have.iter().map(|p| key(p)).collect();
        let (mut changed, mut missing) = (0, 0);
        for mf in m.files.iter().filter(|x| x.path.starts_with(&format!("{}/", f.name))) {
            let p = addons.join(&mf.path);
            have.remove(&mf.path);
            match std::fs::metadata(&p) {
                Err(_) => missing += 1,
                Ok(md) => {
                    let slot = mf.path == crate::config::SLOT_FILE;
                    let guides_slot = mf.path == crate::config::INSTALLED_GUIDES_FILE;
                    if !slot && !guides_slot && md.len() != mf.size { changed += 1; continue; }
                    let sha = if slot { sha_hex(&normalize_slot(&std::fs::read(&p).unwrap_or_default())) }
                        else if guides_slot { sha_hex(&crate::guides::normalize_slot(&std::fs::read(&p).unwrap_or_default())) }
                        else { cached_sha(&p, &md) };
                    if !sha.eq_ignore_ascii_case(&mf.sha256) { changed += 1; }
                }
            }
        }
        let extra = have.len();
        let state = if changed == 0 && missing == 0 { "ok" } else { "update" };
        let newer = installed.as_deref().map(|i| !f.version.is_empty() && crate::worker::newer(&f.version, i)).unwrap_or(false);
        out.push(FolderStatus { name: f.name.clone(), title: f.title.clone(), version: f.version.clone(), installed, state: state.into(), changed, missing, extra, optional: f.optional, module: f.module.clone(), newer });
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn folder_rules() {
        assert!(folder_ok("Nolvus_Guides"));
        assert!(folder_ok("Nolvus_Pack_Horde"));
        assert!(!folder_ok("NolvusGuides"));
        assert!(!folder_ok("Warchiefs_War_Diary"));
        assert!(!folder_ok("Nolvus_Launcher"));
        assert!(!rel_ok("Nolvus_Guides/../x.lua"));
        assert!(!rel_ok("Other/x.lua"));
        assert!(rel_ok("Nolvus_Guides/Core/Leveling.lua"));
    }
    #[test]
    fn slot_normalizes() {
        let s = format!("a\r\n{}{{ p = \"x\", s = \"y\" }} end\r\nb", crate::config::SLOT_PREFIX);
        let n = String::from_utf8(normalize_slot(s.as_bytes())).unwrap();
        assert_eq!(n, format!("a\r\n{}nil end\r\nb", crate::config::SLOT_PREFIX));
    }
}
