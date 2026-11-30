//! URL and address rules of the download engine: which schemes, hosts and addresses a request may reach.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};
use std::time::Duration;

use reqwest::Url;

/// Limits applied to every download.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DownloadPolicy {
    /// Largest body accepted, in bytes.
    pub max_bytes: u64,
    /// Time allowed for connecting to a host.
    pub connect_timeout: Duration,
    /// Longest wait for response headers or for the next body chunk.
    pub stall_timeout: Duration,
    /// Redirect hops followed before the download fails.
    pub max_redirects: u8,
    /// Lets loopback addresses through. Tests use it for the local fixture server.
    pub allow_insecure_loopback: bool,
    /// Refuses private, loopback, link-local and other non-public addresses.
    pub block_private: bool,
}

impl Default for DownloadPolicy {
    fn default() -> Self {
        Self {
            max_bytes: 1 << 30,
            connect_timeout: Duration::from_secs(10),
            stall_timeout: Duration::from_secs(30),
            max_redirects: 5,
            allow_insecure_loopback: false,
            block_private: true,
        }
    }
}

/// URL rewrites that point artifact downloads at a mirror. Hashes are still checked after a rewrite.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Mirror {
    /// Pairs of `(from, to)` URL prefixes; the first matching prefix wins.
    pub rewrites: Vec<(String, String)>,
    /// Allows plain `http` for hosts that resolve only to loopback or private addresses.
    pub allow_http: bool,
}

impl Mirror {
    /// Returns `url` with the first matching prefix replaced, or `url` unchanged.
    #[must_use]
    pub fn rewrite(&self, url: &str) -> String {
        for (from, to) in &self.rewrites {
            if let Some(rest) = url.strip_prefix(from.as_str()) {
                return format!("{to}{rest}");
            }
        }
        url.to_owned()
    }
}

/// Renders a URL for an error message: scheme, host and path only, so query strings (tokens) never leak.
#[must_use]
pub fn redacted(url: &Url) -> String {
    format!("{}://{}{}", url.scheme(), url.host_str().unwrap_or("?"), url.path())
}

/// Checks the scheme of a URL against the mirror rules. Plain `http` needs `allow_http`.
pub fn check_scheme(url: &Url, mirror: &Mirror) -> Result<(), crate::error::FetchError> {
    match url.scheme() {
        "https" => Ok(()),
        "http" if mirror.allow_http => Ok(()),
        _ => Err(crate::error::FetchError::BlockedUrl(redacted(url))),
    }
}

/// True for addresses that are not reachable on the public internet.
#[must_use]
pub fn is_non_public(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => is_non_public_v4(v4),
        IpAddr::V6(v6) => match v6.to_ipv4_mapped() {
            Some(v4) => is_non_public_v4(v4),
            None => is_non_public_v6(v6),
        },
    }
}

fn is_non_public_v4(v4: Ipv4Addr) -> bool {
    let o = v4.octets();
    v4.is_private()
        || v4.is_loopback()
        || v4.is_link_local()
        || v4.is_unspecified()
        || v4.is_broadcast()
        || v4.is_documentation()
        || o[0] == 0
        // 100.64.0.0/10: carrier-grade NAT shared space.
        || (o[0] == 100 && (o[1] & 0xc0) == 64)
}

fn is_non_public_v6(v6: Ipv6Addr) -> bool {
    let first = v6.segments()[0];
    v6.is_loopback()
        || v6.is_unspecified()
        // fc00::/7 unique local addresses.
        || (first & 0xfe00) == 0xfc00
        // fe80::/10 link-local addresses.
        || (first & 0xffc0) == 0xfe80
}

/// Decides whether a resolved address may be contacted under `policy`.
#[must_use]
pub fn address_allowed(ip: IpAddr, policy: &DownloadPolicy) -> bool {
    if !policy.block_private {
        return true;
    }
    let loopback = match ip {
        IpAddr::V4(v4) => v4.is_loopback(),
        IpAddr::V6(v6) => v6.is_loopback() || v6.to_ipv4_mapped().is_some_and(|v4| v4.is_loopback()),
    };
    if loopback {
        return policy.allow_insecure_loopback;
    }
    !is_non_public(ip)
}
