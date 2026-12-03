use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap};

fn yes() -> bool { true }
fn twenty() -> u32 { 20 }

/// Reminder intervals the Settings page offers (minutes).
pub const TOAST_MINUTES: &[u32] = &[10, 20, 30, 60, 120];

#[derive(Serialize, Deserialize, Clone)]
pub struct Settings {
    /// Manual override of the game folder (…\_retail_ or …\_forever_), per game.
    #[serde(default)]
    pub game_dirs: HashMap<String, String>,
    /// The exe Play starts, per game (picked by the user).
    #[serde(default)]
    pub play_exe: HashMap<String, String>,
    /// Close button: true = minimize to the tray (default), false = close completely.
    #[serde(default = "yes")]
    pub close_to_tray: bool,
    /// Start with Windows (in the tray). Default off.
    #[serde(default)]
    pub start_with_windows: bool,
    /// Install signed updates on its own (never while WoW is running). Default on.
    #[serde(default = "yes")]
    pub auto_update: bool,
    /// Windows notification while updates are waiting. Default on.
    #[serde(default = "yes")]
    pub update_toasts: bool,
    /// Minutes between update reminders. Default 20.
    #[serde(default = "twenty")]
    pub toast_minutes: u32,
    /// Newest news post the user has seen (slug), for the "new" mark.
    #[serde(default)]
    pub seen_news: String,
    /// Modules the player picked, per game (absent = keep what is installed).
    #[serde(default)]
    pub modules: BTreeMap<String, Vec<String>>,
    /// Upload Nolvus_Collector SavedVariables to the site. On by default.
    #[serde(default = "yes")]
    pub collect_data: bool,
    /// Set once after switching the old default-off collect_data to on.
    #[serde(default)]
    pub collect_data_migrated: bool,
}
impl Default for Settings {
    fn default() -> Self {
        Settings { game_dirs: HashMap::new(), play_exe: HashMap::new(), close_to_tray: true, start_with_windows: false, auto_update: true, update_toasts: true, toast_minutes: 20, seen_news: String::new(), modules: BTreeMap::new(), collect_data: true, collect_data_migrated: true }
    }
}

fn file() -> std::path::PathBuf { crate::paths::app_dir().join("settings.json") }

pub fn load() -> Settings {
    let mut s: Settings = std::fs::read(file()).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default();
    if !s.collect_data_migrated {
        s.collect_data = true;
        s.collect_data_migrated = true;
        let _ = save(&s);
    }
    s
}
pub fn save(s: &Settings) -> Result<(), String> {
    let tmp = file().with_extension("json.tmp");
    std::fs::write(&tmp, serde_json::to_vec_pretty(s).map_err(|e| e.to_string())?).map_err(|e| e.to_string())?;
    std::fs::rename(&tmp, file()).map_err(|e| e.to_string())
}

/// HKCU\...\Run entry that starts the launcher in the tray when Windows starts.
#[cfg(windows)]
pub fn apply_start_with_windows(on: bool) -> Result<(), String> {
    use winreg::enums::HKEY_CURRENT_USER;
    use winreg::RegKey;
    let (run, _) = RegKey::predef(HKEY_CURRENT_USER)
        .create_subkey(r"Software\Microsoft\Windows\CurrentVersion\Run").map_err(|e| e.to_string())?;
    if on {
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        run.set_value("NolvusLauncher", &format!("\"{}\" --tray", exe.display())).map_err(|e| e.to_string())
    } else {
        match run.delete_value("NolvusLauncher") { Ok(_) => Ok(()), Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()), Err(e) => Err(e.to_string()) }
    }
}
#[cfg(not(windows))]
pub fn apply_start_with_windows(_on: bool) -> Result<(), String> { Ok(()) }

/// Re-point Start-with-Windows, register nolvus://, and keep desktop / Start Menu shortcuts on the running exe.
pub fn register_shell() {
    #[cfg(windows)]
    {
        let _ = register_protocol();
        let _ = ensure_shortcuts();
        if load().start_with_windows {
            let _ = apply_start_with_windows(true);
        }
    }
}

#[cfg(windows)]
fn register_protocol() -> Result<(), String> {
    use winreg::enums::HKEY_CURRENT_USER;
    use winreg::RegKey;
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let exe_s = exe.display().to_string();
    let hkcu = RegKey::predef(HKEY_CURRENT_USER);
    let (root, _) = hkcu.create_subkey(r"Software\Classes\nolvus").map_err(|e| e.to_string())?;
    root.set_value("", &"URL:Nolvus Launcher").map_err(|e| e.to_string())?;
    root.set_value("URL Protocol", &"").map_err(|e| e.to_string())?;
    let (icon, _) = root.create_subkey("DefaultIcon").map_err(|e| e.to_string())?;
    icon.set_value("", &format!("{exe_s},0")).map_err(|e| e.to_string())?;
    let (cmd, _) = root.create_subkey(r"shell\open\command").map_err(|e| e.to_string())?;
    cmd.set_value("", &format!("\"{exe_s}\" \"%1\"")).map_err(|e| e.to_string())?;
    let (app, _) = hkcu.create_subkey(r"Software\Microsoft\Windows\CurrentVersion\App Paths\nolvus-launcher.exe").map_err(|e| e.to_string())?;
    app.set_value("", &exe_s).map_err(|e| e.to_string())?;
    if let Some(dir) = exe.parent() {
        app.set_value("Path", &dir.display().to_string()).map_err(|e| e.to_string())?;
    }
    Ok(())
}

#[cfg(windows)]
fn ensure_shortcuts() -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let exe_s = exe.to_string_lossy().replace('\'', "''");
    let script = format!(r#"
$exe = '{exe_s}'
$ws = New-Object -ComObject WScript.Shell
$paths = @(
  (Join-Path $env:USERPROFILE 'Desktop\Nolvus Launcher.lnk'),
  (Join-Path $env:APPDATA 'Microsoft\Windows\Start Menu\Programs\Nolvus Launcher.lnk')
)
foreach ($p in $paths) {{
  $s = $ws.CreateShortcut($p)
  $s.TargetPath = $exe
  $s.WorkingDirectory = [IO.Path]::GetDirectoryName($exe)
  $s.IconLocation = "$exe,0"
  $s.Description = 'Nolvus Launcher'
  $s.Save()
}}
"#);
    let status = std::process::Command::new("powershell")
        .args(["-NoProfile", "-NonInteractive", "-WindowStyle", "Hidden", "-Command", &script])
        .creation_flags(CREATE_NO_WINDOW)
        .status()
        .map_err(|e| e.to_string())?;
    if status.success() { Ok(()) } else { Err("shortcut create failed".into()) }
}
