//! Checks that the README examples use only flags the parser accepts (PI19).

#![allow(clippy::unwrap_used, clippy::expect_used)]

use clap::Parser;

use crate::Cli;

const README: &str = include_str!("../README.md");

/// Splits one shell line into words, keeping double-quoted text together and dropping the quotes.
fn words(line: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut quoted = false;
    let mut has_word = false;
    for ch in line.chars() {
        match ch {
            '"' => {
                quoted = !quoted;
                has_word = true;
            }
            c if c.is_whitespace() && !quoted => {
                if has_word {
                    out.push(std::mem::take(&mut cur));
                    has_word = false;
                }
            }
            c => {
                cur.push(c);
                has_word = true;
            }
        }
    }
    if has_word {
        out.push(cur);
    }
    out
}

/// Every command line of the README that invokes the client, from the word `dirigent-cli` onwards.
fn example_commands(text: &str) -> Vec<Vec<String>> {
    text.lines()
        .filter_map(|line| {
            let start = line.find("dirigent-cli ")?;
            let mut parts = words(&line[start..]);
            // `--help` examples are checked by the integration test; anything after `#` is a comment.
            if let Some(pos) = parts.iter().position(|w| w.starts_with('#')) {
                parts.truncate(pos);
            }
            Some(parts)
        })
        .collect()
}

#[test]
fn readme_examples_parse_with_the_real_parser() {
    let examples = example_commands(README);
    assert!(!examples.is_empty(), "the README has no dirigent-cli example");
    for words in &examples {
        if let Err(err) = Cli::try_parse_from(words) {
            panic!("README example does not parse: {words:?}: {err}");
        }
    }
}

#[test]
fn readme_mentions_the_piped_git_diff_example() {
    let examples = example_commands(README);
    assert!(
        examples.iter().any(|w| w.iter().any(|x| x == "ask") && w.iter().any(|x| x == "review this")),
        "no ask example with a prompt in the README"
    );
}

#[test]
fn words_keeps_quoted_text_together() {
    assert_eq!(words("a \"b c\" d"), vec!["a", "b c", "d"]);
    assert_eq!(words("x \"\""), vec!["x", ""]);
}
