//! The single outbound HTTP client of the OMNIA core.
//!
//! Every network request the core makes goes through [`Egress`]. In this
//! version it only reaches services on this PC: a request to any other host is
//! refused before a connection is opened. System proxies are ignored (a proxy
//! would carry "local" traffic off the machine) and redirects are never
//! followed (a local service could otherwise bounce a request elsewhere).

use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::time::Duration;

pub use reqwest::Url;

/// How long to wait for a local service to accept a connection. Local
/// connections either succeed at once or are refused, so this only matters
/// for a firewall that silently drops packets.
const CONNECT_TIMEOUT: Duration = Duration::from_secs(3);

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum EgressError {
    #[error("\"{0}\" is not a valid http:// address")]
    InvalidUrl(String),
    #[error("{0} is not on this PC. This version of OMNIA only connects to services on this computer (localhost).")]
    NotLocal(String),
}

/// The outbound HTTP client. Cheap to clone; clones share one connection pool.
#[derive(Clone)]
pub struct Egress {
    client: reqwest::Client,
}

impl Default for Egress {
    fn default() -> Self {
        Self::new()
    }
}

impl Egress {
    pub fn new() -> Self {
        let client = reqwest::Client::builder()
            .no_proxy()
            .redirect(reqwest::redirect::Policy::none())
            .connect_timeout(CONNECT_TIMEOUT)
            // "localhost" always means this machine, whatever DNS or the
            // hosts file say.
            .resolve("localhost", SocketAddr::new(IpAddr::V4(Ipv4Addr::LOCALHOST), 0))
            .user_agent(concat!("OMNIA/", env!("CARGO_PKG_VERSION")))
            .build()
            .expect("the HTTP client configuration is valid");
        Self { client }
    }

    /// Starts a GET request, after checking the address stays on this PC.
    pub fn get(&self, url: &Url) -> Result<reqwest::RequestBuilder, EgressError> {
        ensure_local(url)?;
        Ok(self.client.get(url.clone()))
    }

    /// Starts a POST request, after checking the address stays on this PC.
    pub fn post(&self, url: &Url) -> Result<reqwest::RequestBuilder, EgressError> {
        ensure_local(url)?;
        Ok(self.client.post(url.clone()))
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
        let url = Url::parse("http://example.com/api/tags").unwrap();
        assert!(matches!(egress.get(&url), Err(EgressError::NotLocal(_))));
        assert!(matches!(egress.post(&url), Err(EgressError::NotLocal(_))));
    }
}
