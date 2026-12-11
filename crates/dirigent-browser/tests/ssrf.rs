//! Acceptance tests of the SSRF and URL policy (P4 PB3).

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::net::{IpAddr, Ipv4Addr, Ipv6Addr};

use dirigent_browser::ssrf::{BlockReason, HostRule, HostRuleError, UrlPolicy, check_url};
use url::Url;

fn url(s: &str) -> Url {
    Url::parse(s).unwrap()
}

fn v4(a: u8, b: u8, c: u8, d: u8) -> IpAddr {
    IpAddr::V4(Ipv4Addr::new(a, b, c, d))
}

fn v6(s: &str) -> IpAddr {
    IpAddr::V6(s.parse::<Ipv6Addr>().unwrap())
}

fn open_policy() -> UrlPolicy {
    UrlPolicy::new(vec![HostRule::parse("example.com").expect("rule")])
}

fn public() -> IpAddr {
    v4(93, 184, 216, 34)
}

/// Test 1: every blocked range refuses an address from it and passes the address just outside it.
#[test]
fn t1_each_blocked_range_blocks_inside_and_passes_outside() {
    let p = open_policy();
    let u = url("https://example.com/");
    // (inside, just outside) pairs for each range in the spec.
    let cases: &[(IpAddr, IpAddr)] = &[
        // IPv4 loopback 127.0.0.0/8
        (v4(127, 0, 0, 1), v4(128, 0, 0, 0)),
        // unspecified 0.0.0.0/8 (last address of the block is 0.255.255.255)
        (v4(0, 0, 0, 0), v4(1, 0, 0, 0)),
        // link-local 169.254.0.0/16
        (v4(169, 254, 1, 1), v4(169, 255, 0, 0)),
        // RFC 1918 10.0.0.0/8
        (v4(10, 0, 0, 5), v4(11, 0, 0, 0)),
        // RFC 1918 172.16.0.0/12
        (v4(172, 16, 0, 1), v4(172, 32, 0, 0)),
        // RFC 1918 192.168.0.0/16
        (v4(192, 168, 1, 1), v4(192, 169, 0, 0)),
        // CGNAT 100.64.0.0/10
        (v4(100, 64, 0, 1), v4(100, 128, 0, 0)),
        // documentation 192.0.2.0/24
        (v4(192, 0, 2, 7), v4(192, 0, 3, 0)),
        // documentation 198.51.100.0/24
        (v4(198, 51, 100, 7), v4(198, 51, 101, 0)),
        // documentation 203.0.113.0/24
        (v4(203, 0, 113, 7), v4(203, 0, 114, 0)),
        // IPv6 loopback ::1
        (v6("::1"), v6("2606:4700::1111")),
        // IPv6 unspecified ::
        (v6("::"), v6("2606:4700::1111")),
        // unique-local fc00::/7
        (v6("fc00::1"), v6("fe00::1")),
        // unique-local fd00::/8 inside fc00::/7
        (v6("fd12:3456::1"), v6("fe00::1")),
        // link-local fe80::/10
        (v6("fe80::1"), v6("fec0::1")),
        // metadata fd00:ec2::254
        (v6("fd00:ec2::254"), v6("2606:4700::1111")),
        // documentation 2001:db8::/32
        (v6("2001:db8::1"), v6("2001:db9::1")),
    ];
    for (inside, outside) in cases {
        assert!(
            matches!(check_url(&u, &p, &[*inside]), Err(BlockReason::PrivateAddress(ip)) if ip == *inside),
            "{inside} must be blocked"
        );
        assert_eq!(check_url(&u, &p, &[*outside]), Ok(()), "{outside} must pass");
    }
    assert_eq!(check_url(&u, &p, &[public()]), Ok(()));
}

/// Test 1 (metadata): the cloud metadata endpoints are refused on their own.
#[test]
fn t1_metadata_endpoints_are_blocked() {
    let p = open_policy();
    let u = url("https://example.com/");
    assert_eq!(
        check_url(&u, &p, &[v4(169, 254, 169, 254)]),
        Err(BlockReason::PrivateAddress(v4(169, 254, 169, 254)))
    );
    assert_eq!(
        check_url(&u, &p, &[v6("fd00:ec2::254")]),
        Err(BlockReason::PrivateAddress(v6("fd00:ec2::254")))
    );
}

/// Test 1 (mapped forms): IPv4-mapped and IPv4-compatible IPv6 forms are judged by their IPv4 address.
#[test]
fn t1_ipv4_mapped_forms_follow_their_ipv4_address() {
    let p = open_policy();
    let u = url("https://example.com/");
    for blocked in [
        "::ffff:127.0.0.1",
        "::ffff:169.254.169.254",
        "::ffff:10.1.2.3",
        "::ffff:192.168.0.1",
        "::ffff:100.64.0.1",
        "::127.0.0.1",
        "64:ff9b::a9fe:a9fe",
    ] {
        let ip = v6(blocked);
        assert!(
            matches!(check_url(&u, &p, &[ip]), Err(BlockReason::PrivateAddress(_))),
            "{blocked} must be blocked"
        );
    }
    for passing in ["::ffff:93.184.216.34", "::ffff:8.8.8.8"] {
        assert_eq!(check_url(&u, &p, &[v6(passing)]), Ok(()), "{passing} must pass");
    }
}

/// Test 2: userinfo, file and ftp are refused with their own reasons.
#[test]
fn t2_userinfo_and_schemes() {
    let p = open_policy();
    let addrs = [public()];
    assert_eq!(check_url(&url("http://user:pw@example.com"), &p, &addrs), Err(BlockReason::Userinfo));
    assert_eq!(check_url(&url("https://user@example.com"), &p, &addrs), Err(BlockReason::Userinfo));
    assert_eq!(check_url(&url("file:///etc/passwd"), &p, &addrs), Err(BlockReason::Scheme));
    assert_eq!(check_url(&url("ftp://example.com/x"), &p, &addrs), Err(BlockReason::Scheme));
    assert_eq!(check_url(&url("http://example.com/"), &p, &addrs), Ok(()));
}

/// Test 3: wildcard rules match proper subdomains only; a wildcard elsewhere is an error.
#[test]
fn t3_host_rule_wildcards() {
    let rule = HostRule::parse("*.example.com").unwrap();
    assert!(rule.matches("a.example.com"));
    assert!(rule.matches("A.Example.COM"));
    assert!(rule.matches("x.y.example.com"));
    assert!(!rule.matches("example.com"));
    assert!(!rule.matches("evilexample.com"));
    assert!(!rule.matches("a.example.com.evil.net"));
    assert_eq!(HostRule::parse("a.*.com"), Err(HostRuleError::Wildcard));
    assert_eq!(HostRule::parse("*.*.com"), Err(HostRuleError::Wildcard));
    assert_eq!(HostRule::parse("example.*"), Err(HostRuleError::Wildcard));
}

/// Test 3 (exact rules and malformed names).
#[test]
fn t3_exact_rules_and_invalid_names() {
    let rule = HostRule::parse("example.com").unwrap();
    assert!(rule.matches("example.com"));
    assert!(!rule.matches("a.example.com"));
    assert_eq!(HostRule::parse(""), Err(HostRuleError::Invalid));
    assert_eq!(HostRule::parse("*."), Err(HostRuleError::Invalid));
    assert_eq!(HostRule::parse("exa mple.com"), Err(HostRuleError::Invalid));
    assert_eq!(HostRule::parse("a..b"), Err(HostRuleError::Invalid));
    let policy = UrlPolicy::new(vec![rule]);
    assert!(policy.allows("example.com"));
    assert!(!policy.allows("other.com"));
}

/// Test 4: an allow-listed name resolving to a private address is still blocked; a public one passes.
#[test]
fn t4_allow_listed_name_rebinding_guard() {
    let p = UrlPolicy::new(vec![HostRule::parse("example.com").unwrap()]);
    let u = url("https://example.com/");
    assert!(p.allows("example.com"));
    assert_eq!(check_url(&u, &p, &[v4(10, 0, 0, 5)]), Err(BlockReason::PrivateAddress(v4(10, 0, 0, 5))));
    assert_eq!(check_url(&u, &p, &[v4(93, 184, 216, 34)]), Ok(()));
}

/// Test 4 (mixed answers): one blocked address among public ones refuses the URL.
#[test]
fn t4_any_blocked_address_refuses() {
    let p = UrlPolicy::new(vec![HostRule::parse("example.com").unwrap()]);
    let u = url("https://example.com/");
    let mixed = [v4(93, 184, 216, 34), v4(127, 0, 0, 1)];
    assert_eq!(check_url(&u, &p, &mixed), Err(BlockReason::PrivateAddress(v4(127, 0, 0, 1))));
}

/// Test 5: no resolved addresses returns `NoAddress`.
#[test]
fn t5_empty_resolution_is_no_address() {
    let p = open_policy();
    assert_eq!(check_url(&url("https://example.com/"), &p, &[]), Err(BlockReason::NoAddress));
}

/// Structural checks run before the address check.
#[test]
fn order_scheme_and_userinfo_before_addresses() {
    let p = open_policy();
    assert_eq!(check_url(&url("file:///x"), &p, &[]), Err(BlockReason::Scheme));
    assert_eq!(check_url(&url("https://u:***@example.com"), &p, &[]), Err(BlockReason::Userinfo));
}

/// Test 6: the allow list is enforced — an empty list allows no host, and a host no rule matches is refused
/// even when it resolves to a public address.
#[test]
fn t6_allow_list_is_enforced() {
    let empty = UrlPolicy::default();
    assert_eq!(
        check_url(&url("https://example.com/"), &empty, &[public()]),
        Err(BlockReason::HostNotAllowed)
    );
    let p = open_policy();
    assert_eq!(
        check_url(&url("https://other.example.net/"), &p, &[public()]),
        Err(BlockReason::HostNotAllowed)
    );
    assert_eq!(check_url(&url("https://example.com/"), &p, &[public()]), Ok(()));
    let wild = UrlPolicy::new(vec![HostRule::parse("*.example.com").unwrap()]);
    assert_eq!(check_url(&url("https://a.example.com/"), &wild, &[public()]), Ok(()));
    assert_eq!(check_url(&url("https://example.com/"), &wild, &[public()]), Err(BlockReason::HostNotAllowed));
}

/// Test 6 (IP literals): a public IP literal is refused unless a rule names that literal exactly, and a
/// listed private literal is still refused by the address check.
#[test]
fn t6_ip_literal_needs_an_exact_rule() {
    let u = url("http://93.184.216.34/");
    assert_eq!(check_url(&u, &UrlPolicy::default(), &[public()]), Err(BlockReason::HostNotAllowed));
    assert_eq!(check_url(&u, &open_policy(), &[public()]), Err(BlockReason::HostNotAllowed));
    let listed = UrlPolicy::new(vec![HostRule::parse("93.184.216.34").unwrap()]);
    assert_eq!(check_url(&u, &listed, &[public()]), Ok(()));
    let private_listed = UrlPolicy::new(vec![HostRule::parse("10.0.0.5").unwrap()]);
    assert_eq!(
        check_url(&url("http://10.0.0.5/"), &private_listed, &[v4(10, 0, 0, 5)]),
        Err(BlockReason::PrivateAddress(v4(10, 0, 0, 5)))
    );
    let v6_literal = url("http://[2606:4700::1111]/");
    assert_eq!(
        check_url(&v6_literal, &open_policy(), &[v6("2606:4700::1111")]),
        Err(BlockReason::HostNotAllowed)
    );
}
