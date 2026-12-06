//! URL rules of the forge clients (D4): scheme, host, port and path checks, and address blocking.
//!
//! [`validate`] performs no request. It parses the base URL, checks the scheme, resolves the host once through the
//! caller's [`Resolver`] and rejects every address outside the public ranges. The first resolved address is returned
//! so that the client can pin it (anti DNS rebinding).

use std::io;
use std::net::{IpAddr, Ipv4Addr, Ipv6Addr, SocketAddr};

use url::{Host, Url};

use crate::error::ForgeError;

/// Operator policy for base URLs. The default is the strict setting.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UrlPolicy {
    /// Host names whose addresses may be private (exact match, case-insensitive). Set by the operator per forge.
    pub allow_private_hosts: Vec<String>,
    /// Allows `http` for loopback hosts only (a local test instance).
    pub allow_insecure_loopback: bool,
}

/// Resolves a host name to its addresses. Synchronous: the server calls it inside `spawn_blocking`.
pub trait Resolver {
    /// Returns every address of `host`.
    ///
    /// # Errors
    /// Returns the I/O error of the lookup when the name cannot be resolved.
    fn resolve(&self, host: &str, port: u16) -> Result<Vec<IpAddr>, io::Error>;
}

/// A base URL that passed every rule.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Resolved {
    /// The normalised URL: the path ends with `/`, no userinfo, query or fragment.
    pub url: Url,
    /// The first resolved address with the port. The client pins this address.
    pub addr: SocketAddr,
}

/// Checks a base URL input against the rules of D4 and resolves its host once.
///
/// # Errors
/// [`ForgeError::Malformed`] for an unparsable URL, userinfo, query, fragment or a `..` path segment;
/// [`ForgeError::InsecureScheme`] for any scheme other than `https`, or `http` without the loopback exception;
/// [`ForgeError::Transport`] when the host does not resolve to any address;
/// [`ForgeError::BlockedAddress`] when an address is outside the public ranges and the host is not allowed.
pub fn validate(input: &str, policy: &UrlPolicy, resolver: &dyn Resolver) -> Result<Resolved, ForgeError> {
    reject_raw_parts(input)?;
    let mut url = Url::parse(input).map_err(|_| ForgeError::Malformed { field: "url" })?;
    if url.username() != "" || url.password().is_some() || url.query().is_some() || url.fragment().is_some() {
        return Err(ForgeError::Malformed { field: "url" });
    }
    let http = match url.scheme() {
        "https" => false,
        "http" => true,
        _ => return Err(ForgeError::InsecureScheme),
    };
    let host = url.host().ok_or(ForgeError::Malformed { field: "url" })?.to_owned();
    if http && !(policy.allow_insecure_loopback && is_loopback_host(&host)) {
        return Err(ForgeError::InsecureScheme);
    }
    let port = url.port_or_known_default().ok_or(ForgeError::Malformed { field: "url" })?;
    let allowed = policy.allow_private_hosts.iter().any(|h| h.eq_ignore_ascii_case(&host_name(&host)));
    let addrs = match &host {
        Host::Ipv4(a) => vec![IpAddr::V4(*a)],
        Host::Ipv6(a) => vec![IpAddr::V6(*a)],
        Host::Domain(d) => resolver.resolve(d, port).map_err(|_| ForgeError::Transport)?,
    };
    let first = *addrs.first().ok_or(ForgeError::Transport)?;
    if !allowed {
        // The loopback exception (http only) admits loopback addresses and nothing else.
        for ip in &addrs {
            let ok = if http { is_loopback_ip(*ip) } else { !is_blocked(*ip) };
            if !ok {
                return Err(ForgeError::BlockedAddress);
            }
        }
    }
    if !url.path().ends_with('/') {
        let normalised = format!("{}/", url.path());
        url.set_path(&normalised);
    }
    Ok(Resolved { url, addr: SocketAddr::new(first, port) })
}

/// Rejects userinfo and `..` segments in the raw input. The URL parser normalises both away, so they must be seen
/// before parsing. Backslashes count as separators for special schemes, as in the WHATWG rules.
fn reject_raw_parts(input: &str) -> Result<(), ForgeError> {
    let malformed = ForgeError::Malformed { field: "url" };
    let Some((_, rest)) = input.split_once("://") else {
        return Ok(());
    };
    let auth_end = rest.find(['/', '\\', '?', '#']).unwrap_or(rest.len());
    if rest[..auth_end].contains('@') {
        return Err(malformed);
    }
    let path = rest[auth_end..].split(['?', '#']).next().unwrap_or("");
    if path.split(['/', '\\']).any(is_dot_dot) {
        return Err(malformed);
    }
    Ok(())
}

/// True for `..` and its percent-encoded spellings.
fn is_dot_dot(segment: &str) -> bool {
    matches!(segment.to_ascii_lowercase().as_str(), ".." | ".%2e" | "%2e." | "%2e%2e")
}

/// The host as a string for the allow list, without IPv6 brackets.
fn host_name(host: &Host<String>) -> String {
    match host {
        Host::Domain(d) => d.clone(),
        Host::Ipv4(a) => a.to_string(),
        Host::Ipv6(a) => a.to_string(),
    }
}

/// True for a loopback literal or the name `localhost` (a trailing dot is ignored).
fn is_loopback_host(host: &Host<String>) -> bool {
    match host {
        Host::Domain(d) => d.trim_end_matches('.').eq_ignore_ascii_case("localhost"),
        Host::Ipv4(a) => a.is_loopback(),
        Host::Ipv6(a) => is_loopback_ip(IpAddr::V6(*a)),
    }
}

/// True for an IPv4 or IPv6 loopback address, including IPv4-mapped loopback.
fn is_loopback_ip(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(a) => a.is_loopback(),
        IpAddr::V6(a) => a.is_loopback() || a.to_ipv4_mapped().is_some_and(|v4| v4.is_loopback()),
    }
}

/// True when the address is outside the public ranges. IPv4-mapped and IPv4-compatible IPv6 are checked as IPv4.
fn is_blocked(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => is_blocked_v4(v4),
        IpAddr::V6(v6) => match embedded_v4(v6) {
            Some(v4) => is_blocked_v4(v4),
            None => is_blocked_v6(v6),
        },
    }
}

/// The IPv4 address embedded in an IPv4-mapped (`::ffff:a.b.c.d`) or IPv4-compatible (`::a.b.c.d`) IPv6 address.
fn embedded_v4(v6: Ipv6Addr) -> Option<Ipv4Addr> {
    if let Some(v4) = v6.to_ipv4_mapped() {
        return Some(v4);
    }
    let octets = v6.octets();
    if octets[..12].iter().all(|&x| x == 0) {
        return Some(Ipv4Addr::new(octets[12], octets[13], octets[14], octets[15]));
    }
    None
}

/// Blocked IPv4 ranges: loopback, "this network" (0/8), RFC 1918, CGNAT, link-local, the IETF and documentation
/// ranges, benchmarking, multicast, and reserved space (240/4, which includes broadcast).
fn is_blocked_v4(a: Ipv4Addr) -> bool {
    let o = a.octets();
    a.is_loopback()
        || a.is_private()
        || a.is_link_local()
        || a.is_multicast()
        || o[0] == 0
        || o[0] >= 240
        || (o[0] == 100 && (o[1] & 0xc0) == 64)
        || (o[0] == 192 && o[1] == 0 && o[2] == 0)
        || (o[0] == 192 && o[1] == 0 && o[2] == 2)
        || (o[0] == 198 && (o[1] & 0xfe) == 18)
        || (o[0] == 198 && o[1] == 51 && o[2] == 100)
        || (o[0] == 203 && o[1] == 0 && o[2] == 113)
}

/// Blocked IPv6 ranges: `::1`, `::`, `fc00::/7`, `fe80::/10`, `ff00::/8`, `2001:db8::/32`.
fn is_blocked_v6(a: Ipv6Addr) -> bool {
    let s = a.segments();
    a.is_loopback()
        || a.is_unspecified()
        || (s[0] & 0xfe00) == 0xfc00
        || (s[0] & 0xffc0) == 0xfe80
        || (s[0] & 0xff00) == 0xff00
        || (s[0] == 0x2001 && s[1] == 0x0db8)
}
