use std::path::PathBuf;

/// %APPDATA%\NolvusLauncher (settings, session) — created on first use.
pub fn app_dir() -> PathBuf {
    let base = std::env::var_os("APPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    let p = base.join("NolvusLauncher");
    let _ = std::fs::create_dir_all(&p);
    p
}
/// %LOCALAPPDATA%\NolvusLauncher (license cache, notification icon).
pub fn data_dir() -> PathBuf {
    let base = std::env::var_os("LOCALAPPDATA").map(PathBuf::from).unwrap_or_else(std::env::temp_dir);
    let p = base.join("NolvusLauncher");
    let _ = std::fs::create_dir_all(&p);
    p
}
