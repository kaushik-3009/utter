//! Small HTTP helpers shared by the speech and AI-writing clients.

use std::sync::Mutex;
use std::time::Duration;

/// A shared HTTP client for this timeout. Reusing it keeps connections open
/// between requests, so each phrase skips the connection (and TLS) setup:
/// tens of milliseconds for a local server, a few hundred for a cloud one.
pub fn client(timeout_secs: u64) -> Result<reqwest::blocking::Client, String> {
    static CLIENTS: Mutex<Vec<(u64, reqwest::blocking::Client)>> = Mutex::new(Vec::new());
    let mut clients = CLIENTS.lock().map_err(|_| "Network is busy.".to_string())?;
    if let Some((_, c)) = clients.iter().find(|(t, _)| *t == timeout_secs) {
        return Ok(c.clone());
    }
    let c = reqwest::blocking::Client::builder()
        .timeout(Duration::from_secs(timeout_secs))
        .connect_timeout(Duration::from_secs(15))
        // Servers drop idle connections after a while; let go of ours first
        // so a request never lands on one that's already closed.
        .pool_idle_timeout(Duration::from_secs(25))
        .tcp_nodelay(true)
        .user_agent("Utter/0.1")
        .build()
        .map_err(|e| e.to_string())?;
    clients.push((timeout_secs, c.clone()));
    Ok(c)
}

/// Sends the request and returns the JSON body, or a human-readable error.
pub fn send_json(
    req: reqwest::blocking::RequestBuilder,
    service: &str,
) -> Result<serde_json::Value, String> {
    let resp = req.send().map_err(|e| {
        if e.is_timeout() {
            format!("{service} took too long to answer. Try again.")
        } else if e.is_connect() {
            format!("Couldn't reach {service}. Check your internet connection (or that the server is running).")
        } else {
            format!("{service}: {e}")
        }
    })?;
    let status = resp.status();
    let body = resp.text().map_err(|e| format!("{service}: {e}"))?;
    if !status.is_success() {
        return Err(describe_error(service, status.as_u16(), &body));
    }
    serde_json::from_str(&body)
        .map_err(|_| format!("{service} sent an unexpected reply: {}", excerpt(&body)))
}

fn describe_error(service: &str, status: u16, body: &str) -> String {
    let detail = serde_json::from_str::<serde_json::Value>(body)
        .ok()
        .and_then(|v| {
            v.pointer("/error/message")
                .or_else(|| v.get("error"))
                .or_else(|| v.get("message"))
                .or_else(|| v.get("detail"))
                .map(|m| match m {
                    serde_json::Value::String(s) => s.clone(),
                    other => other.to_string(),
                })
        })
        .unwrap_or_else(|| excerpt(body));
    let hint = match status {
        401 | 403 => " Check your API key in Settings.",
        402 => " Your account is out of credits.",
        404 => " Check the model name.",
        429 => " You're being rate-limited; wait a moment.",
        _ => "",
    };
    let detail = detail.trim().trim_end_matches('.');
    format!("{service} error {status}: {detail}.{hint}")
}

fn excerpt(s: &str) -> String {
    let t: String = s.chars().take(200).collect();
    if s.chars().count() > 200 {
        format!("{t}…")
    } else {
        t
    }
}

pub fn join_url(base: &str, path: &str) -> String {
    format!(
        "{}/{}",
        base.trim_end_matches('/'),
        path.trim_start_matches('/')
    )
}

#[cfg(test)]
mod tests {
    #[test]
    fn join_url_handles_slashes() {
        assert_eq!(
            super::join_url("https://a/v1/", "/chat"),
            "https://a/v1/chat"
        );
        assert_eq!(super::join_url("https://a/v1", "chat"), "https://a/v1/chat");
    }
}
