//! WebView2Loader.dll is built into the exe: on first use it is written to
//! %LOCALAPPDATA%\NolvusLauncher\WebView2Loader.dll (only if missing or different) and loaded from there.
use core::ffi::c_void;
use std::sync::OnceLock;

#[cfg(target_arch = "x86_64")]
static DLL: &[u8] = include_bytes!(concat!(env!("CARGO_MANIFEST_DIR"), "/x64/WebView2Loader.dll"));

#[link(name = "kernel32")]
extern "system" {
    fn LoadLibraryW(name: *const u16) -> *mut c_void;
    fn GetProcAddress(module: *mut c_void, name: *const u8) -> *mut c_void;
}

struct Module(usize);

fn module() -> usize {
    static M: OnceLock<Module> = OnceLock::new();
    M.get_or_init(|| Module(load())).0
}

fn load() -> usize {
    let base = std::env::var_os("LOCALAPPDATA").map(std::path::PathBuf::from).unwrap_or_else(std::env::temp_dir);
    let dir = base.join("NolvusLauncher");
    let _ = std::fs::create_dir_all(&dir);
    let path = dir.join("WebView2Loader.dll");
    let same = std::fs::read(&path).map(|b| b == DLL).unwrap_or(false);
    if !same {
        let tmp = dir.join("WebView2Loader.dll.tmp");
        if std::fs::write(&tmp, DLL).is_err() || std::fs::rename(&tmp, &path).is_err() { let _ = std::fs::remove_file(&tmp); }
        if !std::fs::read(&path).map(|b| b == DLL).unwrap_or(false) { return 0; }
    }
    use std::os::windows::ffi::OsStrExt;
    let wide: Vec<u16> = path.as_os_str().encode_wide().chain(std::iter::once(0)).collect();
    unsafe { LoadLibraryW(wide.as_ptr()) as usize }
}

/// Address of one loader function, or null when the loader could not be loaded.
pub fn proc(name: &[u8]) -> *mut c_void {
    let m = module();
    if m == 0 { return core::ptr::null_mut(); }
    unsafe { GetProcAddress(m as *mut c_void, name.as_ptr()) }
}
