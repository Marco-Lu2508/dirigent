//! Acceptance tests 1-7 of TERM1: fixture redaction, field keys, URL userinfo, PEM blocks,
//! exact-value sets, the seeded fuzz-like run and linear-time scanning.

#![allow(clippy::unwrap_used, clippy::expect_used)]

use std::time::Instant;

use dirigent_redact::{SecretSet, redact_field, redact_text};

/// Prefixes of the fixture lines. The committed fixture stores `@<index>@` instead of the prefix, so that no line of the
/// repository looks like a real credential (secret scanners, AGENTS.md); the test puts the prefix back at run time.
const PREFIXES: [&str; 15] = [
    "sk-",
    "sk_live_",
    "ghp_",
    "gho_",
    "ghu_",
    "ghs_",
    "github_pat_",
    "xoxb-",
    "xoxp-",
    "AKIA",
    "AIza",
    "Bearer ",
    "Basic ",
    "https://",
    "eyJ",
];

/// The fixture with every `@<index>@` marker replaced by its prefix.
fn fixture() -> String {
    include_str!("fixtures/secrets.txt")
        .lines()
        .map(|line| {
            let marker = line.strip_prefix('@').and_then(|rest| rest.split_once('@'));
            match marker.and_then(|(index, rest)| Some((index.parse::<usize>().ok()?, rest))) {
                Some((index, rest)) => format!("{}{rest}", PREFIXES[index]),
                None => line.to_owned(),
            }
        })
        .collect::<Vec<_>>()
        .join("\n")
}

/// Sentence that embeds a secret in the middle of prose.
fn embed(secret: &str) -> String {
    format!("the log said {secret} and then continued")
}

/// The part of a fixture line that is the secret itself. URL lines carry their secret in
/// userinfo: the line also contains the scheme and host, which the spec keeps on purpose.
fn secret_body(line: &str) -> &str {
    match line.find("://") {
        Some(start) => {
            let authority = &line[start + 3..];
            let end = authority.find('@').expect("userinfo fixture has @");
            &authority[..end]
        }
        None => line,
    }
}

/// Deterministic xorshift64 generator for the seeded fuzz inputs.
struct XorShift(u64);

impl XorShift {
    fn next_u64(&mut self) -> u64 {
        let mut x = self.0;
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        self.0 = x;
        x
    }
}

#[test]
fn test1_every_fixture_secret_is_redacted() {
    let fixture_text = fixture();
    let lines: Vec<&str> = fixture_text.lines().collect();
    assert_eq!(lines.len(), 50);
    for line in lines {
        let input = embed(line);
        let out = redact_text(&input, &SecretSet::new());
        assert_ne!(out, input, "not redacted: {line}");
        let body = secret_body(line);
        for window in body.as_bytes().windows(12) {
            let window = std::str::from_utf8(window).unwrap();
            assert!(!out.contains(window), "12-byte run of {line} survived: {out}");
        }
    }
}

#[test]
fn test2_sensitive_keys_are_whole_redacted_and_plain_keys_pass() {
    assert_eq!(redact_field("OPENAI_API_KEY", "x"), "[redacted]");
    assert_eq!(redact_field("Authorization", "y"), "[redacted]");
    assert_eq!(redact_field("db_password", "z"), "[redacted]");
    assert_eq!(redact_field("path", "/tmp/a"), "/tmp/a");
}

#[test]
fn test3_url_userinfo_keeps_scheme_and_host() {
    assert_eq!(redact_text("https://user:***@example.com/x", &SecretSet::new()), "https://***@example.com/x");
    let plain = "https://example.com/x";
    assert_eq!(redact_text(plain, &SecretSet::new()), plain);
}

#[test]
fn test4_pem_block_is_one_redaction_and_trailing_text_is_kept() {
    let input = "before\n-----BEGIN RSA PRIVATE KEY-----\nMIIBOgIBAAJBAKj3\nabcDEF123\n-----END RSA PRIVATE KEY-----\nafter text";
    let out = redact_text(input, &SecretSet::new());
    assert_eq!(out, "before\n[redacted]\nafter text");
    assert_eq!(out.matches("[redacted]").count(), 1);
}

#[test]
fn test5_short_exact_values_are_refused_and_long_ones_match() {
    let mut set = SecretSet::new();
    assert_eq!(set.insert("abc"), Err(dirigent_redact::SecretError::TooShort));
    assert!(set.is_empty());
    let value = "zq9-plain-value-18"; // 18 bytes
    assert_eq!(value.len(), 18);
    set.insert(value).unwrap();
    let out = redact_text("env leaked zq9-plain-value-18 here", &set);
    assert_eq!(out, "env leaked [redacted] here");
}

#[test]
fn test6_seeded_inputs_never_panic_and_scale_linearly() {
    let mut rng = XorShift(0x9E37_79B9_7F4A_7C15);
    let set = SecretSet::new();
    for _ in 0..10_000 {
        let len = usize::try_from(rng.next_u64() % 4097).unwrap();
        let input: String =
            (0..len).map(|_| char::from(b' ' + u8::try_from(rng.next_u64() % 95).unwrap())).collect();
        let _ = redact_text(&input, &set);
    }

    let make = |n: usize| -> String {
        (0..n)
            .map(|i| if i % 97 == 0 { 'B' } else { char::from(b'a' + u8::try_from(i % 26).unwrap()) })
            .collect()
    };
    let small = make(16 * 1024);
    let large = make(32 * 1024);
    let time = |input: &str| {
        let start = Instant::now();
        for _ in 0..100 {
            std::hint::black_box(redact_text(std::hint::black_box(input), &set));
        }
        start.elapsed()
    };
    let (t_small, t_large) = (time(&small), time(&large));
    assert!(t_large <= t_small * 3, "2x input took {t_large:?} vs {t_small:?}: not linear");
}

#[test]
fn test7_sk_prefix_fixtures_are_all_redacted() {
    let fixture_text = fixture();
    for line in fixture_text.lines().filter(|l| l.starts_with("sk-")) {
        let input = embed(line);
        let out = redact_text(&input, &SecretSet::new());
        assert!(!out.contains(&line[..12]), "sk- fixture survived: {line}");
    }
}
