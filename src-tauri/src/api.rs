use serde_json::Value;

pub fn client() -> reqwest::Client {
    reqwest::Client::builder()
        .user_agent(concat!("NolvusLauncher/", env!("CARGO_PKG_VERSION")))
        .https_only(!crate::config::API_BASE.starts_with("http://127.0.0.1"))
        .timeout(std::time::Duration::from_secs(60))
        .build()
        .expect("http client")
}

pub async fn error_text(res: reqwest::Response) -> String {
    let status = res.status();
    match res.json::<Value>().await {
        Ok(v) => v.get("error").and_then(|e| e.as_str()).map(String::from).unwrap_or_else(|| status.to_string()),
        Err(_) => status.to_string(),
    }
}

fn token() -> Result<String, String> {
    crate::secure_store::load_token().ok_or_else(|| "NOT_SIGNED_IN".to_string())
}

pub async fn get(path: &str) -> Result<Value, String> {
    let res = client().get(format!("{}{}", crate::config::API_BASE, path)).bearer_auth(token()?).send().await.map_err(|e| e.to_string())?;
    if res.status() == 401 { crate::secure_store::clear_token(); return Err("NOT_SIGNED_IN".into()); }
    if !res.status().is_success() { return Err(error_text(res).await); }
    res.json().await.map_err(|e| e.to_string())
}

pub async fn post(path: &str, body: Value) -> Result<Value, String> {
    let res = client().post(format!("{}{}", crate::config::API_BASE, path)).bearer_auth(token()?).json(&body).send().await.map_err(|e| e.to_string())?;
    if res.status() == 401 { crate::secure_store::clear_token(); return Err("NOT_SIGNED_IN".into()); }
    if !res.status().is_success() { return Err(error_text(res).await); }
    res.json().await.map_err(|e| e.to_string())
}
