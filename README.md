# saachi

Small JSON-only metasearch service for edge devices. It uses Axum, in-memory TTL
cache, and direct HTML/no-JS scraping adapters inspired by SearXNG for Brave and
DuckDuckGo.

## Run

```sh
cargo run --release
```

Default bind address is `0.0.0.0:3000`.

## API

```http
GET /healthz
GET /search?q=rust+axum
```

Optional query parameters:

- `engines`: comma-separated `brave,duckduckgo`
- `page`: `1` to `10`
- `locale`: default `en-US`
- `safe`: `off`, `moderate`, or `strict`
- `time_range`: `day`, `week`, `month`, or `year`

Response shape:

```json
{
  "query": "rust axum",
  "page": 1,
  "engines": ["brave", "duckduckgo"],
  "cached": false,
  "elapsed_ms": 123,
  "results": [
    {
      "engine": "brave",
      "title": "Example",
      "url": "https://example.com/",
      "content": "Snippet",
      "thumbnail": null
    }
  ],
  "errors": []
}
```

## Configuration

- `SAACHI_BIND`: bind address, default `0.0.0.0:3000`
- `SAACHI_CACHE_TTL_SECS`: cache TTL, default `300`
- `SAACHI_CACHE_MAX_ENTRIES`: max in-memory entries, default `256`
- `SAACHI_REQUEST_TIMEOUT_SECS`: upstream timeout, default `8`
- `SAACHI_MAX_RESULTS_PER_ENGINE`: per-engine result cap, default `10`
- `SAACHI_USER_AGENT`: upstream User-Agent override
