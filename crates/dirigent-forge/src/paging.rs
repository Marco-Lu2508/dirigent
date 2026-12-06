//! Pagination driver (D5). Follows the next-page links of a list call, at most `max_pages` pages. Two link styles are
//! read: GitHub's `Link` header (`rel="next"`) and GitLab's `X-Next-Page` header. Every page goes through
//! [`ForgeClient::send`], so the bucket, the retry rules and the origin check apply to each page.

use reqwest::header::LINK;
use reqwest::{Method, Response};
use url::Url;

use crate::client::{Endpoint, ForgeClient, read_body, same_origin};
use crate::error::ForgeError;
use crate::model::Page;

/// Collects the items of a list call, following next-page links.
///
/// `next` reads the link to the following page from a response; it runs before the body is read. `parse` turns one page
/// body into items. The walk stops when a response has no next link. When `max_pages` pages were read and a next link
/// still exists, the result is `truncated`, or with `strict` the call fails with [`ForgeError::TooManyPages`].
///
/// # Errors
/// Any error of [`ForgeClient::send`] or [`read_body`]; [`ForgeError::Malformed`] when a next link leaves the base
/// URL's origin; the error of `parse`; [`ForgeError::TooManyPages`] when `strict` and the limit is reached.
pub async fn collect<T>(
    client: &ForgeClient,
    endpoint: Endpoint,
    first_url: Url,
    max_pages: u32,
    strict: bool,
    next: impl Fn(&Response) -> Option<Url>,
    parse: impl Fn(&[u8]) -> Result<Vec<T>, ForgeError>,
) -> Result<Page<T>, ForgeError> {
    let mut items = Vec::new();
    let mut url = Some(first_url);
    let mut pages: u32 = 0;
    while let Some(current) = url.take() {
        let response = client.send(Method::GET, endpoint, current).await?;
        let following = next(&response);
        let body = read_body(response).await?;
        items.extend(parse(&body)?);
        pages += 1;
        if following.as_ref().is_some_and(|link| !same_origin(client.base_url(), link)) {
            return Err(ForgeError::Malformed { field: "next" });
        }
        url = following;
        if url.is_some() && pages >= max_pages {
            if strict {
                return Err(ForgeError::TooManyPages);
            }
            return Ok(Page { items, truncated: true });
        }
    }
    Ok(Page { items, truncated: false })
}

/// The next page of a GitHub-style `Link` header: the target of the entry with `rel="next"`, resolved against the
/// URL of the response. Entries that do not parse are skipped.
#[must_use]
pub fn next_from_link_header(response: &Response) -> Option<Url> {
    let value = response.headers().get(LINK)?.to_str().ok()?;
    for entry in value.split(',') {
        let mut segments = entry.split(';');
        let Some(target) =
            segments.next().and_then(|t| t.trim().strip_prefix('<')).and_then(|t| t.strip_suffix('>'))
        else {
            continue;
        };
        let is_next = segments.any(|p| matches!(p.trim(), "rel=\"next\"" | "rel=next"));
        if is_next {
            return response.url().join(target).ok();
        }
    }
    None
}

/// The next page of a GitLab-style `X-Next-Page` header. An empty header (the last page) gives `None`.
#[must_use]
pub fn next_from_x_next_page(response: &Response) -> Option<Url> {
    let page: u32 = response.headers().get("x-next-page")?.to_str().ok()?.trim().parse().ok()?;
    Some(with_page(response.url(), page))
}

/// A copy of `url` with its `page` query parameter set to `page`. The other parameters are kept in their order.
#[must_use]
pub fn with_page(url: &Url, page: u32) -> Url {
    let kept: Vec<(String, String)> = url
        .query_pairs()
        .filter(|(k, _)| k.as_ref() != "page")
        .map(|(k, v)| (k.into_owned(), v.into_owned()))
        .collect();
    let mut next = url.clone();
    {
        let mut query = next.query_pairs_mut();
        query.clear();
        for (k, v) in &kept {
            query.append_pair(k, v);
        }
        query.append_pair("page", &page.to_string());
    }
    next
}
