//! Short-lived local loopback HTTP listener that captures OAuth 2.0 redirect callbacks.

use std::{
    collections::HashMap,
    io::{Read, Write},
    net::{TcpListener, TcpStream},
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};

use tokio::sync::oneshot;

pub const DEFAULT_CALLBACK_PORT: u16 = 43821;
const LISTEN_TIMEOUT: Duration = Duration::from_secs(300);
const POLL_INTERVAL: Duration = Duration::from_millis(40);
const READ_TIMEOUT: Duration = Duration::from_millis(500);

/// Returns the local OAuth callback port: runtime `OAUTH_CALLBACK_PORT`, then
/// compile-time `OAUTH_CALLBACK_PORT`, falling back to [`DEFAULT_CALLBACK_PORT`].
pub fn callback_port() -> u16 {
    std::env::var("OAUTH_CALLBACK_PORT")
        .ok()
        .and_then(|v| parse_port(&v))
        .or_else(|| option_env!("OAUTH_CALLBACK_PORT").and_then(parse_port))
        .unwrap_or(DEFAULT_CALLBACK_PORT)
}

fn parse_port(raw: &str) -> Option<u16> {
    raw.trim().parse::<u16>().ok().filter(|&port| port > 0)
}

/// Result delivered by the loopback callback listener.
#[derive(Debug, PartialEq, Eq)]
pub enum CallbackResult {
    Code(String),
    Denied(String),
    Cancelled,
    TimedOut,
    Failed(String),
}

/// Handle to an in-flight loopback listener; dropping or calling `cancel()` stops it.
pub struct CallbackListener {
    #[cfg(test)]
    bound_port: u16,
    cancelled: Arc<AtomicBool>,
    rx: Option<oneshot::Receiver<CallbackResult>>,
    handle: Option<std::thread::JoinHandle<()>>,
}

impl CallbackListener {
    #[cfg(test)]
    pub fn port(&self) -> u16 {
        self.bound_port
    }

    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }

    /// Signals the listener thread to stop and waits for it to exit so the bound port is freed.
    pub fn cancel_and_wait(mut self) {
        self.cancelled.store(true, Ordering::Relaxed);
        if let Some(handle) = self.handle.take() {
            let _ = handle.join();
        }
    }

    pub fn take_receiver(&mut self) -> Option<oneshot::Receiver<CallbackResult>> {
        self.rx.take()
    }
}

impl Drop for CallbackListener {
    fn drop(&mut self) {
        self.cancelled.store(true, Ordering::Relaxed);
    }
}

/// Binds `127.0.0.1:<port>` and waits on a background thread for a single callback matching `expected_path`.
pub fn start_listener(
    port: u16,
    expected_path: &'static str,
    expected_state: String,
    service_name: &'static str,
) -> Result<CallbackListener, String> {
    let listener = TcpListener::bind(("127.0.0.1", port)).map_err(|error| {
        format!("Could not bind local callback port {port}: {error}")
    })?;
    let bound_port = listener
        .local_addr()
        .map(|addr| addr.port())
        .unwrap_or(port);
    listener
        .set_nonblocking(true)
        .map_err(|error| format!("Could not configure callback listener: {error}"))?;

    let cancelled = Arc::new(AtomicBool::new(false));
    let cancel_flag = Arc::clone(&cancelled);
    let (tx, rx) = oneshot::channel();

    let handle = std::thread::Builder::new()
        .name(format!("oauth-callback-{bound_port}"))
        .spawn(move || {
            let deadline = Instant::now() + LISTEN_TIMEOUT;
            let result = loop {
                if cancel_flag.load(Ordering::Relaxed) {
                    break CallbackResult::Cancelled;
                }
                if Instant::now() >= deadline {
                    break CallbackResult::TimedOut;
                }
                match listener.accept() {
                    Ok((mut stream, _)) => {
                        if let Some(outcome) =
                            handle_connection(&mut stream, expected_path, &expected_state, service_name)
                        {
                            break outcome;
                        }
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                        std::thread::sleep(POLL_INTERVAL);
                    }
                    Err(error) => {
                        break CallbackResult::Failed(format!("Callback listener error: {error}"));
                    }
                }
            };
            let _ = tx.send(result);
        })
        .map_err(|error| format!("Could not start callback thread: {error}"))?;

    Ok(CallbackListener {
        #[cfg(test)]
        bound_port,
        cancelled,
        rx: Some(rx),
        handle: Some(handle),
    })
}

fn handle_connection(
    stream: &mut TcpStream,
    expected_path: &str,
    expected_state: &str,
    service_name: &str,
) -> Option<CallbackResult> {
    let _ = stream.set_nonblocking(false);
    let _ = stream.set_read_timeout(Some(READ_TIMEOUT));

    let mut buf = [0_u8; 4096];
    let n = match stream.read(&mut buf) {
        Ok(0) | Err(_) => return None,
        Ok(n) => n,
    };
    let request = String::from_utf8_lossy(&buf[..n]);
    handle_http_request(&request, stream, expected_path, expected_state, service_name)
}

fn handle_http_request(
    request: &str,
    writer: &mut impl Write,
    expected_path: &str,
    expected_state: &str,
    service_name: &str,
) -> Option<CallbackResult> {
    let request_line = request.lines().next()?;
    let target = request_line.split_whitespace().nth(1)?;
    let (path, query) = match target.split_once('?') {
        Some((p, q)) => (p, q),
        None => (target, ""),
    };

    if path != expected_path {
        write_html(
            writer,
            "404 Not Found",
            "Not Found",
            "This local callback endpoint is waiting for an OAuth redirect.",
        );
        return None;
    }

    let params: HashMap<String, String> = url::form_urlencoded::parse(query.as_bytes())
        .into_owned()
        .collect();
    if params.get("state").map(String::as_str) != Some(expected_state) {
        write_html(
            writer,
            "400 Bad Request",
            "State mismatch",
            "The OAuth state check failed. Please restart sign-in from SuperBrainz.",
        );
        return None;
    }

    if let Some(error) = params.get("error") {
        let description = params
            .get("error_description")
            .cloned()
            .unwrap_or_else(|| error.clone());
        write_html(
            writer,
            "200 OK",
            "Authorization cancelled",
            &format!("{service_name} authorization was not completed. You can close this tab."),
        );
        return Some(CallbackResult::Denied(description));
    }

    match params.get("code").filter(|code| !code.is_empty()) {
        Some(code) => {
            write_html(
                writer,
                "200 OK",
                &format!("Connected to {service_name}"),
                "Authorization received. You can close this tab and return to SuperBrainz.",
            );
            Some(CallbackResult::Code(code.clone()))
        }
        None => {
            write_html(
                writer,
                "400 Bad Request",
                "Missing authorization code",
                "No authorization code was returned. Please try again from SuperBrainz.",
            );
            Some(CallbackResult::Failed(
                "Callback did not include an authorization code.".to_owned(),
            ))
        }
    }
}

fn write_html(stream: &mut impl Write, status: &str, heading: &str, message: &str) {
    let body = format!(
        "<!doctype html><html><head><meta charset=\"utf-8\"><title>{heading}</title>\
         <style>body{{font-family:-apple-system,BlinkMacSystemFont,sans-serif;max-width:440px;\
         margin:72px auto;padding:0 24px;color:#1e293b;background:#f8fafc}}\
         h1{{font-size:18px;margin:0 0 8px}}p{{font-size:14px;color:#475569;line-height:1.5;margin:0}}</style>\
         </head><body><h1>{heading}</h1><p>{message}</p></body></html>"
    );
    let response = format!(
        "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    let _ = stream.write_all(response.as_bytes());
    let _ = stream.flush();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn loopback_captures_valid_code_and_ignores_unrelated_paths() {
        let mut favicon_resp = Vec::new();
        let ignored = handle_http_request(
            "GET /favicon.ico HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n",
            &mut favicon_resp,
            "/callback/musicbrainz",
            "state-123",
            "MusicBrainz",
        );
        assert!(ignored.is_none());
        assert!(String::from_utf8_lossy(&favicon_resp).contains("404 Not Found"));

        let mut ok_resp = Vec::new();
        let result = handle_http_request(
            "GET /callback/musicbrainz?code=abc-xyz&state=state-123 HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n",
            &mut ok_resp,
            "/callback/musicbrainz",
            "state-123",
            "MusicBrainz",
        );
        let resp_text = String::from_utf8_lossy(&ok_resp);
        assert!(resp_text.contains("200 OK"));
        assert!(resp_text.contains("Connected to MusicBrainz"));
        assert_eq!(result, Some(CallbackResult::Code("abc-xyz".to_owned())));
    }

    #[test]
    fn loopback_ignores_mismatched_state_and_unverified_errors() {
        let mut resp = Vec::new();
        let result = handle_http_request(
            "GET /callback/critiquebrainz?code=abc&state=wrong HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n",
            &mut resp,
            "/callback/critiquebrainz",
            "expected-state",
            "CritiqueBrainz",
        );
        assert!(String::from_utf8_lossy(&resp).contains("400 Bad Request"));
        assert_eq!(result, None);

        let mut spoofed_err_resp = Vec::new();
        let spoofed = handle_http_request(
            "GET /callback/critiquebrainz?error=access_denied&error_description=spoofed HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n",
            &mut spoofed_err_resp,
            "/callback/critiquebrainz",
            "expected-state",
            "CritiqueBrainz",
        );
        assert!(String::from_utf8_lossy(&spoofed_err_resp).contains("400 Bad Request"));
        assert_eq!(spoofed, None);

        let mut verified_err_resp = Vec::new();
        let denied = handle_http_request(
            "GET /callback/critiquebrainz?error=access_denied&error_description=User%20denied&state=expected-state HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n",
            &mut verified_err_resp,
            "/callback/critiquebrainz",
            "expected-state",
            "CritiqueBrainz",
        );
        assert!(String::from_utf8_lossy(&verified_err_resp).contains("200 OK"));
        assert_eq!(denied, Some(CallbackResult::Denied("User denied".to_owned())));
    }

    #[tokio::test]
    async fn loopback_stops_cleanly_on_cancel() {
        let mut listener =
            start_listener(0, "/callback/musicbrainz", "state-1".to_owned(), "MusicBrainz")
                .unwrap();
        let rx = listener.take_receiver().unwrap();
        listener.cancel();
        let result = rx.await.unwrap();
        assert_eq!(result, CallbackResult::Cancelled);
    }

    #[test]
    fn loopback_rebinds_same_port_immediately_after_cancel_and_wait() {
        let first =
            start_listener(0, "/callback/musicbrainz", "state-1".to_owned(), "MusicBrainz")
                .unwrap();
        let port = first.port();
        first.cancel_and_wait();

        let second = start_listener(
            port,
            "/callback/critiquebrainz",
            "state-2".to_owned(),
            "CritiqueBrainz",
        )
        .expect("port should be free immediately after cancel_and_wait");
        second.cancel_and_wait();
    }
}
