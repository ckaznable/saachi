use std::{future::Future, pin::Pin};

use reqwest::{
    Client,
    header::{ACCEPT, ACCEPT_LANGUAGE, COOKIE},
};
use scraper::{Html, Selector};
use tracing::debug;
use url::Url;

use super::{
    SearchEngine, absolute_http_url, accept_language, locale_region, selector, text, upstream_error,
};
use crate::{Config, EngineName, NormalizedSearch, SearchFailure, SearchResult};

pub(crate) static ENGINE: BraveEngine = BraveEngine;

pub(crate) struct BraveEngine;

impl SearchEngine for BraveEngine {
    fn name(&self) -> EngineName {
        EngineName::Brave
    }

    fn search<'a>(
        &'a self,
        client: &'a Client,
        config: &'a Config,
        request: &'a NormalizedSearch,
    ) -> Pin<Box<dyn Future<Output = Result<Vec<SearchResult>, SearchFailure>> + Send + 'a>> {
        Box::pin(async move { search_brave(client, config, request).await })
    }
}

async fn search_brave(
    client: &Client,
    config: &Config,
    request: &NormalizedSearch,
) -> Result<Vec<SearchResult>, SearchFailure> {
    let mut url = Url::parse("https://search.brave.com/search")
        .map_err(|err| SearchFailure::Upstream(err.to_string()))?;
    url.query_pairs_mut()
        .append_pair("q", &request.query)
        .append_pair("source", "web");

    if request.page > 1 {
        url.query_pairs_mut()
            .append_pair("offset", &(request.page - 1).to_string());
    }
    if let Some(time_range) = request.time_range {
        url.query_pairs_mut().append_pair("tf", time_range.brave());
    }

    let country = locale_region(&request.locale).to_ascii_lowercase();
    let ui_lang = request.locale.to_ascii_lowercase();
    let html = client
        .get(url)
        .header(ACCEPT, "text/html,application/xhtml+xml")
        .header(ACCEPT_LANGUAGE, accept_language(&request.locale))
        .header(
            COOKIE,
            format!(
                "safesearch={}; useLocation=0; summarizer=0; country={country}; ui_lang={ui_lang}",
                request.safe.brave_cookie()
            ),
        )
        .send()
        .await
        .map_err(upstream_error)?
        .error_for_status()
        .map_err(upstream_error)?
        .text()
        .await
        .map_err(upstream_error)?;

    let document = Html::parse_document(&html);
    let selectors = BraveSelectors::new();
    let mut results = Vec::new();

    for item in document.select(&selectors.result) {
        let Some(url) = item
            .select(&selectors.link)
            .filter_map(|link| link.value().attr("href"))
            .find(|href| absolute_http_url(href))
            .map(str::to_owned)
        else {
            continue;
        };
        let title = item
            .select(&selectors.title)
            .next()
            .map(text)
            .filter(|value| !value.is_empty())
            .unwrap_or_else(|| url.clone());
        let content = item
            .select(&selectors.content)
            .next()
            .map(text)
            .unwrap_or_default();
        let thumbnail = item
            .select(&selectors.thumbnail)
            .next()
            .and_then(|img| img.value().attr("src"))
            .map(str::to_owned);

        results.push(SearchResult {
            engine: EngineName::Brave,
            title,
            url,
            content,
            thumbnail,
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

struct BraveSelectors {
    result: Selector,
    link: Selector,
    title: Selector,
    content: Selector,
    thumbnail: Selector,
}

impl BraveSelectors {
    fn new() -> Self {
        Self {
            result: selector("div.snippet"),
            link: selector("a[href]"),
            title: selector("div.title"),
            content: selector("div.content"),
            thumbnail: selector("a.thumbnail img, img"),
        }
    }
}
