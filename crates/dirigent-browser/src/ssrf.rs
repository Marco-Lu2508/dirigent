//! Host and URL policy (P4 PB3). Decides whether a navigation target may be fetched.
//!
//! The check is a pure function: the caller resolves DNS and passes the addresses in, so the policy never does I/O.

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

use thiserror::Error;
use url::Url;

/// Why a URL was refused by [`check_url`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BlockReason {
    /// The scheme is neither `http` nor `https`.
    Scheme,
    /// The host is not on the allow list (an empty allow list allows no host).
    HostNotAllowed,
    /// One of the resolved addresses lies in a blocked range.
    PrivateAddress(IpAddr),
    /// The caller resolved no addresses for the host.
    NoAddress,
    /// The URL carries a username or a password.
    Userinfo,
}

/// Error returned by [`HostRule::parse`] for a malformed rule.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Error)]
pub enum HostRuleError {
    /// The rule is empty or contains characters a host name cannot contain.
    #[error("host rule is not a valid host name")]
    Invalid,
    /// A `*` appears anywhere other than as a leading `*.` label.
    #[error("wildcard is only allowed as a leading `*.` label")]
    Wildcard,
}

/// One entry of the host allow list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HostRule {
    /// Matches exactly this host name.
    Exact(String),
    /// Matches every proper subdomain of this name, never the name itself.
    Subdomains(String),
}

impl HostRule {
    /// Parses `example.com` (exact) or `*.example.com` (proper subdomains).
    ///
    /// # Errors
    ///
    /// Returns [`HostRuleError::Wildcard`] when `*` appears anywhere but as a leading `*.`,
    /// and [`HostRuleError::Invalid`] for empty or malformed labels.
    pub fn parse(rule: &str) -> Result<Self, HostRuleError> {
        let rule = rule.trim().to_ascii_lowercase();
        let (wildcard, name) = match rule.strip_prefix("*.") {
            Some(rest) => (true, rest.to_owned()),
            None => (false, rule.clone()),
        };
        if name.contains('*') {
            return Err(HostRuleError::Wildcard);
        }
        let labels_ok = !name.is_empty()
            && name.split('.').all(|label| {
                !label.is_empty() && label.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
            });
        if !labels_ok {
            return Err(HostRuleError::Invalid);
        }
        Ok(if wildcard { Self::Subdomains(name) } else { Self::Exact(name) })
    }

    /// Reports whether `host` (any ASCII case) is matched by this rule.
    #[must_use]
    pub fn matches(&self, host: &str) -> bool {
        let host = host.to_ascii_lowercase();
        match self {
            Self::Exact(name) => host == *name,
            Self::Subdomains(name) => host
                .strip_suffix(name.as_str())
                .and_then(|prefix| prefix.strip_suffix('.'))
                .is_some_and(|label| !label.is_empty()),
        }
    }
}

/// The host allow list of a browser session.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct UrlPolicy {
    allow: Vec<HostRule>,
}

impl UrlPolicy {
    /// Builds a policy from the given allow-list rules.
    #[must_use]
    pub fn new(allow: Vec<HostRule>) -> Self {
        Self { allow }
    }

    /// Reports whether any rule of the allow list matches `host`.
    #[must_use]
    pub fn allows(&self, host: &str) -> bool {
        self.allow.iter().any(|rule| rule.matches(host))
    }
}

/// Checks a URL and its resolved addresses against the policy.
///
/// Order: scheme, userinfo, host allow list, presence of addresses, then every resolved address. The host
/// allow list is enforced: a host no rule matches is refused with [`BlockReason::HostNotAllowed`], and an
/// empty allow list therefore allows no page at all. An IP literal host is allowed only when a rule names
/// that literal exactly; it never bypasses the allow list by skipping name matching. An allow-listed host is
/// not exempt from the address check: a name that resolves to a blocked address is refused (rebinding guard).
///
/// # Errors
///
/// Returns the first [`BlockReason`] that applies.
pub fn check_url(url: &Url, policy: &UrlPolicy, resolved: &[IpAddr]) -> Result<(), BlockReason> {
    if !matches!(url.scheme(), "http" | "https") {
        return Err(BlockReason::Scheme);
    }
    if !url.username().is_empty() || url.password().is_some() {
        return Err(BlockReason::Userinfo);
    }
    let host = url.host_str().unwrap_or_default().trim_start_matches('[').trim_end_matches(']');
    if !host_allowed(policy, host) {
        return Err(BlockReason::HostNotAllowed);
    }
    if resolved.is_empty() {
        return Err(BlockReason::NoAddress);
    }
    resolved.iter().find(|ip| is_blocked(**ip)).map_or(Ok(()), |ip| Err(BlockReason::PrivateAddress(*ip)))
}

/// Reports whether `host` is allowed by the policy. An IP literal counts only when a rule names the literal
/// itself (canonical form or as written); a domain name counts when any rule matches it.
fn host_allowed(policy: &UrlPolicy, host: &str) -> bool {
    if let Ok(ip) = host.parse::<IpAddr>() {
        return policy.allows(&ip.to_string()) || policy.allows(host);
    }
    policy.allows(host)
}

/// IPv4 ranges refused by the policy, as (network, prefix length).
const BLOCKED_V4: &[(Ipv4Addr, u32)] = &[
    (Ipv4Addr::UNSPECIFIED, 8),              // unspecified and "this network"
    (Ipv4Addr::new(10, 0, 0, 0), 8),         // RFC 1918
    (Ipv4Addr::new(100, 64, 0, 0), 10),      // CGNAT
    (Ipv4Addr::new(127, 0, 0, 0), 8),        // loopback
    (Ipv4Addr::new(169, 254, 0, 0), 16),     // link-local
    (Ipv4Addr::new(169, 254, 169, 254), 32), // cloud metadata endpoint
    (Ipv4Addr::new(172, 16, 0, 0), 12),      // RFC 1918
    (Ipv4Addr::new(192, 0, 2, 0), 24),       // documentation
    (Ipv4Addr::new(192, 168, 0, 0), 16),     // RFC 1918
    (Ipv4Addr::new(198, 51, 100, 0), 24),    // documentation
    (Ipv4Addr::new(203, 0, 113, 0), 24),     // documentation
];

/// IPv6 ranges refused by the policy, as (network, prefix length).
const BLOCKED_V6: &[(Ipv6Addr, u32)] = &[
    (Ipv6Addr::UNSPECIFIED, 128),                              // unspecified
    (Ipv6Addr::LOCALHOST, 128),                                // loopback
    (Ipv6Addr::new(0xfc00, 0, 0, 0, 0, 0, 0, 0), 7),           // unique-local
    (Ipv6Addr::new(0xfe80, 0, 0, 0, 0, 0, 0, 0), 10),          // link-local
    (Ipv6Addr::new(0xfd00, 0xec2, 0, 0, 0, 0, 0, 0x254), 128), // cloud metadata endpoint
    (Ipv6Addr::new(0x2001, 0xdb8, 0, 0, 0, 0, 0, 0), 32),      // documentation
];

/// NAT64 well-known prefix `64:ff9b::/96`, whose low 32 bits carry an IPv4 address.
const NAT64: (Ipv6Addr, u32) = (Ipv6Addr::new(0x64, 0xff9b, 0, 0, 0, 0, 0, 0), 96);

/// Reports whether `ip` is inside `net/prefix` for IPv4.
fn in_v4(ip: Ipv4Addr, net: Ipv4Addr, prefix: u32) -> bool {
    let mask = u32::MAX.checked_shl(32 - prefix).unwrap_or(0);
    (u32::from(ip) & mask) == (u32::from(net) & mask)
}

/// Reports whether `ip` is inside `net/prefix` for IPv6.
fn in_v6(ip: Ipv6Addr, net: Ipv6Addr, prefix: u32) -> bool {
    let mask = u128::MAX.checked_shl(128 - prefix).unwrap_or(0);
    (u128::from(ip) & mask) == (u128::from(net) & mask)
}

/// Reports whether an address must be refused. IPv4-mapped and IPv4-compatible IPv6 forms are judged by their
/// embedded IPv4 address, and NAT64 addresses by the IPv4 address they embed.
#[must_use]
pub fn is_blocked(ip: IpAddr) -> bool {
    match ip {
        IpAddr::V4(v4) => is_blocked_v4(v4),
        IpAddr::V6(v6) => {
            if let Some(v4) = v6.to_ipv4() {
                return is_blocked_v4(v4);
            }
            if in_v6(v6, NAT64.0, NAT64.1) {
                let o = v6.octets();
                return is_blocked_v4(Ipv4Addr::new(o[12], o[13], o[14], o[15]));
            }
            BLOCKED_V6.iter().any(|(net, prefix)| in_v6(v6, *net, *prefix))
        }
    }
}

/// Reports whether an IPv4 address lies in one of the blocked ranges.
fn is_blocked_v4(ip: Ipv4Addr) -> bool {
    BLOCKED_V4.iter().any(|(net, prefix)| in_v4(ip, *net, *prefix))
}
