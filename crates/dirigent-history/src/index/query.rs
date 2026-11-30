//! From what the user typed, and the filters, to a tantivy query.

use std::collections::HashSet;
use std::ops::Bound;

use tantivy::query::{
    BooleanQuery, BoostQuery, ConstScoreQuery, Occur, PhraseQuery, Query, QueryParser, RangeQuery,
    RegexQuery, TermQuery,
};
use tantivy::query_grammar::{Delimiter, UserInputAst, UserInputLeaf, UserInputLiteral};
use tantivy::schema::{Field, IndexRecordOption, Term};
use tantivy::tokenizer::TokenStream;

use super::schema::Fields;
use super::shingle;
use super::{HistoryIndex, SearchFilter};
use crate::project::normalise_dir;

/// Longest query text taken into account, in bytes; the rest is ignored.
const MAX_QUERY_BYTES: usize = 1024;
/// A word needs at least this many characters before its `*` to be searched as a prefix.
const MIN_PREFIX_CHARS: usize = 3;
/// A title match counts twice as much as a match in the text of a turn.
const TITLE_BOOST: f32 = 2.0;
/// Deepest parenthesis nesting a query may have. The parser recurses once per level, so a deeper query matches
/// nothing instead of risking the stack.
const MAX_NESTING: usize = 16;

/// The words of a query, for highlighting the hits.
#[derive(Debug, Default)]
pub(super) struct MatchTerms {
    /// Lower-case words that must appear as they are.
    pub exact: HashSet<String>,
    /// Lower-case word beginnings (from `rea*`).
    pub prefixes: Vec<String>,
}

/// A query ready to run.
pub(super) struct BuiltQuery {
    /// The text query combined with the filters.
    pub query: Box<dyn Query>,
    /// What to highlight.
    pub terms: MatchTerms,
}

/// Builds the query for `text` and `filter`, or `None` when nothing can match: the text is empty or blank,
/// leaves nothing searchable, or asks for a wildcard other than a word ending in `*`.
pub(super) fn build(index: &HistoryIndex, text: &str, filter: &SearchFilter) -> Option<BuiltQuery> {
    let text = &text[..text.floor_char_boundary(MAX_QUERY_BYTES)];
    if text.trim().is_empty() || nesting_too_deep(text) {
        return None;
    }
    let fields = index.fields;
    let mut parser = QueryParser::for_index(&index.index, vec![fields.title, fields.text]);
    parser.set_conjunction_by_default();
    parser.set_field_boost(fields.title, TITLE_BOOST);

    let mut terms = MatchTerms::default();
    let text_query: Box<dyn Query> = if text.contains('*') || text.contains('"') {
        let (ast, _problems) = tantivy::query_grammar::parse_query_lenient(text);
        let mut wild = Wildcards { index, parser: &parser, prefixes: Vec::new() };
        let query = wild.convert(ast).ok()??;
        terms.prefixes = wild.prefixes;
        query
    } else {
        parser.parse_query_lenient(text).0
    };
    text_query.query_terms(&mut |term, _| {
        if (term.field() == fields.title || term.field() == fields.text)
            && let Some(word) = term.value().as_str()
        {
            terms.exact.insert(word.to_owned());
        }
    });

    let mut clauses = vec![(Occur::Must, text_query)];
    for filter_query in filter_queries(&fields, filter) {
        clauses.push((Occur::Must, Box::new(ConstScoreQuery::new(filter_query, 0.0))));
    }
    let query: Box<dyn Query> =
        if clauses.len() == 1 { clauses.swap_remove(0).1 } else { Box::new(BooleanQuery::new(clauses)) };
    Some(BuiltQuery { query, terms })
}

fn nesting_too_deep(text: &str) -> bool {
    let (mut depth, mut deepest) = (0_usize, 0_usize);
    for ch in text.chars() {
        match ch {
            '(' => {
                depth += 1;
                deepest = deepest.max(depth);
            }
            ')' => depth = depth.saturating_sub(1),
            _ => {}
        }
    }
    deepest > MAX_NESTING
}

/// A wildcard the search does not support: the whole query then matches nothing.
struct Rejected;

/// Rewrites the user's query tree where it contains wildcards and hands everything else to tantivy's parser.
struct Wildcards<'a> {
    index: &'a HistoryIndex,
    parser: &'a QueryParser,
    prefixes: Vec<String>,
}

impl Wildcards<'_> {
    fn convert(&mut self, ast: UserInputAst) -> Result<Option<Box<dyn Query>>, Rejected> {
        match ast {
            UserInputAst::Clause(children) => {
                let mut parts: Vec<(Occur, Box<dyn Query>)> = Vec::new();
                for (occur, child) in children {
                    if let Some(query) = self.convert(child)? {
                        parts.push((occur.unwrap_or(Occur::Must), query));
                    }
                }
                Ok(match parts.len() {
                    0 => None,
                    1 if parts[0].0 != Occur::MustNot => parts.pop().map(|(_, query)| query),
                    _ => Some(Box::new(BooleanQuery::new(parts))),
                })
            }
            // The boost is a user-supplied f64; the cast narrows it to the score type and cannot overflow into NaN.
            #[allow(clippy::cast_possible_truncation)]
            UserInputAst::Boost(inner, boost) => Ok(self
                .convert(*inner)?
                .map(|query| Box::new(BoostQuery::new(query, boost.into_inner() as f32)) as Box<dyn Query>)),
            UserInputAst::Leaf(leaf) => match *leaf {
                UserInputLeaf::All | UserInputLeaf::Exists { .. } | UserInputLeaf::Regex { .. } => {
                    Err(Rejected)
                }
                UserInputLeaf::Literal(literal)
                    if literal.delimiter == Delimiter::None && literal.phrase.contains('*') =>
                {
                    self.wildcard(literal)
                }
                UserInputLeaf::Literal(literal)
                    if literal.delimiter == Delimiter::DoubleQuotes
                        && !literal.prefix
                        && literal.slop == 0
                        && literal.field_name.is_none()
                        && let Some(query) = self.phrase(&literal.phrase) =>
                {
                    Ok(Some(query))
                }
                other => Ok(Some(self.ordinary(other))),
            },
        }
    }

    /// Lets tantivy's parser turn a leaf without wildcards into a query.
    fn ordinary(&self, leaf: UserInputLeaf) -> Box<dyn Query> {
        self.parser.build_query_from_user_input_ast_lenient(UserInputAst::Leaf(Box::new(leaf))).0
    }

    /// A word with a `*`: `word*` of enough characters is a prefix search, a shorter one is searched without its
    /// star, everything else is rejected (a leading or inner wildcard, a field target, nothing but stars).
    fn wildcard(&mut self, literal: UserInputLiteral) -> Result<Option<Box<dyn Query>>, Rejected> {
        let body = literal.phrase.trim_end_matches('*');
        if body.is_empty() || body.contains('*') || literal.field_name.is_some() {
            return Err(Rejected);
        }
        let tokens = self.tokens(body);
        let Some(last) = tokens.last() else { return Err(Rejected) };
        if last.chars().count() < MIN_PREFIX_CHARS {
            let plain = UserInputLiteral { phrase: body.to_owned(), prefix: false, ..literal };
            return Ok(Some(self.ordinary(UserInputLeaf::Literal(plain))));
        }
        self.prefixes.push(last.clone());
        if tokens.len() == 1 {
            return Ok(self.prefix_query(last));
        }
        let phrase = UserInputLiteral {
            field_name: None,
            phrase: tokens.join(" "),
            delimiter: Delimiter::DoubleQuotes,
            slop: 0,
            prefix: true,
        };
        Ok(Some(self.ordinary(UserInputLeaf::Literal(phrase))))
    }

    /// A plain phrase of at least two words: the title phrase (boosted) or the phrase of word pairs in the text.
    /// Matching the pairs avoids intersecting the position lists of very frequent words.
    fn phrase(&self, phrase: &str) -> Option<Box<dyn Query>> {
        let words = self.tokens(phrase);
        let fields = self.index.fields;
        let pairs = shingle::phrase_query(fields.pairs, &words)?;
        let title_terms = words.iter().map(|word| Term::from_field_text(fields.title, word)).collect();
        let title = BoostQuery::new(Box::new(PhraseQuery::new(title_terms)), TITLE_BOOST);
        let either: Vec<(Occur, Box<dyn Query>)> =
            vec![(Occur::Should, Box::new(title)), (Occur::Should, pairs)];
        Some(Box::new(BooleanQuery::new(either)))
    }

    /// Every word that begins with `prefix`, in the title or in the text.
    fn prefix_query(&self, prefix: &str) -> Option<Box<dyn Query>> {
        let pattern = format!("{}.*", escape_regex(prefix));
        let fields = self.index.fields;
        let title = RegexQuery::from_pattern(&pattern, fields.title).ok()?;
        let text = RegexQuery::from_pattern(&pattern, fields.text).ok()?;
        let either: Vec<(Occur, Box<dyn Query>)> = vec![
            (Occur::Should, Box::new(BoostQuery::new(Box::new(title), TITLE_BOOST))),
            (Occur::Should, Box::new(text)),
        ];
        Some(Box::new(BooleanQuery::new(either)))
    }

    /// The words of `text` as the index sees them.
    fn tokens(&self, text: &str) -> Vec<String> {
        let mut words = Vec::new();
        if let Some(mut analyzer) = self.index.index.tokenizers().get("default") {
            analyzer.token_stream(text).process(&mut |token| words.push(token.text.clone()));
        }
        words
    }
}

/// `word` with every character that has a meaning in a regular expression escaped.
fn escape_regex(word: &str) -> String {
    let mut out = String::with_capacity(word.len());
    for ch in word.chars() {
        if !ch.is_alphanumeric() {
            out.push('\\');
        }
        out.push(ch);
    }
    out
}

/// The queries for the filter's members, each of which a session must satisfy.
fn filter_queries(fields: &Fields, filter: &SearchFilter) -> Vec<Box<dyn Query>> {
    let mut queries: Vec<Box<dyn Query>> = Vec::new();
    if !filter.agents.is_empty() {
        queries.push(any_of(fields.agent, filter.agents.iter().map(dirigent_types::AgentId::as_str)));
    }
    if let Some(project) = filter.project.as_deref().map(normalise_dir).filter(|project| !project.is_empty())
    {
        queries.push(any_of(fields.project, std::iter::once(project.as_str())));
    }
    if !filter.models.is_empty() {
        queries.push(any_of(fields.model, filter.models.iter().map(String::as_str)));
    }
    if filter.updated_from_ms.is_some() || filter.updated_to_ms.is_some() {
        let bound = |ms: Option<i64>| {
            ms.map_or(Bound::Unbounded, |ms| Bound::Included(Term::from_field_i64(fields.updated_ms, ms)))
        };
        queries.push(Box::new(RangeQuery::new(bound(filter.updated_from_ms), bound(filter.updated_to_ms))));
    }
    queries
}

/// Sessions with at least one of `values` in the exact-match field `field`.
fn any_of<'a>(field: Field, values: impl Iterator<Item = &'a str>) -> Box<dyn Query> {
    let mut queries: Vec<Box<dyn Query>> = values
        .map(|value| {
            Box::new(TermQuery::new(Term::from_field_text(field, value), IndexRecordOption::Basic))
                as Box<dyn Query>
        })
        .collect();
    if queries.len() == 1 {
        return queries.swap_remove(0);
    }
    Box::new(BooleanQuery::new(queries.into_iter().map(|query| (Occur::Should, query)).collect()))
}
