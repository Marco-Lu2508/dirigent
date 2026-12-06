//! Tests of the list-price table (PI22, D12): loading, integer cost arithmetic, unpriced models, cache rates and
//! the no-network rule.

use std::path::PathBuf;

use dirigent_history::prices::{self, ModelRates, PriceError};
use dirigent_types::TokenUsage;

fn committed_file() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../../data/prices/list-prices-2026-12-05.toml")
}

fn usage(input: u64, output: u64, cache_read: u64, cache_write: u64) -> TokenUsage {
    TokenUsage {
        input_tokens: input,
        output_tokens: output,
        cache_read_tokens: cache_read,
        cache_write_tokens: cache_write,
    }
}

fn flat_rates(input_per_mtok: i64) -> ModelRates {
    ModelRates {
        display_name: "test".to_owned(),
        source_url: "https://example.invalid/prices".to_owned(),
        input_per_mtok_micros: input_per_mtok,
        output_per_mtok_micros: input_per_mtok,
        cache_read_per_mtok_micros: input_per_mtok,
        cache_write_per_mtok_micros: input_per_mtok,
        cache_rate_assumed: true,
        verified: true,
    }
}

// Test 1: the committed file loads and carries its version date.
#[test]
fn load_reads_committed_file() {
    let table = prices::load(&committed_file()).expect("committed price file loads");
    assert_eq!(table.as_of, "2026-12-05");
    assert!(table.rates("claude-sonnet-4-5").is_some());
}

// Test 2: one million input tokens at 3 USD per MTok cost exactly 3 USD.
#[test]
fn one_mtok_input_at_three_dollars_is_three_dollars() {
    let cost = prices::cost_micros(&usage(1_000_000, 0, 0, 0), &flat_rates(3_000_000));
    assert_eq!(cost, Some(3_000_000));
}

// Test 3: a model absent from the table is reported as unpriced and its cost is None, never zero.
#[test]
fn absent_model_is_unpriced_with_no_cost() {
    let table = prices::load(&committed_file()).expect("committed price file loads");
    let missing = table.unpriced_models(["claude-sonnet-4-5", "no-such-model"]);
    assert_eq!(missing, vec!["no-such-model".to_owned()]);
    let cost = prices::model_cost_micros(&table, "no-such-model", &usage(10, 10, 0, 0));
    assert_eq!(cost, None);
}

// Test 4: cache read and cache write are priced separately, and a missing cache rate sets the assumed flag.
#[test]
fn cache_rates_apply_separately_and_assumed_flag_is_set() {
    let text = r#"
as_of = "2026-12-05"
[models."m-full"]
display_name = "full"
source_url = "https://example.invalid/p"
input_per_mtok_micros = 1000000
output_per_mtok_micros = 5000000
cache_read_per_mtok_micros = 100000
cache_write_per_mtok_micros = 1250000
verified = true

[models."m-nocache"]
display_name = "nocache"
source_url = "https://example.invalid/p"
input_per_mtok_micros = 2000000
output_per_mtok_micros = 4000000
verified = true
"#;
    let table = prices::parse(text).expect("fixture parses");
    let full = table.rates("m-full").expect("priced");
    assert!(!full.cache_rate_assumed);
    let cost = prices::cost_micros(&usage(0, 0, 1_000_000, 1_000_000), full);
    assert_eq!(cost, Some(100_000 + 1_250_000));

    let assumed = table.rates("m-nocache").expect("priced");
    assert!(assumed.cache_rate_assumed);
    assert_eq!(assumed.cache_read_per_mtok_micros, 2_000_000);
    assert_eq!(assumed.cache_write_per_mtok_micros, 2_000_000);
}

// Test 5: prices.rs holds no network client, so loading cannot open a socket.
#[test]
fn prices_module_has_no_network_code() {
    let source = std::fs::read_to_string(PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("src/prices.rs"))
        .expect("prices.rs is readable");
    for forbidden in ["reqwest", "TcpStream", "http"] {
        assert!(!source.contains(forbidden), "prices.rs must not contain `{forbidden}`");
    }
}

// Test 6: the result rounds up, so 1_234_567 tokens at 2.5 USD per MTok is 3_086_418 micros, not 3_086_417.
#[test]
fn non_round_input_rounds_up() {
    let cost = prices::cost_micros(&usage(1_234_567, 0, 0, 0), &flat_rates(2_500_000));
    assert_eq!(cost, Some(3_086_418));
    let one_token = prices::cost_micros(&usage(1, 0, 0, 0), &flat_rates(1));
    assert_eq!(one_token, Some(1));
}

#[test]
fn overflow_is_unknown_not_wrapped() {
    let cost = prices::cost_micros(&usage(u64::MAX, 0, 0, 0), &flat_rates(i64::MAX));
    assert_eq!(cost, None);
}

#[test]
fn negative_rate_is_refused() {
    let text = r#"
as_of = "2026-12-05"
[models."bad"]
display_name = "bad"
source_url = "https://example.invalid/p"
input_per_mtok_micros = -1
output_per_mtok_micros = 1
verified = true
"#;
    let err = prices::parse(text).expect_err("negative rate must be refused");
    assert!(matches!(err, PriceError::Invalid { .. }));
}

#[test]
fn duplicate_model_table_is_refused() {
    let text = r#"
as_of = "2026-12-05"
[models."dup"]
display_name = "a"
source_url = "https://example.invalid/p"
input_per_mtok_micros = 1
output_per_mtok_micros = 1
[models."dup"]
display_name = "b"
source_url = "https://example.invalid/p"
input_per_mtok_micros = 1
output_per_mtok_micros = 1
"#;
    assert!(prices::parse(text).is_err());
}

// Table test over every entry of the committed file: id present, prices non-negative, cache rates present.
#[test]
fn every_committed_entry_is_well_formed() {
    let table = prices::load(&committed_file()).expect("committed price file loads");
    let mut count = 0;
    for (id, rates) in table.entries() {
        count += 1;
        assert!(!id.trim().is_empty(), "entry has an empty id");
        assert!(rates.input_per_mtok_micros >= 0, "{id}: negative input rate");
        assert!(rates.output_per_mtok_micros >= 0, "{id}: negative output rate");
        assert!(rates.cache_read_per_mtok_micros >= 0, "{id}: negative cache read rate");
        assert!(rates.cache_write_per_mtok_micros >= 0, "{id}: negative cache write rate");
        assert!(rates.input_per_mtok_micros > 0, "{id}: input rate is zero");
        assert!(rates.output_per_mtok_micros > 0, "{id}: output rate is zero");
    }
    assert!(count > 0, "committed file has no entries");
}
