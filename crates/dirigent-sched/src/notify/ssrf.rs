//! Address checks for push endpoints. An endpoint comes from a browser subscription and can be attacker-influenced, so
//! the server sends only to `https://` URLs whose host is a public address. The URL parser normalises decimal, octal
//! and hex IPv4 literals and IPv4-mapped IPv6, so the checks below see the real address.

use std::io;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};

use url::{Host, Url};

use crate::SchedError;

/// Resolves a host name to socket addresses. Injected so tests never touch the real DNS.
pub trait Resolver: Send + Sync {
    /// The addresses of `host` on `port`.
    ///
    /// # Errors
    ///
    /// Fails when the name does not resolve.
    fn resolve(&self, host: &str, port: u16) -> io::Result<Vec<SocketAddr>>;
}

/// The system resolver (`getaddrinfo` through the standard library).
#[derive(Debug, Default, Clone, Copy)]
pub struct SystemResolver;

impl Resolver for SystemResolver {
    fn resolve(&self, host: &str, port: u16) -> io::Result<Vec<SocketAddr>> {
        use std::net::ToSocketAddrs;
        Ok((host, port).to_socket_addrs()?.collect())
    }
}

/// Parses `endpoint` and checks it is an `https://` URL whose host is public. Returns the parsed URL.
///
/// # Errors
///
/// [`SchedError::UnsafeEndpoint`] for a malformed URL, a non-https scheme, userinfo, a host without a dot, or an IP
/// literal in a private, loopback, link-local, metadata or otherwise non-public range.
pub fn check_endpoint(endpoint: &str) -> Result<Url, SchedError> {
    let unsafe_endpoint = |why: &str| SchedError::UnsafeEndpoint(why.to_owned());
    let url = Url::parse(endpoint).map_err(|_| unsafe_endpoint("not a URL"))?;
    if url.scheme() != "https" {
        return Err(unsafe_endpoint("scheme must be https"));
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err(unsafe_endpoint("userinfo is not allowed"));
    }
    match url.host() {
        None => Err(unsafe_endpoint("missing host")),
        Some(Host::Ipv4(addr)) => check_public_ip(IpAddr::V4(addr)).map(|()| url),
        Some(Host::Ipv6(addr)) => check_public_ip(IpAddr::V6(addr)).map(|()| url),
        Some(Host::Domain(name)) => {
            if !name.contains('.') {
                return Err(unsafe_endpoint("host has no dot"));
            }
            // The last label decides: `.local`, `.internal` and `.localhost` are reserved for local use.
            let last = name.rsplit('.').next().unwrap_or_default();
            if ["local", "internal", "localhost"].iter().any(|tld| last.eq_ignore_ascii_case(tld)) {
                return Err(unsafe_endpoint("host name is local"));
            }
            Ok(url)
        }
    }
}

/// Checks `endpoint` and resolves its host through `resolver`. Every resolved address must be public, and the result
/// is the list the connection must be pinned to (so a second lookup at connect time cannot return a private address).
///
/// # Errors
///
/// [`SchedError::UnsafeEndpoint`] for a failed syntax or address check, or when the name resolves to nothing.
pub fn resolve_checked(
    endpoint: &str,
    resolver: &dyn Resolver,
) -> Result<(Url, Vec<SocketAddr>), SchedError> {
    let url = check_endpoint(endpoint)?;
    let port = url.port_or_known_default().unwrap_or(443);
    let addrs = match url.host() {
        Some(Host::Domain(name)) => resolver
            .resolve(name, port)
            .map_err(|e| SchedError::UnsafeEndpoint(format!("host does not resolve: {e}")))?,
        // IP literals were checked by `check_endpoint`; pin to the literal itself.
        _ => vec![SocketAddr::new(literal_ip(&url)?, port)],
    };
    if addrs.is_empty() {
        return Err(SchedError::UnsafeEndpoint("host resolves to no address".to_owned()));
    }
    for addr in &addrs {
        check_public_ip(addr.ip())?;
    }
    Ok((url, addrs))
}

/// The IP literal of a parsed URL host.
fn literal_ip(url: &Url) -> Result<IpAddr, SchedError> {
    match url.host() {
        Some(Host::Ipv4(addr)) => Ok(IpAddr::V4(addr)),
        Some(Host::Ipv6(addr)) => Ok(IpAddr::V6(addr)),
        _ => Err(SchedError::UnsafeEndpoint("host is not an IP literal".to_owned())),
    }
}

/// Fails unless `ip` is a public unicast address. IPv4-mapped IPv6 addresses are checked as their IPv4 form.
///
/// # Errors
///
/// [`SchedError::UnsafeEndpoint`] for any address outside the public ranges.
pub fn check_public_ip(ip: IpAddr) -> Result<(), SchedError> {
    let public = match ip {
        IpAddr::V4(v4) => is_public_v4(v4),
        IpAddr::V6(v6) => match v6.to_ipv4_mapped() {
            Some(mapped) => is_public_v4(mapped),
            None => is_public_v6(v6),
        },
    };
    if public { Ok(()) } else { Err(SchedError::UnsafeEndpoint(format!("address {ip} is not public"))) }
}

/// IPv4 public-unicast test. Rejects loopback, private, link-local (169.254/16, which holds the cloud metadata
/// address), shared (100.64/10), unspecified, broadcast, multicast and reserved space.
fn is_public_v4(ip: Ipv4Addr) -> bool {
    let [a, b, _, _] = ip.octets();
    let shared = a == 100 && (64..=127).contains(&b);
    let reserved = a >= 240;
    !(ip.is_loopback()
        || ip.is_private()
        || ip.is_link_local()
        || ip.is_unspecified()
        || ip.is_broadcast()
        || ip.is_multicast()
        || shared
        || reserved)
}

/// IPv6 public-unicast test: rejects loopback, unspecified, multicast, unique-local (`fc00::/7`) and link-local (`fe80::/10`).
fn is_public_v6(ip: Ipv6Addr) -> bool {
    let first = ip.segments()[0];
    let unique_local = (first & 0xfe00) == 0xfc00;
    let link_local = (first & 0xffc0) == 0xfe80;
    !(ip.is_loopback() || ip.is_unspecified() || ip.is_multicast() || unique_local || link_local)
}
