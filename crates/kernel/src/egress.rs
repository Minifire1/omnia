//! The single outbound HTTP client of the OMNIA core.
//!
//! Every network request the core makes goes through [`Egress`]. It reaches
//! services on this PC over plain HTTP, and the few cloud hosts in
//! [`CLOUD_HOSTS`] over HTTPS only. A request to any other host is refused
//! before a connection is opened. System proxies are ignored (a proxy would
//! carry "local" traffic off the machine) and redirects are never followed (a
//! service could otherwise bounce a request elsewhere).
//!
//! Egress only decides *where* a request may go. Whether content may be sent
//! to a cloud host is decided by the permission check and the consent screen
//! before a request is built.

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::time::Duration;

pub use reqwest::Url;

/// How long to wait for a local service to accept a connection. Local
/// connections either succeed at once or are refused, so this only matters
/// for a firewall that silently drops packets.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(3);
/// Connecting to a cloud host crosses the internet and a TLS handshake.
const CLOUD_CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
/// How long the reachability check waits for any answer at all.
const REACHABLE_TIMEOUT: Duration = Duration::from_secs(5);

/// The only hosts off this PC that OMNIA may contact, always over HTTPS on
/// the default port.
pub const CLOUD_HOSTS: &[&str] = &["api.anthropic.com"];

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum EgressError {
    #[error("\"{0}\" is not a valid http:// address")]
    InvalidUrl(String),
    #[error("{0} is not on this PC. This version of OMNIA only connects to services on this computer (localhost).")]
    NotLocal(String),
    #[error(
        "{0} is not a service OMNIA may contact. It only connects to services on this PC and to api.anthropic.com."
    )]
    NotAllowed(String),
}

/// The outbound HTTP client. Cheap to clone; clones share one connection pool.
#[derive(Clone)]
pub struct Egress {
    local: reqwest::Client,
    cloud: reqwest::Client,
}

impl Default for Egress {
    fn default() -> Self {
        Self::new()
    }
}

impl Egress {
    pub fn new() -> Self {
        let local = reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(CONNECT_TIMEOUT)
            // "localhost" always means this machine, whatever DNS or the
            // hosts file say.
            .resolve("localhost", SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0))
            .user_agent(concat!("OMNIA/", env!("CARGO_PKG_VERSION")))
            .build()
            .expect("the HTTP client configuration is valid");
        let cloud = reqwest::Client::builder()
            .no_proxy()
            .https_only(true)
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(CLOUD_CONNECT_TIMEOUT)
            .user_agent(concat!("OMNIA/", env!("CARGO_PKG_VERSION")))
            .build()
            .expect("the HTTP client configuration is valid");
        Self { local, cloud }
    }

    /// Starts a GET request, after checking where it goes.
    pub fn get(&self, url: &Url) -> Result<reqwest::RequestBuilder, EgressError> {
        Ok(self.client_for(url)?.get(url.clone()))
    }

    /// Starts a POST request, after checking where it goes.
    pub fn post(&self, url: &Url) -> Result<reqwest::RequestBuilder, EgressError> {
        Ok(self.client_for(url)?.post(url.clone()))
    }

    /// True if anything answers at `url`, whatever the answer. Sends a bare
    /// HEAD request: no content, no credentials. Used to tell whether this PC
    /// is online before offering a cloud model.
    pub async fn reachable(&self, url: &Url) -> bool {
        let Ok(client) = self.client_for(url) else { return false };
        client.head(url.clone()).timeout(REACHABLE_TIMEOUT).send().await.is_ok()
    }

    fn client_for(&self, url: &Url) -> Result<&reqwest::Client, EgressError> {
        if ensure_local(url).is_ok() {
            return Ok(&self.local);
        }
        ensure_cloud(url)?;
        Ok(&self.cloud)
    }
}

/// Parses a user-supplied base address such as `http://127.0.0.1:11434` and
/// checks that it points at this PC. A missing scheme is read as `http://`.
pub fn parse_local_url(input: &str) -> Result<Url, EgressError> {
    let trimmed = input.trim();
    let with_scheme = if trimmed.contains("://") { trimmed.to_owned() } else { format!("http://{trimmed}") };
    let url = Url::parse(&with_scheme).map_err(|_| EgressError::InvalidUrl(trimmed.to_owned()))?;
    if url.scheme() != "http" || url.host().is_none() || !url.username().is_empty() || url.password().is_some() {
        return Err(EgressError::InvalidUrl(trimmed.to_owned()));
    }
    ensure_local(&url)?;
    Ok(url)
}

/// Loopback only: 127.0.0.0/8, ::1 and the name `localhost`.
fn ensure_local(url: &Url) -> Result<(), EgressError> {
    let local = match url.host() {
        Some(url::Host::Ipv4(ip)) => ip.is_loopback(),
        Some(url::Host::Ipv6(ip)) => ip.is_loopback(),
        Some(url::Host::Domain(name)) => name.eq_ignore_ascii_case("localhost"),
        None => false,
    };
    if local { Ok(()) } else { Err(EgressError::NotLocal(url.host_str().unwrap_or_default().to_owned())) }
}

/// HTTPS, one of [`CLOUD_HOSTS`], default port, no credentials in the URL.
fn ensure_cloud(url: &Url) -> Result<(), EgressError> {
    let allowed = url.scheme() == "https"
        && url.port().is_none()
        && url.username().is_empty()
        && url.password().is_none()
        && matches!(url.host(), Some(url::Host::Domain(name)) if CLOUD_HOSTS.iter().any(|h| name.eq_ignore_ascii_case(h)));
    if allowed { Ok(()) } else { Err(EgressError::NotAllowed(url.host_str().unwrap_or_default().to_owned())) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn accepts_only_loopback_addresses() {
        for ok in [
            "http://127.0.0.1:11434",
            "127.0.0.1:11434",
            "http://localhost:11434",
            "http://[::1]:11434",
            "http://127.8.9.10",
        ] {
            assert!(parse_local_url(ok).is_ok(), "{ok} should be accepted");
        }
        for remote in [
            "http://192.168.1.20:11434",
            "http://10.0.0.5",
            "http://example.com",
            "http://localhost.example.com",
            "http://0.0.0.0:11434",
            "http://[::]:11434",
        ] {
            assert!(matches!(parse_local_url(remote), Err(EgressError::NotLocal(_))), "{remote} should be refused");
        }
        for invalid in ["", "https://127.0.0.1", "ftp://127.0.0.1", "http://user:pw@127.0.0.1", "not a url at all"] {
            assert!(parse_local_url(invalid).is_err(), "{invalid} should be invalid");
        }
    }

    #[test]
    fn requests_to_other_hosts_are_refused_before_connecting() {
        let egress = Egress::new();
        for refused in [
            "http://example.com/api/tags",
            "https://example.com/v1/messages",
            // The cloud host, but not over HTTPS on its default port.
            "http://api.anthropic.com/v1/messages",
            "https://api.anthropic.com:8443/v1/messages",
            "https://user:pw@api.anthropic.com/v1/messages",
            "https://api.anthropic.com.example.com/v1/messages",
            "https://192.168.1.20/v1/messages",
        ] {
            let url = Url::parse(refused).unwrap();
            assert!(matches!(egress.get(&url), Err(EgressError::NotAllowed(_))), "{refused}");
            assert!(matches!(egress.post(&url), Err(EgressError::NotAllowed(_))), "{refused}");
        }
    }

    #[test]
    fn the_cloud_host_is_allowed_over_https_only() {
        let egress = Egress::new();
        for allowed in ["https://api.anthropic.com/v1/messages", "https://API.anthropic.com/v1/models"] {
            assert!(egress.post(&Url::parse(allowed).unwrap()).is_ok(), "{allowed}");
        }
        // Local services stay reachable over plain HTTP.
        assert!(egress.get(&Url::parse("http://127.0.0.1:11434/api/tags").unwrap()).is_ok());
        // The Ollama address setting still only takes addresses on this PC.
        assert!(matches!(parse_local_url("https://api.anthropic.com"), Err(EgressError::InvalidUrl(_))));
    }
}
