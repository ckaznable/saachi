use std::{future::Future, pin::Pin};

use reqwest::Client;
use scraper::{ElementRef, Selector};
use tracing::warn;
use url::Url;

use crate::{Config, EngineName, NormalizedSearch, SearchFailure, SearchResult};

pub(crate) trait SearchEngine: Send + Sync {
    fn name(&self) -> EngineName;

    fn search<'a>(
        &'a self,
        client: &'a Client,
        config: &'a Config,
        request: &'a NormalizedSearch,
    ) -> Pin<Box<dyn Future<Output = Result<Vec<SearchResult>, SearchFailure>> + Send + 'a>>;
}

mod brave;
mod duckduckgo;

pub(crate) fn get_engine(engine: EngineName) -> &'static dyn SearchEngine {
    match engine {
        EngineName::Brave => &brave::ENGINE,
        EngineName::Duckduckgo => &duckduckgo::ENGINE,
    }
}

pub(crate) fn selector(pattern: &str) -> Selector {
    Selector::parse(pattern).unwrap_or_else(|err| panic!("invalid selector {pattern}: {err:?}"))
}

pub(crate) fn text(element: ElementRef<'_>) -> String {
    element
        .text()
        .map(str::trim)
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

pub(crate) fn absolute_http_url(value: &str) -> bool {
    Url::parse(value)
        .map(|url| matches!(url.scheme(), "http" | "https") && url.host_str().is_some())
        .unwrap_or(false)
}

pub(crate) fn upstream_error(err: reqwest::Error) -> SearchFailure {
    warn!(%err, "upstream request failed");
    SearchFailure::Upstream(err.to_string())
}

pub(crate) fn locale_parts(locale: &str) -> (String, String) {
    let mut parts = locale.split(['-', '_']);
    let language = parts
        .next()
        .filter(|value| !value.is_empty())
        .unwrap_or("en");
    let region = parts
        .next()
        .filter(|value| !value.is_empty())
        .unwrap_or("US");
    (language.to_ascii_lowercase(), region.to_ascii_uppercase())
}

pub(crate) fn locale_region(locale: &str) -> String {
    locale_parts(locale).1
}

pub(crate) fn duckduckgo_region(locale: &str) -> String {
    let (language, region) = locale_parts(locale);
    if language == "all" {
        "wt-wt".to_owned()
    } else {
        format!("{language}-{region}").to_ascii_lowercase()
    }
}

pub(crate) fn accept_language(locale: &str) -> String {
    let (language, region) = locale_parts(locale);
    format!("{language}-{region},{language};q=0.8,en;q=0.5")
}
