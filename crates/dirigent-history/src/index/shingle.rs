//! Word pairs ("shingles") of a turn's text. A phrase of very frequent words is slow to match through the
//! positions of each single word; the pair `w1 w2` is far rarer than either word, so phrases are matched on
//! pairs instead (see [`phrase_query`]).

use tantivy::query::{PhraseQuery, Query, TermQuery};
use tantivy::schema::{Field, IndexRecordOption, Term};
use tantivy::tokenizer::{PreTokenizedString, TextAnalyzer, Token, TokenStream};

/// The pairs of adjacent words of `text` as pre-tokenised text: the pair starting at word position `p` is the
/// token `"w1 w2"` at position `p`. A pair is skipped when the analyzer dropped a word between the two (so a
/// pair match is exactly an adjacent match in the `text` field).
pub(super) fn shingles(text: &str, analyzer: &mut TextAnalyzer) -> PreTokenizedString {
    let mut words: Vec<Token> = Vec::new();
    analyzer.token_stream(text).process(&mut |token| words.push(token.clone()));
    let mut tokens = Vec::with_capacity(words.len());
    for pair in words.windows(2) {
        let (first, second) = (&pair[0], &pair[1]);
        if second.position != first.position + 1 {
            continue;
        }
        tokens.push(Token {
            offset_from: first.offset_from,
            offset_to: second.offset_to,
            position: first.position,
            text: format!("{} {}", first.text, second.text),
            position_length: 1,
        });
    }
    PreTokenizedString { text: String::new(), tokens }
}

/// A query for the phrase `words` (at least two, adjacent, in this order) on the pair field `field`; `None`
/// for fewer than two words. Two words are one pair; more are a phrase of pairs at offsets 0, 2, 4 and so on,
/// the last pair at `len - 2`, which covers every word and is exactly as strict as the plain phrase.
pub(super) fn phrase_query(field: Field, words: &[String]) -> Option<Box<dyn Query>> {
    let pair = |at: usize| Term::from_field_text(field, &format!("{} {}", words[at], words[at + 1]));
    match words.len() {
        0 | 1 => None,
        2 => Some(Box::new(TermQuery::new(pair(0), IndexRecordOption::Basic))),
        len => {
            let mut offsets: Vec<usize> = (0..len - 1).step_by(2).collect();
            if offsets.last() != Some(&(len - 2)) {
                offsets.push(len - 2);
            }
            let terms = offsets.into_iter().map(|at| (at, pair(at))).collect();
            Some(Box::new(PhraseQuery::new_with_offset(terms)))
        }
    }
}
