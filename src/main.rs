mod engines;

use std::{
    collections::{HashMap, HashSet},
    env,
    net::SocketAddr,
    sync::Arc,
    time::{Duration, Instant},
};

use axum::{
    Json, Router,
    extract::{Query, State},
    http::StatusCode,
    response::{IntoResponse, Response},
    routing::get,
};
use futures_util::{StreamExt, stream::FuturesUnordered};
use reqwest::Client;
use serde::{Deserialize, Serialize};
use tokio::sync::RwLock;

#[derive(Clone)]
struct AppState {
    client: Client,
    cache: Arc<RwLock<MemoryCache>>,
    config: Arc<Config>,
}

#[derive(Clone)]
pub(crate) struct Config {
    bind: SocketAddr,
    cache_ttl: Duration,
    cache_max_entries: usize,
    request_timeout: Duration,
    pub(crate) max_results_per_engine: usize,
    user_agent: String,
}

#[derive(Default)]
struct MemoryCache {
    max_entries: usize,
    ttl: Duration,
    entries: HashMap<String, CacheEntry>,
}

struct CacheEntry {
    inserted_at: Instant,
    response: SearchResponse,
}

#[derive(Debug, Deserialize)]
struct SearchQuery {
    q: String,
    engines: Option<String>,
    page: Option<u32>,
    locale: Option<String>,
    safe: Option<String>,
    time_range: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
struct SearchResponse {
    query: String,
    page: u32,
    engines: Vec<EngineName>,
    cached: bool,
    elapsed_ms: u128,
    results: Vec<SearchResult>,
    errors: Vec<SearchError>,
}

#[derive(Clone, Debug, Serialize)]
pub(crate) struct SearchResult {
    pub(crate) engine: EngineName,
    pub(crate) title: String,
    pub(crate) url: String,
    pub(crate) content: String,
    pub(crate) thumbnail: Option<String>,
}

#[derive(Clone, Debug, Serialize)]
struct SearchError {
    engine: EngineName,
    error: String,
}

#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq, Serialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum EngineName {
    Brave,
    Duckduckgo,
}

impl EngineName {
    fn parse(value: &str) -> Option<Self> {
        match value.trim().to_ascii_lowercase().as_str() {
            "brave" => Some(Self::Brave),
            "duckduckgo" | "ddg" => Some(Self::Duckduckgo),
            _ => None,
        }
    }

    pub(crate) fn as_str(self) -> &'static str {
        match self {
            Self::Brave => "brave",
            Self::Duckduckgo => "duckduckgo",
        }
    }
}

#[derive(Debug)]
pub(crate) enum SearchFailure {
    BadRequest(String),
    Upstream(String),
}

impl std::fmt::Display for SearchFailure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::BadRequest(message) | Self::Upstream(message) => f.write_str(message),
        }
    }
}

impl IntoResponse for SearchFailure {
    fn into_response(self) -> Response {
        let status = match self {
            Self::BadRequest(_) => StatusCode::BAD_REQUEST,
            Self::Upstream(_) => StatusCode::BAD_GATEWAY,
        };
        (status, self.to_string()).into_response()
    }
}

#[tokio::main]
async fn main() -> Result<(), Box<dyn std::error::Error>> {
    tracing_subscriber::fmt()
        .with_env_filter(
            tracing_subscriber::EnvFilter::try_from_default_env()
                .unwrap_or_else(|_| "saachi=info,tower_http=info".into()),
        )
        .compact()
        .init();

    let config = Arc::new(Config::from_env()?);
    let client = Client::builder()
        .user_agent(config.user_agent.clone())
        .timeout(config.request_timeout)
        .pool_idle_timeout(Duration::from_secs(30))
        .pool_max_idle_per_host(1)
        .build()?;

    let state = AppState {
        client,
        cache: Arc::new(RwLock::new(MemoryCache::new(
            config.cache_max_entries,
            config.cache_ttl,
        ))),
        config: config.clone(),
    };

    let app = Router::new()
        .route("/healthz", get(healthz))
        .route("/search", get(search))
        .with_state(state);

    let listener = tokio::net::TcpListener::bind(config.bind).await?;
    tracing::info!("listening on http://{}", config.bind);
    axum::serve(listener, app)
        .with_graceful_shutdown(shutdown_signal())
        .await?;

    Ok(())
}

async fn shutdown_signal() {
    let _ = tokio::signal::ctrl_c().await;
}

async fn healthz() -> &'static str {
    "ok"
}

async fn search(
    State(state): State<AppState>,
    Query(query): Query<SearchQuery>,
) -> Result<Json<SearchResponse>, SearchFailure> {
    let start = Instant::now();
    let request = NormalizedSearch::from_query(query)?;
    let cache_key = request.cache_key();

    if let Some(mut cached) = state.cache.write().await.get(&cache_key) {
        cached.cached = true;
        cached.elapsed_ms = start.elapsed().as_millis();
        return Ok(Json(cached));
    }

    let mut tasks = FuturesUnordered::new();
    for engine in request.engines.iter().copied() {
        let client = state.client.clone();
        let config = state.config.clone();
        let req = request.clone();
        let engine_impl = engines::get_engine(engine);
        tasks.push(async move {
            let outcome = engine_impl.search(&client, &config, &req).await;
            (engine, outcome)
        });
    }

    let mut results = Vec::new();
    let mut errors = Vec::new();

    while let Some((engine, outcome)) = tasks.next().await {
        match outcome {
            Ok(mut engine_results) => results.append(&mut engine_results),
            Err(err) => errors.push(SearchError {
                engine,
                error: err.to_string(),
            }),
        }
    }

    dedupe_results(&mut results);
    results.sort_by_key(|result| {
        request
            .engines
            .iter()
            .position(|engine| *engine == result.engine)
            .unwrap_or(usize::MAX)
    });

    let response = SearchResponse {
        query: request.query.clone(),
        page: request.page,
        engines: request.engines.clone(),
        cached: false,
        elapsed_ms: start.elapsed().as_millis(),
        results,
        errors,
    };

    state
        .cache
        .write()
        .await
        .insert(cache_key, response.clone());
    Ok(Json(response))
}

#[derive(Clone)]
pub(crate) struct NormalizedSearch {
    pub(crate) query: String,
    engines: Vec<EngineName>,
    pub(crate) page: u32,
    pub(crate) locale: String,
    pub(crate) safe: SafeSearch,
    pub(crate) time_range: Option<TimeRange>,
}

impl NormalizedSearch {
    fn from_query(query: SearchQuery) -> Result<Self, SearchFailure> {
        let q = query.q.trim().to_owned();
        if q.is_empty() {
            return Err(SearchFailure::BadRequest("missing q".to_owned()));
        }

        let page = query.page.unwrap_or(1).clamp(1, 10);
        let engines = parse_engines(query.engines.as_deref())?;
        let locale = query.locale.unwrap_or_else(|| "en-US".to_owned());
        let safe = SafeSearch::parse(query.safe.as_deref().unwrap_or("moderate"))?;
        let time_range = query
            .time_range
            .as_deref()
            .map(TimeRange::parse)
            .transpose()?;

        Ok(Self {
            query: q,
            engines,
            page,
            locale,
            safe,
            time_range,
        })
    }

    fn cache_key(&self) -> String {
        let engines = self
            .engines
            .iter()
            .map(|engine| engine.as_str())
            .collect::<Vec<_>>()
            .join(",");
        format!(
            "{}\n{}\n{}\n{}\n{}\n{}",
            self.query,
            engines,
            self.page,
            self.locale,
            self.safe.as_str(),
            self.time_range.map(|range| range.as_str()).unwrap_or("any")
        )
    }
}

#[derive(Clone, Copy)]
pub(crate) enum SafeSearch {
    Off,
    Moderate,
    Strict,
}

impl SafeSearch {
    fn parse(value: &str) -> Result<Self, SearchFailure> {
        match value.trim().to_ascii_lowercase().as_str() {
            "0" | "off" | "none" => Ok(Self::Off),
            "1" | "moderate" | "medium" => Ok(Self::Moderate),
            "2" | "strict" | "high" => Ok(Self::Strict),
            other => Err(SearchFailure::BadRequest(format!(
                "unsupported safe value: {other}"
            ))),
        }
    }

    fn as_str(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Moderate => "moderate",
            Self::Strict => "strict",
        }
    }

    pub(crate) fn brave_cookie(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Moderate => "moderate",
            Self::Strict => "strict",
        }
    }
}

#[derive(Clone, Copy)]
pub(crate) enum TimeRange {
    Day,
    Week,
    Month,
    Year,
}

impl TimeRange {
    fn parse(value: &str) -> Result<Self, SearchFailure> {
        match value.trim().to_ascii_lowercase().as_str() {
            "day" | "d" => Ok(Self::Day),
            "week" | "w" => Ok(Self::Week),
            "month" | "m" => Ok(Self::Month),
            "year" | "y" => Ok(Self::Year),
            other => Err(SearchFailure::BadRequest(format!(
                "unsupported time_range value: {other}"
            ))),
        }
    }

    fn as_str(self) -> &'static str {
        match self {
            Self::Day => "day",
            Self::Week => "week",
            Self::Month => "month",
            Self::Year => "year",
        }
    }

    pub(crate) fn brave(self) -> &'static str {
        match self {
            Self::Day => "pd",
            Self::Week => "pw",
            Self::Month => "pm",
            Self::Year => "py",
        }
    }

    pub(crate) fn duckduckgo(self) -> &'static str {
        match self {
            Self::Day => "d",
            Self::Week => "w",
            Self::Month => "m",
            Self::Year => "y",
        }
    }
}

impl Config {
    fn from_env() -> Result<Self, Box<dyn std::error::Error>> {
        Ok(Self {
            bind: env::var("SAACHI_BIND")
                .unwrap_or_else(|_| "0.0.0.0:3000".to_owned())
                .parse()?,
            cache_ttl: Duration::from_secs(env_u64("SAACHI_CACHE_TTL_SECS", 300)),
            cache_max_entries: env_usize("SAACHI_CACHE_MAX_ENTRIES", 256),
            request_timeout: Duration::from_secs(env_u64("SAACHI_REQUEST_TIMEOUT_SECS", 8)),
            max_results_per_engine: env_usize("SAACHI_MAX_RESULTS_PER_ENGINE", 10),
            user_agent: env::var("SAACHI_USER_AGENT").unwrap_or_else(|_| {
                "Mozilla/5.0 (X11; Linux x86_64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/124.0 Safari/537.36".to_owned()
            }),
        })
    }
}

impl MemoryCache {
    fn new(max_entries: usize, ttl: Duration) -> Self {
        Self {
            max_entries,
            ttl,
            entries: HashMap::new(),
        }
    }

    fn get(&mut self, key: &str) -> Option<SearchResponse> {
        self.prune_expired();
        self.entries.get(key).map(|entry| entry.response.clone())
    }

    fn insert(&mut self, key: String, response: SearchResponse) {
        if self.max_entries == 0 || self.ttl.is_zero() {
            return;
        }

        self.prune_expired();
        while self.entries.len() >= self.max_entries {
            if let Some(oldest_key) = self.oldest_key() {
                self.entries.remove(&oldest_key);
            } else {
                break;
            }
        }

        self.entries.insert(
            key,
            CacheEntry {
                inserted_at: Instant::now(),
                response,
            },
        );
    }

    fn prune_expired(&mut self) {
        let ttl = self.ttl;
        self.entries
            .retain(|_, entry| entry.inserted_at.elapsed() < ttl);
    }

    fn oldest_key(&self) -> Option<String> {
        self.entries
            .iter()
            .min_by_key(|(_, entry)| entry.inserted_at)
            .map(|(key, _)| key.clone())
    }
}

fn parse_engines(input: Option<&str>) -> Result<Vec<EngineName>, SearchFailure> {
    let Some(input) = input else {
        return Ok(vec![EngineName::Brave, EngineName::Duckduckgo]);
    };

    let mut seen = HashSet::new();
    let mut engines = Vec::new();
    for raw in input.split(',') {
        let engine = EngineName::parse(raw).ok_or_else(|| {
            SearchFailure::BadRequest(format!("unsupported engine: {}", raw.trim()))
        })?;
        if seen.insert(engine) {
            engines.push(engine);
        }
    }

    if engines.is_empty() {
        return Err(SearchFailure::BadRequest("no engines selected".to_owned()));
    }

    Ok(engines)
}

fn dedupe_results(results: &mut Vec<SearchResult>) {
    let mut seen = HashSet::new();
    results.retain(|result| seen.insert(normalized_url_key(&result.url)));
}

fn normalized_url_key(value: &str) -> String {
    url::Url::parse(value)
        .map(|mut url| {
            url.set_fragment(None);
            url.to_string()
        })
        .unwrap_or_else(|_| value.to_owned())
}

fn env_u64(name: &str, default: u64) -> u64 {
    env::var(name)
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(default)
}

fn env_usize(name: &str, default: usize) -> usize {
    env::var(name)
        .ok()
        .and_then(|value| value.parse().ok())
        .unwrap_or(default)
}
