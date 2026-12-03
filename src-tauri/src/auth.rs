//! Discord login through the system browser (RFC 8252 loopback + PKCE).
//! The launcher never sees a Discord password or Discord token: the site
//! does the Discord login and hands back a one-time code on 127.0.0.1,
//! which the launcher trades (with its PKCE verifier) for a session token.
use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use rand::RngCore;
use sha2::{Digest, Sha256};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

fn random_b64(n: usize) -> String {
    let mut b = vec![0u8; n];
    rand::thread_rng().fill_bytes(&mut b);
    URL_SAFE_NO_PAD.encode(b)
}

const PAGE_OK: &str = "<!doctype html><meta charset=utf-8><title>Signed in - Nolvus</title><body style=\"margin:0;min-height:100vh;display:flex;align-items:center;justify-content:center;background:#06080d;font:16px Inter,Segoe UI,system-ui,sans-serif;color:#a3abbd\"><div style=\"max-width:420px;padding:30px 28px;border-radius:16px;background:#0f141e;border:1px solid #1e2533;border-top:2px solid #2f9fd0;text-align:center\"><div style=\"font:700 22px Oxanium,Segoe UI,sans-serif;color:#e8ebf2;margin-bottom:10px\">Signed in</div><div id=m>Going back to the Nolvus launcher...</div></div><script>setTimeout(function(){try{window.close()}catch(e){}setTimeout(function(){document.getElementById('m').textContent='Signed in. You can close this tab.'},400)},1000)</script></body>";
const PAGE_FAIL: &str = "<!doctype html><meta charset=utf-8><title>Nolvus Guides</title><body style=\"margin:0;min-height:100vh;display:flex;align-items:center;justify-content:center;background:#06080d;font:16px Inter,Segoe UI,system-ui,sans-serif;color:#a3abbd\"><div style=\"max-width:420px;padding:30px 28px;border-radius:16px;background:#1a0e11;border:1px solid #5a2a33;border-top:2px solid #c9504f;text-align:center\"><div style=\"font:700 22px Oxanium,Segoe UI,sans-serif;color:#f0c4ca;margin-bottom:10px\">Sign-in did not finish</div>Go back to the Nolvus launcher and press Log in again.</div></body>";

/// This PC's name, sent with the sign-in so the site's account page can list it.
fn pc_name() -> Option<String> {
    std::env::var("COMPUTERNAME").ok().map(|n| n.trim().chars().take(64).collect::<String>()).filter(|n| !n.is_empty())
}

pub async fn login(open: impl FnOnce(String) -> Result<(), String>) -> Result<String, String> {
    let verifier = random_b64(48);
    let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
    let state = random_b64(24);
    // Port 0: Windows picks a free port; bound to loopback only.
    let listener = TcpListener::bind("127.0.0.1:0").await.map_err(|e| e.to_string())?;
    let port = listener.local_addr().map_err(|e| e.to_string())?.port();
    let url = format!(
        "{}/api/auth/login?flow=launcher&port={}&challenge={}&state={}",
        crate::config::API_BASE, port, challenge, state
    );
    open(url)?;

    let code = tokio::time::timeout(std::time::Duration::from_secs(300), async {
        loop {
            let (mut sock, _) = listener.accept().await.map_err(|e| e.to_string())?;
            let mut buf = vec![0u8; 8192];
            let n = sock.read(&mut buf).await.unwrap_or(0);
            let req = String::from_utf8_lossy(&buf[..n]).to_string();
            let path = req.split_whitespace().nth(1).unwrap_or("").to_string();
            if !path.starts_with("/callback?") {
                let _ = sock.write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n").await;
                continue;
            }
            let parsed = url::Url::parse(&format!("http://127.0.0.1{}", path)).map_err(|e| e.to_string())?;
            let mut code = None;
            let mut got_state = None;
            let mut cancelled = false;
            for (k, v) in parsed.query_pairs() {
                if k == "code" { code = Some(v.to_string()); }
                if k == "state" { got_state = Some(v.to_string()); }
                if k == "error" { cancelled = true; }
            }
            let ok = got_state.as_deref() == Some(state.as_str()) && code.is_some();
            let body = if ok { PAGE_OK } else { PAGE_FAIL };
            let resp = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nCache-Control: no-store\r\nConnection: close\r\n\r\n{}",
                body.len(), body
            );
            let _ = sock.write_all(resp.as_bytes()).await;
            if ok { return Ok::<String, String>(code.unwrap()); }
            if cancelled && got_state.as_deref() == Some(state.as_str()) { return Err("Sign-in was cancelled.".into()); }
            return Err("Sign-in check failed (state mismatch). Try again.".into());
        }
    })
    .await
    .map_err(|_| "Sign-in timed out. Try again.".to_string())??;

    #[derive(serde::Deserialize)]
    struct Tok { token: String }
    let res = crate::api::client()
        .post(format!("{}/api/launcher/token", crate::config::API_BASE))
        .json(&serde_json::json!({ "code": code, "verifier": verifier, "device": pc_name() }))
        .send().await.map_err(|e| e.to_string())?;
    if !res.status().is_success() {
        return Err(crate::api::error_text(res).await);
    }
    let t: Tok = res.json().await.map_err(|e| e.to_string())?;
    crate::secure_store::save_token(&t.token)?;
    Ok(t.token)
}
