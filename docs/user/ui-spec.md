# Generative UI blocks

An agent can describe a small panel in its reply as a fenced `dirigent-ui` block. Dirigent turns the block into a card,
table, chart and so on, shown inside the message. The block is data, not code: it is parsed, checked, and drawn as
escaped text. Nothing in it runs, and no HTML from it is ever inserted into the page.

This page is the reference for the format and what the parser refuses. It describes the parser of the P4 release.

## Block format

Write a fence whose info string is `dirigent-ui`. The body is one JSON object:

```json
{
  "version": 1,
  "root": { "kind": "text", "value": "Build finished." }
}
```

`version` must be `1`. `root` is one node. A node has a `kind` tag and the fields of that tag; a field the tag does
not define is refused.

## Component kinds

| Tag | Fields | What it draws |
|---|---|---|
| `card` | `title`, `children` | A titled box around child nodes. |
| `table` | `headers`, `rows` | A table of text cells. |
| `chart` | `chart`, `labels`, `values` | A bar, line or pie chart of labelled numbers. |
| `list` | `items` | A list of child nodes. |
| `text` | `value` | Plain text. |
| `code` | `language`, `value` | A code block; `language` is a token such as `rust`. |
| `badge` | `label`, `tone` | A short coloured label; `tone` is `neutral`, `ok`, `warn` or `error`. |
| `link` | `label`, `href` | A link. Only `http`, `https` and `mailto` targets are allowed. |

One example per kind:

card:

```json
{ "kind": "card", "title": "Tests", "children": [ { "kind": "text", "value": "142 passed" } ] }
```

table:

```json
{ "kind": "table", "headers": ["Crate", "Result"], "rows": [ ["dirigent-types", "ok"], ["dirigent-ui", "ok"] ] }
```

chart (`chart` is `bar`, `line` or `pie`):

```json
{ "kind": "chart", "chart": "bar", "labels": ["mon", "tue"], "values": [3.0, 5.0] }
```

list:

```json
{ "kind": "list", "items": [ { "kind": "text", "value": "first" }, { "kind": "text", "value": "second" } ] }
```

text:

```json
{ "kind": "text", "value": "Build finished." }
```

code:

```json
{ "kind": "code", "language": "rust", "value": "fn main() {}" }
```

badge:

```json
{ "kind": "badge", "label": "passing", "tone": "ok" }
```

link:

```json
{ "kind": "link", "label": "Docs", "href": "https://example.com/docs" }
```

## Limits

A block is refused, and shown as the raw text of the block, when any of these holds:

- The block is larger than 64 KiB.
- `version` is not `1`.
- A node has a tag outside the table above, or a field its tag does not define.
- A `link` target has a scheme other than `http`, `https` or `mailto`, or contains a space or control character.
- Nodes nest deeper than 8 levels.
- The block has more than 2,000 nodes.
- A string is longer than 8,000 characters.
- A `code` language token is longer than 32 characters.

When a `table` has more than 500 rows, the first 500 are drawn and a line says how many rows were left out.

A fence inside another fenced block is shown as text, not as UI. An unclosed `dirigent-ui` fence is shown as text too.

## What is verified

The parser, its limits and the tag table are checked by automated tests (`crates/dirigent-types/tests/ui_spec_parse.rs`
and `ui_spec_doc.rs`). The rendering in the chat was built for the browser but was not run in a browser on the build
host: the rendering check is a manual gate, listed in `docs/user/manual-gates-p4.md`.
