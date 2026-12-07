//! PFL8 acceptance tests: the custom CSS sanitiser (P5 look, D10). The sanitiser is included by path, as the PFL6 tests
//! include the theme modules: it is pure and runs natively.
#![allow(dead_code)]
#![allow(clippy::expect_used, clippy::unwrap_used)]

#[path = "../src/theme/sanitise.rs"]
mod sanitise;
#[path = "../src/theme/sanitise_grammar.rs"]
mod sanitise_grammar;

use sanitise::{SanitiseError, sanitise};

/// Acceptance 1: a plain rule is kept, written under the scope class.
#[test]
fn custom_css_plain_rule_is_kept() {
    let out = sanitise("body { color: red }").expect("accepted");
    assert_eq!(out, ".dirigent-custom body {\n  color: red;\n}\n");
}

/// Acceptance 2: `@import` is rejected with `Import`.
#[test]
fn custom_css_import_is_rejected() {
    assert_eq!(sanitise("@import url(https://evil.example/x.css);"), Err(SanitiseError::Import));
}

/// Acceptance 3: a `url(` to another host is rejected.
#[test]
fn custom_css_external_url_is_rejected() {
    assert!(sanitise("body{background:url(https://evil.example/a.png)}").is_err());
}

/// Acceptance 6 (deliberate break target): `</style` in the input is refused.
#[test]
fn custom_css_style_close_is_rejected() {
    assert_eq!(sanitise("</style><script>alert(1)</script>"), Err(SanitiseError::StyleClose));
}

/// Hostile table: every payload must be refused or produce output free of the forbidden tokens.
#[test]
fn hostile_table_never_passes_forbidden_tokens() {
    let payloads: Vec<String> = vec![
        "@import 'x';".into(),
        "@IMPORT url(x);".into(),
        "@import\n url(x);".into(),
        "body{background:url(x)}".into(),
        "body{background:URL(x)}".into(),
        "body{background:url (x)}".into(),
        "body{background:u\\72l(x)}".into(),
        "body{background:\\75rl(x)}".into(),
        "body{background:url\\(x)}".into(),
        "body{color:expression(alert(1))}".into(),
        "body{color:Expression(1)}".into(),
        "body{width:expression(document.body.offsetWidth)}".into(),
        "body{behavior:url(x.htc)}".into(),
        "body{BEHAVIOR:url(x)}".into(),
        "body{-moz-binding:url(x)}".into(),
        "body{-MOZ-BINDING:url(x)}".into(),
        "@font-face{font-family:x;src:url(x)}".into(),
        "@media print{body{color:red}}".into(),
        "@namespace svg url(http://www.w3.org/2000/svg);".into(),
        "@charset \"utf-8\";".into(),
        "body{color:red}/*x*/".into(),
        "/*</style>*/body{color:red}".into(),
        "body{color:red}<!-- x -->".into(),
        "body{color:red}-->".into(),
        "</style><script>x</script>".into(),
        "</STYLE>".into(),
        "</ style>".into(),
        "body{color:red}}".into(),
        "{color:red}".into(),
        "body{color:red".into(),
        "body{{color:red}}".into(),
        "body{color:red};}}{{".into(),
        "body{--x:url(a)}".into(),
        "body{--x:red}".into(),
        "body{color:var(--x)}".into(),
        "body{color:red;background:url(x)}".into(),
        "a[href^=\"https://evil\"]{color:red}".into(),
        "a[href]{background:url(x)}".into(),
        "[style]{color:red}".into(),
        "input[value=x]{color:red}".into(),
        "body:hover{color:red}".into(),
        "body::before{content:\"x\"}".into(),
        "#id{color:red}".into(),
        "*{color:red}".into(),
        "body,html{color:red}".into(),
        "body>p{color:red}".into(),
        "body{color:red\u{0000}}".into(),
        "body{color:\u{202e}red}".into(),
        "body{color:red}\u{feff}".into(),
        "body{color:ｒｅｄ}".into(),
        "body{colоr:red}".into(),
        "body{color:rgb(0,0,0)url(x)}".into(),
        "body{color:#ff0000url(x)}".into(),
        "body{color:red\\}".into(),
        "body{color:\"red\"}".into(),
        "body{color:'red'}".into(),
        "body{color:red;content:x}".into(),
        "body{font-family:x}".into(),
        "body{position:fixed}".into(),
        "body{display:none}".into(),
        "body{filter:url(#x)}".into(),
        "body{background-image:url(x)}".into(),
        "body{list-style:url(x)}".into(),
        "body{cursor:url(x),auto}".into(),
        "body{src:url(x)}".into(),
        "body{color:red}@import url(x)".into(),
        "body{color:red}\u{7}".into(),
        "body{color:red}\u{1b}[31m".into(),
        "body{color:ré}".into(),
        "body{color:red\r\n}".into(),
        "body{color: red; x}".into(),
        "body{color:red;:red}".into(),
        "body{:red}".into(),
        "body{color}".into(),
    ];
    assert!(payloads.len() >= 60, "the table must hold at least 60 payloads");
    for payload in &payloads {
        match sanitise(payload) {
            Err(_) => {}
            Ok(out) => assert_forbidden_free(payload, &out),
        }
    }
}

/// Fails when `out` holds any forbidden token.
fn assert_forbidden_free(payload: &str, out: &str) {
    let lower = out.to_ascii_lowercase();
    let squashed: String = lower.chars().filter(|c| !c.is_ascii_whitespace()).collect();
    for forbidden in
        ["url(", "@", "expression", "behavior", "-moz-binding", "</style", "\\", "/*", "var(", "--", "import"]
    {
        assert!(!squashed.contains(forbidden), "payload {payload:?} leaked {forbidden:?} in {out:?}");
    }
}

/// Unicode escapes, case tricks and nested at-rules are refused with a named construct, not written out.
#[test]
fn unicode_escapes_and_nested_at_rules_are_refused() {
    assert_eq!(sanitise("body{color:red}\\75 rl(x)"), Err(SanitiseError::Escape));
    // An `@import` nested inside another at-rule is reported as the import: the more specific refusal wins.
    assert_eq!(sanitise("@media screen{@import url(x)}"), Err(SanitiseError::Import));
    assert_eq!(sanitise("@media screen{body{color:red}}"), Err(SanitiseError::AtRule));
    assert!(sanitise("@supports (display:grid){body{color:red}}").is_err());
}

/// Attribute selectors that could exfiltrate through `url` are refused as selectors.
#[test]
fn attribute_selectors_are_refused() {
    assert_eq!(sanitise("a[href^=\"https://evil.example\"]{color:red}"), Err(SanitiseError::Selector));
    assert_eq!(sanitise("input[value=x]{color:red}"), Err(SanitiseError::Selector));
}

/// Values outside the grammar are refused: no URL, no string, no custom property.
#[test]
fn values_outside_the_grammar_are_refused() {
    assert_eq!(sanitise("body{color:var(--x)}"), Err(SanitiseError::Value));
    assert_eq!(sanitise("body{color:\"red\"}"), Err(SanitiseError::Value));
    assert_eq!(sanitise("body{--x:red}"), Err(SanitiseError::Property));
    assert_eq!(sanitise("body{position:fixed}"), Err(SanitiseError::Property));
}

/// Deterministic fuzz-like loop: mutated inputs never yield a forbidden token in the output and never panic.
#[test]
fn mutated_inputs_never_yield_a_forbidden_token() {
    let seeds =
        ["body{color:red}", "p.note > span{font-size:12px;margin:0 4px}", "h1{color:#abc;text-align:start}"];
    let pieces: [&str; 14] = [
        "url(",
        "@import",
        "expression(",
        "behavior:",
        "-moz-binding",
        "</style",
        "\\",
        "/*",
        "*/",
        "{",
        "}",
        ";",
        "[",
        "]",
    ];
    // SplitMix64, fixed seed: the same inputs on every run.
    let mut state: u64 = 0x5EED_CAFE_F00D_0008;
    let mut next = move || {
        state = state.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = state;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    };
    for round in 0..2000 {
        let seed = seeds[round % seeds.len()];
        let mut input = seed.to_owned();
        for _ in 0..=(next() % 4) {
            let at = usize::try_from(next() % (input.len() as u64 + 1)).unwrap_or(0);
            let piece = pieces[usize::try_from(next() % pieces.len() as u64).unwrap_or(0)];
            if input.is_char_boundary(at) {
                input.insert_str(at, piece);
            }
        }
        if let Ok(out) = sanitise(&input) {
            assert_forbidden_free(&input, &out);
        }
    }
}
