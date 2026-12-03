//! Session token at rest, encrypted with Windows DPAPI (current user only).

fn file() -> std::path::PathBuf { crate::paths::app_dir().join("session.bin") }

#[cfg(windows)]
mod dpapi {
    use windows_sys::Win32::Foundation::LocalFree;
    use windows_sys::Win32::Security::Cryptography::{
        CryptProtectData, CryptUnprotectData, CRYPTPROTECT_UI_FORBIDDEN, CRYPT_INTEGER_BLOB,
    };
    const ENTROPY: &[u8] = b"nolvus-launcher-session-v1";

    fn blob(d: &[u8]) -> CRYPT_INTEGER_BLOB { CRYPT_INTEGER_BLOB { cbData: d.len() as u32, pbData: d.as_ptr() as *mut u8 } }

    pub fn protect(data: &[u8]) -> Option<Vec<u8>> {
        unsafe {
            let input = blob(data);
            let ent = blob(ENTROPY);
            let mut out = CRYPT_INTEGER_BLOB { cbData: 0, pbData: std::ptr::null_mut() };
            if CryptProtectData(&input, std::ptr::null(), &ent, std::ptr::null(), std::ptr::null(), CRYPTPROTECT_UI_FORBIDDEN, &mut out) == 0 {
                return None;
            }
            let v = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
            LocalFree(out.pbData as _);
            Some(v)
        }
    }
    pub fn unprotect(data: &[u8]) -> Option<Vec<u8>> {
        unsafe {
            let input = blob(data);
            let ent = blob(ENTROPY);
            let mut out = CRYPT_INTEGER_BLOB { cbData: 0, pbData: std::ptr::null_mut() };
            if CryptUnprotectData(&input, std::ptr::null_mut(), &ent, std::ptr::null(), std::ptr::null(), CRYPTPROTECT_UI_FORBIDDEN, &mut out) == 0 {
                return None;
            }
            let v = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
            LocalFree(out.pbData as _);
            Some(v)
        }
    }
}

#[cfg(windows)]
pub fn save_token(token: &str) -> Result<(), String> {
    let enc = dpapi::protect(token.as_bytes()).ok_or("Windows could not encrypt the session")?;
    std::fs::write(file(), enc).map_err(|e| e.to_string())
}
#[cfg(windows)]
pub fn load_token() -> Option<String> {
    let raw = std::fs::read(file()).ok()?;
    String::from_utf8(dpapi::unprotect(&raw)?).ok()
}

// Non-Windows builds exist only for type-checking on the build box.
#[cfg(not(windows))]
pub fn save_token(_token: &str) -> Result<(), String> { Err("DPAPI is Windows-only".into()) }
#[cfg(not(windows))]
pub fn load_token() -> Option<String> { None }

pub fn clear_token() { let _ = std::fs::remove_file(file()); }
