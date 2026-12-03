//! Optional Open-LLM-VTuber backend discovery for the standalone 3D rehearsal page.
//!
//! The 3D page talks to the upstream client websocket directly (see web/js/vtuber-source.js); this module does not
//! proxy that traffic. It only validates the configured endpoint and probes it, so the operator pages can tell whether
//! the optional Python backend is running instead of asking a human to check port 12393 by hand.
//!
//! The target is loopback-only on purpose: the page is served by the local orchestrator and must never reach a remote
//! host from the presenter machine. An invalid override falls back to the documented default and is logged once.
//!
//! Endpoint: VTUBER_BACKEND_URL (default ws://127.0.0.1:12393/client-ws, the Open-LLM-VTuber v1.2.1 client path).

use serde::Serialize;
use std::time::{Duration, Instant};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpStream;

/// Open-LLM-VTuber serves its browser client protocol on this websocket path by default.
pub const DEFAULT_BACKEND_URL: &str = "ws://127.0.0.1:12393/client-ws";
const DEFAULT_PORT: u16 = 12393;
const DEFAULT_PATH: &str = "/client-ws";
const PROBE_TIMEOUT: Duration = Duration::from_millis(450);
const MAX_URL_CHARS: usize = 512;

/// A validated loopback endpoint for the optional upstream backend.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VtuberEndpoint {
    ws_url: String,
    origin: String,
    host: String,
    port: u16,
    secure: bool,
}

/// What the operator pages need to know about the optional backend. Serialized as the /api/vtuber response.
#[derive(Debug, Clone, Serialize)]
pub struct VtuberStatus {
    pub configured: bool,
    pub ws_url: String,
    pub reachable: bool,
    pub latency_ms: Option<u64>,
    pub detail: String,
}

impl VtuberEndpoint {
    pub fn default_loopback() -> Self {
        Self::parse(DEFAULT_BACKEND_URL)
            .expect("the built-in VTuber endpoint is a valid loopback URL")
    }

    /// Reads the optional override. An invalid value is reported to the caller and the loopback default is kept.
    pub fn from_env() -> (Self, Option<String>) {
        match std::env::var("VTUBER_BACKEND_URL") {
            Ok(raw) if !raw.trim().is_empty() => match Self::parse(&raw) {
                Ok(endpoint) => (endpoint, None),
                Err(error) => (
                    Self::default_loopback(),
                    Some(format!("VTUBER_BACKEND_URL ignored: {error}")),
                ),
            },
            _ => (Self::default_loopback(), None),
        }
    }

    /// Accepts ws:// or wss:// URLs whose host resolves to loopback (localhost, 127.0.0.0/8 or ::1).
    pub fn parse(raw: &str) -> Result<Self, String> {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return Err("the URL is empty".to_string());
        }
        if trimmed.chars().count() > MAX_URL_CHARS {
            return Err(format!("the URL is longer than {MAX_URL_CHARS} characters"));
        }
        let (scheme, rest) = trimmed
            .split_once("://")
            .ok_or_else(|| "missing the ws:// or wss:// scheme".to_string())?;
        let secure = match scheme.to_ascii_lowercase().as_str() {
            "ws" => false,
            "wss" => true,
            other => return Err(format!("unsupported scheme {other:?}; use ws or wss")),
        };
        let (authority, path) = match rest.split_once('/') {
            Some((authority, path)) => (authority, format!("/{path}")),
            None => (rest, DEFAULT_PATH.to_string()),
        };
        if authority.contains('@') {
            return Err("credentials are not allowed in the backend URL".to_string());
        }
        if path.chars().any(char::is_whitespace) {
            return Err("the path contains whitespace".to_string());
        }
        if path.contains(['?', '#']) {
            return Err("the path cannot contain a query or a fragment".to_string());
        }
        let (host, port) = split_authority(authority)?;
        if !is_loopback_host(&host) {
            return Err(format!(
                "{host} is not loopback; the optional backend has to run on this machine"
            ));
        }
        let canonical_authority = if host.contains(':') {
            format!("[{host}]:{port}")
        } else {
            format!("{host}:{port}")
        };
        let scheme = if secure { "wss" } else { "ws" };
        let http_scheme = if secure { "https" } else { "http" };
        Ok(Self {
            ws_url: format!("{scheme}://{canonical_authority}{path}"),
            origin: format!("{http_scheme}://{canonical_authority}"),
            host,
            port,
            secure,
        })
    }

    pub fn ws_url(&self) -> &str {
        &self.ws_url
    }

    /// HTTP origin of the same server, used by the probe (the websocket path would hold the connection open).
    pub fn origin(&self) -> &str {
        &self.origin
    }

    /// Probes the backend without keeping a connection: TCP connect plus a one-line HTTP request for ws endpoints.
    /// wss is verified at TCP level only because the workspace has no TLS stack for a throw-away probe.
    pub async fn probe(&self) -> VtuberStatus {
        let started = Instant::now();
        let outcome = tokio::time::timeout(PROBE_TIMEOUT, self.probe_once()).await;
        match outcome {
            Ok(Ok(head)) => {
                let speaks_http = head.starts_with("HTTP/");
                let (reachable, detail) = match (self.secure, speaks_http) {
                    (true, _) => (true, "TLS port open (TLS not verified)".to_string()),
                    (false, true) => (true, "upstream answered HTTP".to_string()),
                    (false, false) => (
                        false,
                        "the port answers but does not look like the upstream HTTP server"
                            .to_string(),
                    ),
                };
                VtuberStatus {
                    configured: true,
                    ws_url: self.ws_url.clone(),
                    reachable,
                    latency_ms: Some(started.elapsed().as_millis() as u64),
                    detail,
                }
            }
            Ok(Err(error)) => VtuberStatus {
                configured: true,
                ws_url: self.ws_url.clone(),
                reachable: false,
                latency_ms: Some(started.elapsed().as_millis() as u64),
                detail: format!("no response: {error}"),
            },
            Err(_) => VtuberStatus {
                configured: true,
                ws_url: self.ws_url.clone(),
                reachable: false,
                latency_ms: None,
                detail: format!("no response within {} ms", PROBE_TIMEOUT.as_millis()),
            },
        }
    }

    async fn probe_once(&self) -> Result<String, String> {
        let mut stream = TcpStream::connect((self.host.as_str(), self.port))
            .await
            .map_err(|error| error.to_string())?;
        if self.secure {
            return Ok(String::new());
        }
        let authority = if self.host.contains(':') {
            format!("[{}]:{}", self.host, self.port)
        } else {
            format!("{}:{}", self.host, self.port)
        };
        let request = format!("GET / HTTP/1.0\r\nHost: {authority}\r\nConnection: close\r\n\r\n");
        stream
            .write_all(request.as_bytes())
            .await
            .map_err(|error| error.to_string())?;
        let mut head = [0_u8; 16];
        let read = stream
            .read(&mut head)
            .await
            .map_err(|error| error.to_string())?;
        Ok(String::from_utf8_lossy(&head[..read]).to_string())
    }
}

fn split_authority(authority: &str) -> Result<(String, u16), String> {
    if authority.is_empty() {
        return Err("missing host".to_string());
    }
    if let Some(rest) = authority.strip_prefix('[') {
        let (host, tail) = rest
            .split_once(']')
            .ok_or_else(|| "unterminated IPv6 address".to_string())?;
        if host.is_empty() {
            return Err("missing host".to_string());
        }
        let port = match tail {
            "" => DEFAULT_PORT,
            tail => match tail.strip_prefix(':') {
                Some(value) => parse_port(value)?,
                None => {
                    return Err(format!(
                        "unexpected characters after the IPv6 address: {tail}"
                    ))
                }
            },
        };
        return Ok((host.to_ascii_lowercase(), port));
    }
    match authority.rsplit_once(':') {
        Some((host, value)) if !host.is_empty() => {
            Ok((host.to_ascii_lowercase(), parse_port(value)?))
        }
        Some(_) => Err("missing host".to_string()),
        None => Ok((authority.to_ascii_lowercase(), DEFAULT_PORT)),
    }
}

fn parse_port(value: &str) -> Result<u16, String> {
    match value.parse::<u16>() {
        Ok(port) if port > 0 => Ok(port),
        _ => Err(format!("invalid port {value:?}")),
    }
}

fn is_loopback_host(host: &str) -> bool {
    host == "localhost"
        || host == "::1"
        || host
            .parse::<std::net::Ipv4Addr>()
            .is_ok_and(|address| address.is_loopback())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_the_documented_loopback_endpoint() {
        let endpoint = VtuberEndpoint::default_loopback();
        assert_eq!(endpoint.ws_url(), DEFAULT_BACKEND_URL);
        assert_eq!(endpoint.origin(), "http://127.0.0.1:12393");
    }

    #[test]
    fn normalizes_a_bare_loopback_url() {
        let endpoint = VtuberEndpoint::parse("ws://127.0.0.1").unwrap();
        assert_eq!(endpoint.ws_url(), DEFAULT_BACKEND_URL);
    }

    #[test]
    fn accepts_localhost_any_loopback_ip_and_ipv6() {
        assert_eq!(
            VtuberEndpoint::parse("ws://localhost:12393/client-ws")
                .unwrap()
                .ws_url(),
            "ws://localhost:12393/client-ws"
        );
        assert_eq!(
            VtuberEndpoint::parse("ws://127.0.0.53:9000/x")
                .unwrap()
                .ws_url(),
            "ws://127.0.0.53:9000/x"
        );
        assert_eq!(
            VtuberEndpoint::parse("wss://[::1]/client-ws")
                .unwrap()
                .ws_url(),
            "wss://[::1]:12393/client-ws"
        );
    }

    #[test]
    fn rejects_remote_or_malformed_targets() {
        for raw in [
            "ws://192.168.1.20:12393/client-ws",
            "ws://vtuber.example/client-ws",
            "http://127.0.0.1:12393/client-ws",
            "ws://user:pass@127.0.0.1:12393/client-ws",
            "127.0.0.1:12393",
            "ws://127.0.0.1:0/client-ws",
            "ws://127.0.0.1:99999/client-ws",
            "ws://127.0.0.1/client-ws?x=1",
            " ",
        ] {
            assert!(
                VtuberEndpoint::parse(raw).is_err(),
                "{raw} should be rejected"
            );
        }
    }

    #[tokio::test]
    async fn probes_an_http_service_on_loopback() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let server = tokio::spawn(async move {
            let (mut stream, _) = listener.accept().await.unwrap();
            let mut request = [0_u8; 256];
            let _ = stream.read(&mut request).await;
            let _ = stream
                .write_all(b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n")
                .await;
        });
        let endpoint = VtuberEndpoint::parse(&format!("ws://127.0.0.1:{port}/client-ws")).unwrap();
        let status = endpoint.probe().await;
        assert!(status.reachable, "{}", status.detail);
        assert!(status.detail.contains("HTTP"), "{}", status.detail);
        server.abort();
    }

    #[tokio::test]
    async fn reports_a_closed_port_as_unreachable() {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        drop(listener);
        let endpoint = VtuberEndpoint::parse(&format!("ws://127.0.0.1:{port}/client-ws")).unwrap();
        let status = endpoint.probe().await;
        assert!(!status.reachable);
        assert!(!status.detail.is_empty());
    }
}
