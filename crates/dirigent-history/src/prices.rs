//! List-price table for cost estimates (P4 PI22, D12).
//!
//! The table is a versioned TOML file read once at startup. Nothing in this module opens a network connection; the
//! file is the only source. Rates are integer micro-dollars per million tokens, and costs are integer micro-dollars.
//! Costs are rounded up, never down, so an estimate never undercounts. A model without a price has no cost at all
//! (`None`), never zero.

use std::collections::BTreeMap;
use std::path::Path;

use dirigent_types::TokenUsage;
use serde::Deserialize;

/// Tokens per priced unit: a rate is micro-dollars per this many tokens.
const TOKENS_PER_UNIT: u128 = 1_000_000;

/// List prices of one model, in micro-dollars per million tokens.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ModelRates {
    /// Human-readable model name from the file.
    pub display_name: String,
    /// Where the rates were read.
    pub source_url: String,
    /// Rate for input tokens that were not read from a cache.
    pub input_per_mtok_micros: i64,
    /// Rate for generated tokens.
    pub output_per_mtok_micros: i64,
    /// Rate for prompt tokens read from the cache.
    pub cache_read_per_mtok_micros: i64,
    /// Rate for prompt tokens written to the cache.
    pub cache_write_per_mtok_micros: i64,
    /// True when a cache rate is not published and the input rate stands in for it.
    pub cache_rate_assumed: bool,
    /// False when the rates could not be checked against the provider page.
    pub verified: bool,
}

/// The price list: its version date and one entry per model id.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PriceTable {
    /// Date the list was checked, `YYYY-MM-DD`.
    pub as_of: String,
    models: BTreeMap<String, ModelRates>,
}

/// Why a price file could not be loaded.
#[derive(Debug, thiserror::Error)]
pub enum PriceError {
    /// The file could not be read.
    #[error("cannot read price file {path}")]
    Read {
        /// The path that failed.
        path: String,
        /// The underlying I/O error.
        #[source]
        source: std::io::Error,
    },
    /// The file is not valid TOML or does not have the expected shape (also duplicate model tables).
    #[error("price file is not valid: {0}")]
    Parse(#[from] toml::de::Error),
    /// An entry breaks a rule (empty id, negative rate).
    #[error("price entry `{model}`: {reason}")]
    Invalid {
        /// The model id of the entry.
        model: String,
        /// The rule that failed.
        reason: &'static str,
    },
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawFile {
    as_of: String,
    models: BTreeMap<String, RawModel>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawModel {
    display_name: String,
    source_url: String,
    input_per_mtok_micros: i64,
    output_per_mtok_micros: i64,
    cache_read_per_mtok_micros: Option<i64>,
    cache_write_per_mtok_micros: Option<i64>,
    #[serde(default)]
    cache_rate_assumed: bool,
    #[serde(default)]
    verified: bool,
}

/// Reads and validates the price file at `path`. Called once at startup.
///
/// # Errors
///
/// [`PriceError::Read`] when the file cannot be read, [`PriceError::Parse`] on invalid TOML or a duplicate model
/// table, [`PriceError::Invalid`] on an empty model id or a negative rate.
pub fn load(path: &Path) -> Result<PriceTable, PriceError> {
    let text = std::fs::read_to_string(path)
        .map_err(|source| PriceError::Read { path: path.display().to_string(), source })?;
    parse(&text)
}

/// Parses and validates the text of a price file. Used by [`load`] and by tests.
///
/// # Errors
///
/// The same as [`load`], without the read error.
pub fn parse(text: &str) -> Result<PriceTable, PriceError> {
    let raw: RawFile = toml::from_str(text)?;
    let mut models = BTreeMap::new();
    for (id, entry) in raw.models {
        if id.trim().is_empty() {
            return Err(PriceError::Invalid { model: id, reason: "empty model id" });
        }
        let rates = validate(&id, entry)?;
        models.insert(id, rates);
    }
    Ok(PriceTable { as_of: raw.as_of, models })
}

/// Checks one entry and fills the cache rates that the file leaves out with the input rate.
fn validate(id: &str, raw: RawModel) -> Result<ModelRates, PriceError> {
    let invalid = |reason: &'static str| PriceError::Invalid { model: id.to_owned(), reason };
    if raw.input_per_mtok_micros < 0 || raw.output_per_mtok_micros < 0 {
        return Err(invalid("negative input or output rate"));
    }
    if raw.cache_read_per_mtok_micros.is_some_and(|rate| rate < 0)
        || raw.cache_write_per_mtok_micros.is_some_and(|rate| rate < 0)
    {
        return Err(invalid("negative cache rate"));
    }
    let cache_read = raw.cache_read_per_mtok_micros.unwrap_or(raw.input_per_mtok_micros);
    let cache_write = raw.cache_write_per_mtok_micros.unwrap_or(raw.input_per_mtok_micros);
    let missing_cache = raw.cache_read_per_mtok_micros.is_none() || raw.cache_write_per_mtok_micros.is_none();
    Ok(ModelRates {
        display_name: raw.display_name,
        source_url: raw.source_url,
        input_per_mtok_micros: raw.input_per_mtok_micros,
        output_per_mtok_micros: raw.output_per_mtok_micros,
        cache_read_per_mtok_micros: cache_read,
        cache_write_per_mtok_micros: cache_write,
        cache_rate_assumed: raw.cache_rate_assumed || missing_cache,
        verified: raw.verified,
    })
}

impl PriceTable {
    /// The rates of `model`, or `None` when the list has no price for it.
    #[must_use]
    pub fn rates(&self, model: &str) -> Option<&ModelRates> {
        self.models.get(model)
    }

    /// Every priced model id with its rates, in id order.
    pub fn entries(&self) -> impl Iterator<Item = (&str, &ModelRates)> {
        self.models.iter().map(|(id, rates)| (id.as_str(), rates))
    }

    /// The distinct ids among `models` that have no price, sorted. These are shown as unpriced, not counted as zero.
    #[must_use]
    pub fn unpriced_models<'a>(&self, models: impl IntoIterator<Item = &'a str>) -> Vec<String> {
        let mut missing: Vec<String> =
            models.into_iter().filter(|model| !self.models.contains_key(*model)).map(str::to_owned).collect();
        missing.sort();
        missing.dedup();
        missing
    }
}

/// Cost of `usage` at list price, in micro-dollars.
///
/// Each token count is multiplied by its rate and the sum is divided by one million once, rounding up. Returns `None`
/// when the arithmetic overflows `i64`; a result is never wrapped or saturated.
#[must_use]
pub fn cost_micros(usage: &TokenUsage, rates: &ModelRates) -> Option<i64> {
    let parts = [
        (usage.input_tokens, rates.input_per_mtok_micros),
        (usage.output_tokens, rates.output_per_mtok_micros),
        (usage.cache_read_tokens, rates.cache_read_per_mtok_micros),
        (usage.cache_write_tokens, rates.cache_write_per_mtok_micros),
    ];
    let mut numerator: u128 = 0;
    for (tokens, rate) in parts {
        let rate = u128::try_from(rate).ok()?;
        let product = u128::from(tokens).checked_mul(rate)?;
        numerator = numerator.checked_add(product)?;
    }
    i64::try_from(numerator.div_ceil(TOKENS_PER_UNIT)).ok()
}

/// Cost of `usage` for `model` from the table. A model without a price yields `None`, never zero.
#[must_use]
pub fn model_cost_micros(table: &PriceTable, model: &str, usage: &TokenUsage) -> Option<i64> {
    table.rates(model).and_then(|rates| cost_micros(usage, rates))
}
