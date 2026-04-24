use std::{future::Future, pin::Pin};

use reqwest::{
    Client,
    header::{ACCEPT, ACCEPT_LANGUAGE, REFERER},
};
use scraper::{Html, Selector};
use tracing::debug;
use url::Url;

use super::{
    SearchEngine, absolute_http_url, accept_language, duckduckgo_region, selector, text,
    upstream_error,
};
use crate::{Config, EngineName, NormalizedSearch, SearchFailure, SearchResult};

pub(crate) static ENGINE: DuckDuckGoEngine = DuckDuckGoEngine;

pub(crate) struct DuckDuckGoEngine;

impl SearchEngine for DuckDuckGoEngine {
    fn name(&self) -> EngineName {
        EngineName::Duckduckgo
    }

    fn search<'a>(
        &'a self,
        client: &'a Client,
        config: &'a Config,
        request: &'a NormalizedSearch,
    ) -> Pin<Box<dyn Future<Output = Result<Vec<SearchResult>, SearchFailure>> + Send + 'a>> {
        Box::pin(async move { search_duckduckgo(client, config, request).await })
    }
}

async fn search_duckduckgo(
    client: &Client,
    config: &Config,
    request: &NormalizedSearch,
) -> Result<Vec<SearchResult>, SearchFailure> {
    if request.query.chars().count() >= 500 {
        return Err(SearchFailure::BadRequest(
            "duckduckgo rejects queries of 500 chars or more".to_owned(),
        ));
    }

    let mut form = vec![
        ("q", request.query.clone()),
        ("kl", duckduckgo_region(&request.locale)),
    ];
    if request.page == 1 {
        form.push(("b", String::new()));
    } else {
        let offset = 10 + (request.page - 2) * 15;
        form.extend([
            ("nextParams", String::new()),
            ("api", "d.js".to_owned()),
            ("o", "json".to_owned()),
            ("v", "l".to_owned()),
            ("dc", (offset + 1).to_string()),
            ("s", offset.to_string()),
        ]);
    }
    if let Some(time_range) = request.time_range {
        form.push(("df", time_range.duckduckgo().to_owned()));
    }

    let html = client
        .post("https://html.duckduckgo.com/html/")
        .header(ACCEPT, "text/html,application/xhtml+xml")
        .header(ACCEPT_LANGUAGE, accept_language(&request.locale))
        .header(REFERER, "https://html.duckduckgo.com/html/")
        .header("Sec-Fetch-Dest", "document")
        .header("Sec-Fetch-Mode", "navigate")
        .header("Sec-Fetch-Site", "same-origin")
        .header("Sec-Fetch-User", "?1")
        .form(&form)
        .send()
        .await
        .map_err(upstream_error)?
        .error_for_status()
        .map_err(upstream_error)?
        .text()
        .await
        .map_err(upstream_error)?;

    if html.contains("challenge-form") {
        return Err(SearchFailure::Upstream(
            "duckduckgo returned captcha".to_owned(),
        ));
    }

    let document = Html::parse_document(&html);
    let selectors = DuckDuckGoSelectors::new();
    let mut results = Vec::new();

    for item in document.select(&selectors.result) {
        let Some(link) = item.select(&selectors.link).next() else {
            continue;
        };
        let Some(raw_url) = link.value().attr("href") else {
            continue;
        };
        let Some(url) = clean_duckduckgo_url(raw_url) else {
            continue;
        };
        let title = text(link);
        if title.is_empty() {
            continue;
        }
        let content = item
            .select(&selectors.snippet)
            .next()
            .map(text)
            .unwrap_or_default();

        results.push(SearchResult {
            engine: EngineName::Duckduckgo,
            title,
            url,
            content,
            thumbnail: None,
        });

        if results.len() >= config.max_results_per_engine {
            break;
        }
    }

    debug!(
        engine = self::ENGINE.name().as_str(),
        count = results.len(),
        "parsed results"
    );
    Ok(results)
}

struct DuckDuckGoSelectors {
    result: Selector,
    link: Selector,
    snippet: Selector,
}

impl DuckDuckGoSelectors {
    fn new() -> Self {
        Self {
            result: selector("#links div.web-result, div.result"),
            link: selector("h2 a[href], a.result__a[href]"),
            snippet: selector("a.result__snippet, div.result__snippet"),
        }
    }
}

fn clean_duckduckgo_url(raw_url: &str) -> Option<String> {
    if raw_url.starts_with("//duckduckgo.com/l/?") {
        let url = Url::parse(&format!("https:{raw_url}")).ok()?;
        return url
            .query_pairs()
            .find(|(key, _)| key == "uddg")
            .map(|(_, value)| value.into_owned())
            .filter(|value| absolute_http_url(value));
    }

    if raw_url.starts_with("/l/?") {
        let url = Url::parse(&format!("https://duckduckgo.com{raw_url}")).ok()?;
        return url
            .query_pairs()
            .find(|(key, _)| key == "uddg")
            .map(|(_, value)| value.into_owned())
            .filter(|value| absolute_http_url(value));
    }

    if absolute_http_url(raw_url) {
        return Some(raw_url.to_owned());
    }

    None
}
