//! Finding WoW installs and telling whether the game is running.
//! Same idea the big addon managers use: Blizzard's registry key, Battle.net's
//! product.db (which lists every install path), then common folders.
use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

pub fn folder_for(game: &str) -> &'static str {
    if game == "forever" { "_forever_" } else { "_retail_" }
}

pub fn looks_like_game_dir(p: &Path) -> bool {
    p.join("Wow.exe").is_file() || p.join("Interface").is_dir() || p.join("WTF").is_dir()
}

/// Turns whatever folder the player picked (the AddOns folder, Interface, the World of Warcraft folder or the game folder itself) into the game folder.
pub fn normalize_game_dir(game: &str, picked: &Path) -> Option<PathBuf> {
    let want = folder_for(game);
    let mut p = picked.to_path_buf();
    for _ in 0..3 {
        let n = p.file_name().map(|n| n.to_string_lossy().to_lowercase()).unwrap_or_default();
        if n == "addons" || n == "interface" { if let Some(par) = p.parent() { p = par.to_path_buf(); continue; } }
        break;
    }
    if p.file_name().map(|n| n.eq_ignore_ascii_case(want)).unwrap_or(false) && p.is_dir() { return Some(p); }
    if p.join(want).is_dir() { return Some(p.join(want)); }
    if looks_like_game_dir(&p) { return Some(p); }
    None
}

fn roots() -> BTreeSet<PathBuf> {
    let mut out = BTreeSet::new();
    #[cfg(windows)]
    {
        use winreg::enums::HKEY_LOCAL_MACHINE;
        use winreg::RegKey;
        let hklm = RegKey::predef(HKEY_LOCAL_MACHINE);
        for key in [
            r"SOFTWARE\WOW6432Node\Blizzard Entertainment\World of Warcraft",
            r"SOFTWARE\Blizzard Entertainment\World of Warcraft",
        ] {
            if let Ok(k) = hklm.open_subkey(key) {
                if let Ok(p) = k.get_value::<String, _>("InstallPath") {
                    let pb = PathBuf::from(p.trim_end_matches(['\\', '/']));
                    // InstallPath usually points at …\_retail_
                    out.insert(pb.parent().map(Path::to_path_buf).unwrap_or(pb.clone()));
                    out.insert(pb);
                }
            }
        }
        for key in [
            r"SOFTWARE\WOW6432Node\Microsoft\Windows\CurrentVersion\Uninstall\World of Warcraft",
            r"SOFTWARE\Microsoft\Windows\CurrentVersion\Uninstall\World of Warcraft",
        ] {
            if let Ok(k) = hklm.open_subkey(key) {
                if let Ok(p) = k.get_value::<String, _>("InstallLocation") { out.insert(PathBuf::from(p)); }
            }
        }
    }
    // Battle.net product.db: pull out anything that looks like a drive path.
    let pdb = std::env::var_os("ProgramData").map(PathBuf::from).unwrap_or_else(|| PathBuf::from(r"C:\ProgramData"))
        .join(r"Battle.net\Agent\product.db");
    if let Ok(bytes) = std::fs::read(&pdb) {
        let mut cur = Vec::new();
        for &b in bytes.iter().chain(std::iter::once(&0u8)) {
            if (0x20..0x7f).contains(&b) { cur.push(b); continue; }
            if cur.len() > 6 {
                let s = String::from_utf8_lossy(&cur).to_string();
                if s.len() > 3 && s.as_bytes()[1] == b':' && s.to_lowercase().contains("world of warcraft") {
                    let p = PathBuf::from(s.replace('/', "\\"));
                    out.insert(p.clone());
                    if let Some(parent) = p.parent() { out.insert(parent.to_path_buf()); }
                }
            }
            cur.clear();
        }
    }
    for d in b'C'..=b'K' {
        let drive = format!("{}:\\", d as char);
        for sub in [r"Program Files (x86)\World of Warcraft", r"Program Files\World of Warcraft", r"World of Warcraft",
                    r"Games\World of Warcraft", r"Battle.net\World of Warcraft", r"Blizzard\World of Warcraft",
                    r"Blizzard Downloads\World of Warcraft", r"Blizzard Games\World of Warcraft"] {
            out.insert(PathBuf::from(format!("{drive}{sub}")));
        }
    }
    out
}

/// Every game folder found for this game (…\_retail_ or …\_forever_).
pub fn detect(game: &str) -> Vec<String> {
    let want = folder_for(game);
    let mut found = BTreeSet::new();
    for r in roots() {
        let cand = if r.file_name().map(|n| n.eq_ignore_ascii_case(want)).unwrap_or(false) { r.clone() } else { r.join(want) };
        if looks_like_game_dir(&cand) || (cand.is_dir() && cand.file_name().map(|n| n.eq_ignore_ascii_case(want)).unwrap_or(false)) { found.insert(cand.to_string_lossy().to_string()); }
    }
    if found.is_empty() { for p in deep_search(want) { found.insert(p); } }
    found.into_iter().collect()
}

/// Looks for `<folder>\Wow.exe` on every drive, a few folder levels down (cached for a minute so the app stays quick).
fn deep_search(want: &str) -> Vec<String> {
    use std::sync::{Mutex, OnceLock};
    use std::time::{Duration, Instant};
    static CACHE: OnceLock<Mutex<std::collections::HashMap<String, (Instant, Vec<String>)>>> = OnceLock::new();
    let cache = CACHE.get_or_init(|| Mutex::new(std::collections::HashMap::new()));
    if let Ok(c) = cache.lock() { if let Some((t, v)) = c.get(want) { if t.elapsed() < Duration::from_secs(60) { return v.clone(); } } }
    fn walk(dir: &Path, want: &str, depth: u32, out: &mut Vec<String>) {
        let cand = dir.join(want);
        if cand.join("Wow.exe").is_file() { out.push(cand.to_string_lossy().to_string()); return; }
        if depth == 0 { return; }
        let Ok(rd) = std::fs::read_dir(dir) else { return };
        for e in rd.flatten() {
            let name = e.file_name().to_string_lossy().to_lowercase();
            if matches!(name.as_str(), "windows" | "$recycle.bin" | "system volume information" | "programdata" | "appdata" | "node_modules" | ".git" | "interface") || name.starts_with('.') { continue; }
            if e.file_type().map(|t| t.is_dir()).unwrap_or(false) { walk(&e.path(), want, depth - 1, out); }
        }
    }
    let mut out = Vec::new();
    for d in b'C'..=b'Z' {
        let root = PathBuf::from(format!("{}:\\", d as char));
        if root.is_dir() { walk(&root, want, 3, &mut out); }
    }
    if let Ok(mut c) = cache.lock() { c.insert(want.to_string(), (Instant::now(), out.clone())); }
    out
}

pub fn game_dir(game: &str) -> Option<PathBuf> {
    let s = crate::settings::load();
    if let Some(p) = s.game_dirs.get(game) {
        let pb = PathBuf::from(p);
        if pb.is_dir() { return Some(pb); }
    }
    detect(game).into_iter().next().map(PathBuf::from)
}

pub fn addons_dir(game: &str) -> Option<PathBuf> { game_dir(game).map(|g| g.join("Interface").join("AddOns")) }

/// "## Version:" from the main addon's .toc (NolvusQuests, else Nolvus_Guides), if installed.
pub fn installed_version(game: &str) -> Option<String> {
    let a = addons_dir(game)?;
    crate::config::MAIN_FOLDERS.iter().find_map(|f| toc_version(&a.join(f)))
}

/// "## Version:" from an addon folder's .toc (the one named after the folder first).
pub fn toc_version(dir: &Path) -> Option<String> {
    let name = dir.file_name()?.to_string_lossy().to_lowercase();
    let mut tocs: Vec<PathBuf> = std::fs::read_dir(dir).ok()?.flatten().map(|e| e.path())
        .filter(|p| p.extension().map(|x| x.eq_ignore_ascii_case("toc")).unwrap_or(false)).collect();
    tocs.sort_by_key(|p| (p.file_stem().map(|s| s.to_string_lossy().to_lowercase() != name).unwrap_or(true), p.clone()));
    for p in tocs {
        let text = std::fs::read_to_string(&p).ok()?;
        for line in text.lines() {
            if let Some(v) = line.trim().strip_prefix("## Version:") { return Some(v.trim().to_string()); }
        }
    }
    None
}

/// True while any WoW client process is open.
#[cfg(windows)]
pub fn is_running() -> bool {
    use windows_sys::Win32::Foundation::{CloseHandle, INVALID_HANDLE_VALUE};
    use windows_sys::Win32::System::Diagnostics::ToolHelp::{CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS};
    const NAMES: &[&str] = &["wow.exe", "wowt.exe", "wowb.exe", "wow-64.exe", "wowclassic.exe", "wowclassict.exe"];
    unsafe {
        let snap = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if snap == INVALID_HANDLE_VALUE { return false; }
        let mut e: PROCESSENTRY32W = std::mem::zeroed();
        e.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as u32;
        let mut found = false;
        if Process32FirstW(snap, &mut e) != 0 {
            loop {
                let len = e.szExeFile.iter().position(|&c| c == 0).unwrap_or(e.szExeFile.len());
                let name = String::from_utf16_lossy(&e.szExeFile[..len]).to_lowercase();
                if NAMES.contains(&name.as_str()) { found = true; break; }
                if Process32NextW(snap, &mut e) == 0 { break; }
            }
        }
        CloseHandle(snap);
        found
    }
}
#[cfg(not(windows))]
pub fn is_running() -> bool { false }

fn flavor_product(dir: &Path, fallback: &str) -> String {
    let Ok(text) = std::fs::read_to_string(dir.join(".flavor.info")) else {
        return fallback.to_string();
    };
    let mut lines = text.lines().map(str::trim).filter(|l| !l.is_empty());
    let Some(hdr) = lines.next() else { return fallback.to_string(); };
    let cols: Vec<&str> = hdr.split('|').map(|c| c.split('!').next().unwrap_or("").trim()).collect();
    let idx = cols.iter().position(|&c| c == "Product Flavor").unwrap_or(0);
    if let Some(row) = lines.next() {
        let val = row.split('|').nth(idx).unwrap_or("").trim();
        if !val.is_empty() { return val.to_string(); }
    }
    fallback.to_string()
}

pub fn parse_build_info_version(text: &str, product: &str) -> Option<String> {
    let mut lines = text.lines().map(str::trim).filter(|l| !l.is_empty() && !l.starts_with('#'));
    let hdr = lines.next()?;
    let cols: Vec<&str> = hdr.split('|').map(|c| c.split('!').next().unwrap_or("").trim()).collect();
    let prod_i = cols.iter().position(|&c| c == "Product")?;
    let ver_i = cols.iter().position(|&c| c == "Version")?;
    let act_i = cols.iter().position(|&c| c == "Active");
    let mut fallback_ver: Option<String> = None;
    for row in lines {
        let parts: Vec<&str> = row.split('|').collect();
        let prod = parts.get(prod_i).map(|s| s.trim()).unwrap_or("");
        if !prod.eq_ignore_ascii_case(product) { continue; }
        let ver = parts.get(ver_i).map(|s| s.trim()).unwrap_or("");
        if ver.is_empty() { continue; }
        let active = act_i.and_then(|i| parts.get(i)).map(|s| s.trim()).unwrap_or("1");
        if active == "1" { return Some(ver.to_string()); }
        if fallback_ver.is_none() { fallback_ver = Some(ver.to_string()); }
    }
    fallback_ver
}

#[cfg(windows)]
fn exe_string_file_version(exe: &Path) -> Option<String> {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    #[link(name = "version")]
    extern "system" {
        fn GetFileVersionInfoSizeW(lptstrFilename: *const u16, lpdwHandle: *mut u32) -> u32;
        fn GetFileVersionInfoW(lptstrFilename: *const u16, dwHandle: u32, dwLen: u32, lpData: *mut u8) -> i32;
        fn VerQueryValueW(pBlock: *const u8, lpSubBlock: *const u16, lplpBuffer: *mut *const std::ffi::c_void, puLen: *mut u32) -> i32;
    }
    fn wide(s: &str) -> Vec<u16> {
        OsStr::new(s).encode_wide().chain(std::iter::once(0)).collect()
    }
    let path_w: Vec<u16> = exe.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
    let mut handle: u32 = 0;
    let size = unsafe { GetFileVersionInfoSizeW(path_w.as_ptr(), &mut handle) };
    if size == 0 { return None; }
    let mut buf = vec![0u8; size as usize];
    if unsafe { GetFileVersionInfoW(path_w.as_ptr(), 0, size, buf.as_mut_ptr()) } == 0 { return None; }
    let mut ptr: *const std::ffi::c_void = std::ptr::null();
    let mut len: u32 = 0;
    let trans_q = wide(r"\VarFileInfo\Translation");
    let (lang, cp) = if unsafe { VerQueryValueW(buf.as_ptr(), trans_q.as_ptr(), &mut ptr, &mut len) } != 0 && !ptr.is_null() && len >= 4 {
        let pair = unsafe { std::slice::from_raw_parts(ptr as *const u16, 2) };
        (pair[0], pair[1])
    } else {
        (0x0409u16, 0x04b0u16)
    };
    let sub = wide(&format!("\\StringFileInfo\\{lang:04x}{cp:04x}\\FileVersion"));
    if unsafe { VerQueryValueW(buf.as_ptr(), sub.as_ptr(), &mut ptr, &mut len) } != 0 && !ptr.is_null() && len > 0 {
        let slice = unsafe { std::slice::from_raw_parts(ptr as *const u16, len as usize) };
        let trimmed = slice.split(|&c| c == 0).next().unwrap_or(&[]);
        let s = String::from_utf16_lossy(trimmed).trim().to_string();
        if !s.is_empty() { return Some(s); }
    }
    None
}

#[cfg(not(windows))]
fn exe_string_file_version(_exe: &Path) -> Option<String> { None }

/// Reads the installed WoW client version from .flavor.info + .build.info (or Wow.exe FileVersion string resource).
pub fn client_version_in(dir: &Path, game: &str) -> Option<String> {
    let default_prod = if game == "forever" { "wowf" } else { "wow" };
    let prod = flavor_product(dir, default_prod);
    for cand in [dir.join(".build.info"), dir.parent().map(|p| p.join(".build.info")).unwrap_or_default()] {
        if cand.is_file() {
            if let Ok(text) = std::fs::read_to_string(&cand) {
                if let Some(v) = parse_build_info_version(&text, &prod) { return Some(v); }
            }
        }
    }
    let exe = dir.join("Wow.exe");
    if exe.is_file() {
        return exe_string_file_version(&exe);
    }
    None
}

pub fn client_version(game: &str) -> Option<String> {
    let dir = game_dir(game)?;
    client_version_in(&dir, game)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn parses_build_info_for_wowf() {
        let sample = concat!(
            "Branch!STRING:0|Active!DEC:1|Build Key!HEX:16|CDN Key!HEX:16|Install Key!HEX:16|IM Size!DEC:4|CDN Path!STRING:0|CDN Hosts!STRING:0|CDN Servers!STRING:0|Tags!STRING:0|Armadillo!STRING:0|Last Activated!STRING:0|Version!STRING:0|KeyRing!HEX:16|Product!STRING:0\n",
            "us|1|aaa|bbb|||||||||12.1.5.70961|ccc|wow\n",
            "us|1|ddd|eee|||||||||1.60.1.71091||wowf\n"
        );
        assert_eq!(parse_build_info_version(sample, "wowf").as_deref(), Some("1.60.1.71091"));
        assert_eq!(parse_build_info_version(sample, "wow").as_deref(), Some("12.1.5.70961"));
    }
}
