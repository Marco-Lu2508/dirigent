#![allow(clippy::expect_used, clippy::unwrap_used)]

//! Acceptance tests of the base URL validator (PI2, rules D4): scheme, userinfo, path, and address classes.
//! Every test uses a fake resolver. No test performs a network request.

use std::collections::HashMap;
use std::io;
use std::net::IpAddr;

use dirigent_forge::ForgeError;
use dirigent_forge::base_url::{Resolver, UrlPolicy, validate};

/// Resolver backed by a fixed table. Unknown names fail, as a real lookup would.
#[derive(Default)]
struct Fake(HashMap<String, Vec<IpAddr>>);

impl Fake {
    fn with(host: &str, addrs: &[&str]) -> Self {
        let mut map = HashMap::new();
        map.insert(host.to_owned(), addrs.iter().map(|a| a.parse().expect("ip literal")).collect());
        Self(map)
    }
}

impl Resolver for Fake {
    fn resolve(&self, host: &str, _port: u16) -> Result<Vec<IpAddr>, io::Error> {
        self.0.get(host).cloned().ok_or_else(|| io::Error::from(io::ErrorKind::NotFound))
    }
}

fn strict() -> UrlPolicy {
    UrlPolicy::default()
}

fn public_host() -> Fake {
    Fake::with("gitea.example.org", &["93.184.216.34"])
}

/// Test 1: a public host name gives Ok, with the default https port pinned.
#[test]
fn public_https_host_is_accepted() {
    let r = validate("https://gitea.example.org/", &strict(), &public_host()).expect("ok");
    assert_eq!(r.addr.port(), 443);
    assert_eq!(r.addr.ip().to_string(), "93.184.216.34");
    assert_eq!(r.url.as_str(), "https://gitea.example.org/");
}

/// Test 2: each blocked class of rule 2, one IPv4 and one IPv6 example, with a public host name.
/// Note: the spec's test 1 uses 203.0.113.7 as a public address, but rule 2 blocks 203.0.113.0/24. The rule wins.
#[test]
fn every_blocked_class_is_rejected() {
    let cases: &[(&str, &str)] = &[
        ("127.0.0.1", "::1"),
        ("0.0.0.0", "::"),
        ("10.1.2.3", "fc00::1"),
        ("100.64.0.1", "fd00::1"),
        ("169.254.1.1", "fe80::1"),
        ("192.0.0.8", "2001:db8::1"),
        ("192.0.2.1", "ff02::1"),
        ("198.18.0.1", "ff00::1"),
        ("198.51.100.1", "2001:db8:0:1::1"),
        ("203.0.113.7", "2001:db8::2"),
        ("224.0.0.1", "ff05::2"),
        ("255.255.255.255", "fdff::1"),
        ("172.16.0.1", "fe80::2"),
        ("192.168.1.1", "::"),
    ];
    for (v4, v6) in cases {
        for ip in [*v4, *v6] {
            let fake = Fake::with("gitea.example.org", &[ip]);
            let err = validate("https://gitea.example.org/", &strict(), &fake).expect_err(ip);
            assert_eq!(err, ForgeError::BlockedAddress, "address {ip} must be blocked");
        }
    }
}

/// Test 3: loopback or metadata among the resolved addresses blocks; so does a mix of public and private.
#[test]
fn every_resolved_address_must_be_public() {
    let loopback = Fake::with("gitea.example.org", &["127.0.0.1"]);
    assert_eq!(validate("https://gitea.example.org/", &strict(), &loopback), Err(ForgeError::BlockedAddress));
    let metadata = Fake::with("gitea.example.org", &["169.254.169.254"]);
    assert_eq!(validate("https://gitea.example.org/", &strict(), &metadata), Err(ForgeError::BlockedAddress));
    let mixed = Fake::with("gitea.example.org", &["93.184.216.34", "10.0.0.5"]);
    assert_eq!(validate("https://gitea.example.org/", &strict(), &mixed), Err(ForgeError::BlockedAddress));
}

/// Test 4: the allow list admits a private host, case-insensitively, and does not extend to a longer name.
#[test]
fn allow_list_is_an_exact_host_match() {
    let policy = UrlPolicy { allow_private_hosts: vec!["gitea.lan".into()], allow_insecure_loopback: false };
    let fake = Fake::with("gitea.lan", &["10.1.2.3"]);
    let ok = validate("https://gitea.lan/", &policy, &fake).expect("allowed");
    assert_eq!(ok.addr.ip().to_string(), "10.1.2.3");
    let mixed_case = validate("https://GITEA.Lan/", &policy, &fake).expect("case-insensitive");
    assert_eq!(mixed_case.url.host_str(), Some("gitea.lan"));

    let upper_entry =
        UrlPolicy { allow_private_hosts: vec!["GITEA.LAN".into()], allow_insecure_loopback: false };
    validate("https://gitea.lan/", &upper_entry, &fake).expect("entry case-insensitive");

    let evil = Fake::with("gitea.lan.evil.example", &["10.1.2.3"]);
    assert_eq!(validate("https://gitea.lan.evil.example/", &policy, &evil), Err(ForgeError::BlockedAddress));
}

/// Test 5: http is accepted only for loopback with the flag set; http to a public host is never accepted.
#[test]
fn http_only_for_loopback_with_the_flag() {
    let fake = Fake::default();
    assert_eq!(validate("http://127.0.0.1:3000/", &strict(), &fake), Err(ForgeError::InsecureScheme));
    let flag = UrlPolicy { allow_private_hosts: vec![], allow_insecure_loopback: true };
    let ok = validate("http://127.0.0.1:3000/", &flag, &fake).expect("loopback with flag");
    assert_eq!(ok.addr.port(), 3000);

    let localhost = Fake::with("localhost", &["127.0.0.1"]);
    validate("http://localhost:3000/", &flag, &localhost).expect("localhost with flag");

    let public = public_host();
    assert_eq!(validate("http://gitea.example.org/", &flag, &public), Err(ForgeError::InsecureScheme));
}

/// Test 6: userinfo, query and fragment are malformed; other schemes are insecure.
#[test]
fn userinfo_query_fragment_and_schemes_are_rejected() {
    let fake = public_host();
    let policy = strict();
    for input in [
        "https://user:pw@gitea.example.org/",
        "https://gitea.example.org/?x=1",
        "https://gitea.example.org/#f",
    ] {
        assert_eq!(
            validate(input, &policy, &fake),
            Err(ForgeError::Malformed { field: "url" }),
            "input {input}"
        );
    }
    for input in ["ftp://gitea.example.org/", "file:///etc"] {
        assert_eq!(validate(input, &policy, &fake), Err(ForgeError::InsecureScheme), "input {input}");
    }
}

/// Test 7: `..` segments are malformed; a sub-path is kept and gets a trailing slash.
#[test]
fn path_rules() {
    let fake = public_host();
    assert_eq!(
        validate("https://gitea.example.org/a/../b", &strict(), &fake),
        Err(ForgeError::Malformed { field: "url" })
    );
    assert_eq!(
        validate("https://gitea.example.org/a/%2e%2e/b", &strict(), &fake),
        Err(ForgeError::Malformed { field: "url" })
    );
    let sub = validate("https://gitea.example.org/gitea", &strict(), &fake).expect("sub-path");
    assert_eq!(sub.url.path(), "/gitea/");
    let slash = validate("https://gitea.example.org/gitea/", &strict(), &fake).expect("sub-path slash");
    assert_eq!(slash.url.path(), "/gitea/");
}

/// Test 8: seeded random strings and the empty string never panic. Every outcome is Ok or Err.
#[test]
fn random_inputs_never_panic() {
    let fake = Fake::default();
    let policy = strict();
    assert!(validate("", &policy, &fake).is_err());

    // splitmix64, fixed seed: reproducible without a rand dependency.
    let mut state: u64 = 0x5eed_1234_abcd_0001;
    let alphabet: Vec<char> = "https://ftp:@[]:/\\?#.%0123456789abcdefABCDEF-_ :".chars().collect();
    for _ in 0..500 {
        state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = state;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^= z >> 31;
        let len = (z % 40) as usize;
        let mut s = String::new();
        for _ in 0..len {
            state = state.wrapping_add(0x9e37_79b9_7f4a_7c15);
            let mut w = state;
            w = (w ^ (w >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
            w ^= w >> 31;
            let idx = usize::try_from(w % alphabet.len() as u64).expect("index fits usize");
            s.push(alphabet[idx]);
        }
        let _ = validate(&s, &policy, &fake);
        let _ = validate(&format!("https://{s}"), &policy, &fake);
    }
}
