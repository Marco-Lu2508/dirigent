//! Deterministic synthetic sessions for the scale test and the 100,000-session benchmark: a vocabulary with Zipf
//! frequencies, five agents, 40 projects, 18 months of times, turns of a chosen number of words.
#![allow(
    dead_code,
    missing_docs,
    clippy::unwrap_used,
    clippy::expect_used,
    clippy::cast_possible_truncation,
    clippy::cast_possible_wrap,
    clippy::cast_precision_loss,
    clippy::cast_sign_loss
)]

use std::collections::HashSet;
use std::ops::RangeInclusive;
use std::path::Path;

use dirigent_history::{CatalogEntry, SessionKey, SessionMeta, SourceLocation, SourceStamp, TokenUsage};
use dirigent_types::{
    MessageId, StopReason, ToolCall, ToolCallId, ToolCallStatus, ToolContent, ToolKind, ToolLocation,
    Transcript, TranscriptItem,
};

/// 2025-05-01T00:00:00Z in milliseconds: the oldest session.
pub const BASE_MS: i64 = 1_746_057_600_000;
/// Eighteen months in milliseconds.
pub const SPAN_MS: i64 = 18 * 30 * 24 * 3600 * 1000;
pub const AGENTS: [&str; 5] = ["claude-code", "codex", "gemini-cli", "pi", "opencode"];
pub const MODELS: [&str; 4] = ["model-alpha", "model-beta", "model-gamma", "model-delta"];
pub const PROJECTS: usize = 40;

/// `SplitMix64`: small, fast and reproducible.
pub struct Rng(u64);

impl Rng {
    pub fn new(seed: u64) -> Self {
        Self(seed)
    }

    pub fn next_u64(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9E37_79B9_7F4A_7C15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xBF58_476D_1CE4_E5B9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94D0_49BB_1331_11EB);
        z ^ (z >> 31)
    }

    /// A value in `0..n`.
    pub fn below(&mut self, n: u64) -> u64 {
        self.next_u64() % n.max(1)
    }

    /// A value in `[0, 1)`.
    pub fn unit(&mut self) -> f64 {
        (self.next_u64() >> 11) as f64 / (1u64 << 53) as f64
    }
}

/// Distinct pseudo-words, the word of rank `r` occurring with a probability proportional to `1 / (r + 1)`.
pub struct Vocabulary {
    words: Vec<String>,
    cumulative: Vec<f64>,
}

impl Vocabulary {
    pub fn new(size: usize) -> Self {
        let mut rng = Rng::new(0xD1_41_6E_47);
        let (consonants, vowels) = (b"bcdfghjklmnprstvwz", b"aeiou");
        let mut seen = HashSet::new();
        let mut words = Vec::with_capacity(size);
        while words.len() < size {
            let length = 4 + rng.below(6) as usize;
            let word: String = (0..length)
                .map(|at| {
                    let set: &[u8] = if at % 2 == 0 { consonants } else { vowels };
                    set[rng.below(set.len() as u64) as usize] as char
                })
                .collect();
            if seen.insert(word.clone()) {
                words.push(word);
            }
        }
        let mut total = 0.0;
        let cumulative = (0..size)
            .map(|rank| {
                total += 1.0 / (rank as f64 + 1.0);
                total
            })
            .collect();
        Self { words, cumulative }
    }

    pub fn word(&self, rank: usize) -> &str {
        &self.words[rank]
    }

    pub fn len(&self) -> usize {
        self.words.len()
    }

    pub fn sample(&self, rng: &mut Rng) -> &str {
        let total = self.cumulative[self.cumulative.len() - 1];
        let point = rng.unit() * total;
        let rank = self.cumulative.partition_point(|&sum| sum < point).min(self.words.len() - 1);
        &self.words[rank]
    }

    /// `count` sampled words separated by spaces.
    pub fn text(&self, rng: &mut Rng, count: usize) -> String {
        let mut out = String::with_capacity(count * 8);
        for at in 0..count {
            if at > 0 {
                out.push(' ');
            }
            out.push_str(self.sample(rng));
        }
        out
    }
}

pub struct Generated {
    pub entry: CatalogEntry,
    pub transcript: Transcript,
}

/// Generates sessions by number: the same number always gives the same session.
pub struct Corpus {
    pub vocabulary: Vocabulary,
    pub turns: usize,
    pub words_per_turn: RangeInclusive<usize>,
}

impl Corpus {
    pub fn new(vocabulary_size: usize, turns: usize, words_per_turn: RangeInclusive<usize>) -> Self {
        Self { vocabulary: Vocabulary::new(vocabulary_size), turns, words_per_turn }
    }

    pub fn agent_of(n: usize) -> &'static str {
        AGENTS[n % AGENTS.len()]
    }

    pub fn project_of(n: usize) -> String {
        format!("/home/dev/project{:02}", (n / AGENTS.len() + n) % PROJECTS)
    }

    pub fn native_id(n: usize) -> String {
        format!("{n:07}")
    }

    /// The session with this number. Its first prompt contains the marker word `uniq<n>`, which no other
    /// session has, so a test can find exactly this session.
    pub fn session(&self, n: usize) -> Generated {
        let mut rng = Rng::new(n as u64 ^ 0xA5A5_5A5A_1234_8765);
        let agent = Self::agent_of(n);
        let project = Self::project_of(n);
        let updated_at_ms = BASE_MS + (rng.below(SPAN_MS as u64) as i64);
        let created_at_ms = updated_at_ms - 60_000 - rng.below(3_600_000) as i64;
        let title = format!("{} uniq{n}", self.vocabulary.text(&mut rng, 4));
        let mut models = vec![MODELS[n % MODELS.len()].to_owned()];
        if n.is_multiple_of(3) {
            models.push(MODELS[(n + 1) % MODELS.len()].to_owned());
        }
        let mut items = Vec::with_capacity(self.turns * 4);
        for turn in 0..self.turns {
            let total = rng.below((self.words_per_turn.end() - self.words_per_turn.start() + 1) as u64)
                as usize
                + self.words_per_turn.start();
            let user_words = (total / 8).max(3);
            let mut user = self.vocabulary.text(&mut rng, user_words);
            if turn == 0 {
                user = format!("uniq{n} {user}");
            }
            let path = format!("{project}/src/{}.rs", self.vocabulary.sample(&mut rng));
            items.push(TranscriptItem::UserMessage {
                id: MessageId::new(format!("u{turn}")),
                text: user,
                attachments: Vec::new(),
            });
            items.push(TranscriptItem::ToolCall(ToolCall {
                id: ToolCallId::new(format!("t{turn}")),
                title: format!("Read {path}"),
                kind: ToolKind::Read,
                status: ToolCallStatus::Completed,
                content: vec![ToolContent::Text { text: "output that is never indexed".into() }],
                locations: vec![ToolLocation { path: path.clone(), line: None }],
                raw_input: None,
            }));
            items.push(TranscriptItem::AgentMessage {
                id: MessageId::new(format!("a{turn}")),
                text: self.vocabulary.text(&mut rng, total.saturating_sub(user_words)),
            });
            items.push(TranscriptItem::TurnEnded { stop_reason: StopReason::EndTurn });
        }
        let native = Self::native_id(n);
        let meta = SessionMeta {
            key: SessionKey::new(agent, native.clone()),
            title: Some(title),
            cwd: Some(project.clone()),
            git_branch: None,
            models,
            created_at_ms,
            updated_at_ms,
            message_count: u32::try_from(self.turns * 2).unwrap_or(u32::MAX),
            usage: TokenUsage { input_tokens: 1000 + n as u64, ..TokenUsage::default() },
            parent: None,
            location: SourceLocation::file(Path::new("/store").join(agent).join(format!("{native}.jsonl"))),
            stamp: SourceStamp { len: 10_000 + n as u64, modified_ms: updated_at_ms },
        };
        Generated {
            entry: CatalogEntry { meta, project: Some(project), dirigent_session: None },
            transcript: Transcript { items },
        }
    }
}
