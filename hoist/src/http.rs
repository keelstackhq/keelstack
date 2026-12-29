//! The only module that talks to the network. Reads use `get_json`/`get_all`; writes use
//! `send_json` (or `send_bytes` for raw bodies). Errors and logs never carry headers, tokens or
//! request bodies.

use crate::auth::Secret;
use crate::cf::Cf;
use crate::error::HoistError;
use crate::timeutil::{format_rfc3339, now_secs};
use serde_json::Value;
use std::fmt;
use std::time::{Duration, Instant};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Service {
    Github,
    Cloudflare,
    /// Release asset uploads (`uploads.github.com`).
    GithubUploads,
    /// The npm registry; reads are anonymous.
    Npm,
    /// The crates.io API; every request carries [`CRATES_USER_AGENT`].
    Crates,
    /// The GitHub Actions OIDC token endpoint (`ACTIONS_ID_TOKEN_REQUEST_URL`); always built
    /// with [`Http::with_base`].
    ActionsOidc,
    /// The Search Console bridge Worker (`hoist org`, spec §16); always built with
    /// [`Http::with_base`].
    SearchConsole,
    /// The Fly.io Machines API (`hoist org`, spec §16.7).
    Fly,
    /// Google Cloud IAM (`hoist system check --live`, spec §17.5).
    Google,
}

/// crates.io answers 403 to requests without an identifying User-Agent.
pub const CRATES_USER_AGENT: &str = concat!(
    "hoist/",
    env!("CARGO_PKG_VERSION"),
    " (+https://github.com/keelstackhq/keelstack)"
);

impl Service {
    fn name(self) -> &'static str {
        match self {
            Service::Github => "GitHub",
            Service::Cloudflare => "Cloudflare",
            Service::GithubUploads => "GitHub uploads",
            Service::Npm => "npm registry",
            Service::Crates => "crates.io",
            Service::ActionsOidc => "GitHub Actions OIDC",
            Service::SearchConsole => "Search Console bridge",
            Service::Fly => "Fly.io",
            Service::Google => "Google IAM",
        }
    }

    fn base_from_env(self) -> String {
        let (var, default) = match self {
            Service::Github => ("HOIST_GITHUB_API", "https://api.github.com"),
            Service::Cloudflare => (
                "HOIST_CLOUDFLARE_API",
                "https://api.cloudflare.com/client/v4",
            ),
            Service::GithubUploads => ("HOIST_GITHUB_UPLOADS", "https://uploads.github.com"),
            Service::Npm => ("HOIST_NPM_REGISTRY", "https://registry.npmjs.org"),
            Service::Crates => ("HOIST_CRATES_API", "https://crates.io"),
            Service::Fly => ("HOIST_FLY_API", "https://api.machines.dev/v1"),
            Service::Google => ("HOIST_GOOGLE_API", "https://iam.googleapis.com"),
            Service::ActionsOidc => panic!(
                "Service::ActionsOidc has no base URL from env; build it with Http::with_base"
            ),
            Service::SearchConsole => panic!(
                "Service::SearchConsole has no base URL from env; build it with Http::with_base"
            ),
        };
        std::env::var(var)
            .ok()
            .filter(|v| !v.trim().is_empty())
            .unwrap_or_else(|| default.to_string())
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Fetched {
    Ok(Value),
    NotFound,
    /// 403 (or an exhausted rate limit): the API's own message, else the status text.
    Forbidden(String),
}

/// A write method. Reads go through `get_json` / `get_all`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Method {
    Post,
    Put,
    Patch,
    Delete,
}

impl Method {
    pub fn as_str(self) -> &'static str {
        match self {
            Method::Post => "POST",
            Method::Put => "PUT",
            Method::Patch => "PATCH",
            Method::Delete => "DELETE",
        }
    }

    /// `POST` creates and is not idempotent: it is never retried.
    fn retries(self) -> bool {
        !matches!(self, Method::Post)
    }
}

/// A successful write. `body` is `None` for 204 or an empty body.
#[derive(Debug, Clone, PartialEq)]
pub struct Written {
    pub status: u16,
    pub body: Option<Value>,
}

/// Percent-encode one URL path segment: everything except `A-Za-z0-9-._~`.
pub fn seg(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for byte in s.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                out.push(byte as char)
            }
            other => out.push_str(&format!("%{other:02X}")),
        }
    }
    out
}

/// A failed call. `Display` names the service, method and path (no query) only.
#[derive(Debug)]
pub enum HttpError {
    Transport {
        service: Service,
        method: &'static str,
        path: String,
        detail: String,
    },
    InvalidJson {
        service: Service,
        method: &'static str,
        path: String,
    },
    Status {
        service: Service,
        path: String,
        status: u16,
    },
    /// More pages than the cap, or a pager that does not advance.
    PageLimit { service: Service, path: String },
    /// `result_info.page` is not the page that was requested.
    BadPage {
        service: Service,
        path: String,
        got: u64,
        wanted: u32,
    },
    /// A `Link` target that is not on the configured API base.
    BadLink { service: Service, path: String },
    /// 401: the token is invalid or expired. Never degraded to "unknown", which would let a
    /// plan with a dead token read as in sync.
    /// `ambiguous`: see `Rejected`.
    Unauthorized { service: Service, ambiguous: bool },
    /// A request hoist refused to follow (a redirect off the API host): deliberate, not a
    /// network failure.
    Refused {
        service: Service,
        path: String,
        detail: &'static str,
    },
    /// Cloudflare's CLI gave no answer of the API ([`Http::tokens_through`]). `ambiguous`: see
    /// `Rejected`.
    Cf { detail: String, ambiguous: bool },
    /// A write the API refused (4xx/5xx other than 401). `message` is the API's own message,
    /// never the request body. `ambiguous`: an earlier attempt of the same call got no clear
    /// answer (a transport error, 502, 503 or 504), so it may have taken effect all the same.
    Rejected {
        service: Service,
        method: Method,
        path: String,
        status: u16,
        message: String,
        ambiguous: bool,
    },
}

impl fmt::Display for HttpError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            HttpError::Unauthorized { service, .. } => write!(
                f,
                "{} rejected the token (401); check {}",
                service.name(),
                match service {
                    Service::Github | Service::GithubUploads => "GITHUB_TOKEN/GH_TOKEN",
                    Service::Cloudflare => "CLOUDFLARE_API_TOKEN",
                    Service::Npm | Service::Crates => "the registry credentials",
                    Service::ActionsOidc =>
                        "ACTIONS_ID_TOKEN_REQUEST_TOKEN (the job needs `permissions: id-token: write`)",
                    Service::Fly => "FLY_API_TOKEN",
                    Service::Google => "GOOGLE_OAUTH_ACCESS_TOKEN",
                    Service::SearchConsole => "HOIST_SEARCH_CONSOLE_TOKEN",
                }
            ),
            HttpError::Cf { detail, .. } => f.write_str(detail),
            HttpError::PageLimit { service, path } => write!(
                f,
                "{} pagination for GET {} did not finish within the page limit; refusing to \
                 return a partial list",
                service.name(),
                bare(path)
            ),
            HttpError::BadLink { service, path } => write!(
                f,
                "{} sent a pagination link outside the API base for GET {}",
                service.name(),
                bare(path)
            ),
            HttpError::Refused {
                service,
                path,
                detail,
            } => write!(f, "{} GET {}: {detail}", service.name(), bare(path)),
            HttpError::Transport {
                service,
                method,
                path,
                detail,
            } => write!(
                f,
                "{} request {method} {} failed: {detail}. Check your network and the API base URL",
                service.name(),
                bare(path)
            ),
            HttpError::InvalidJson {
                service,
                method,
                path,
            } => write!(
                f,
                "{} returned invalid JSON for {method} {}",
                service.name(),
                bare(path)
            ),
            HttpError::Rejected {
                service,
                method,
                path,
                status,
                message,
                ambiguous,
            } => write!(
                f,
                "{} rejected {} {} ({status}): {message}{}",
                service.name(),
                method.as_str(),
                bare(path),
                match ambiguous {
                    true => " (an earlier attempt got no clear answer and may have taken effect)",
                    false => "",
                }
            ),
            HttpError::BadPage {
                service,
                path,
                got,
                wanted,
            } => write!(
                f,
                "{} returned page {got} when page {wanted} was requested for GET {}",
                service.name(),
                bare(path)
            ),
            HttpError::Status {
                service,
                path,
                status,
            } => write!(
                f,
                "{} returned unexpected status {status} for GET {}",
                service.name(),
                bare(path)
            ),
        }
    }
}

impl std::error::Error for HttpError {}

impl HttpError {
    /// Whether the write this error ends may have taken effect all the same: a transport error, a
    /// 2xx with an unreadable body, or any status that is not a 4xx. A 4xx is a definite refusal,
    /// unless an earlier attempt of the call may have landed. A failed read writes nothing.
    pub fn is_ambiguous(&self) -> bool {
        match self {
            HttpError::Transport { method, .. } | HttpError::InvalidJson { method, .. } => {
                *method != "GET"
            }
            HttpError::Rejected {
                status, ambiguous, ..
            } => *ambiguous || !(400..500).contains(status),
            HttpError::Unauthorized { ambiguous, .. } | HttpError::Cf { ambiguous, .. } => {
                *ambiguous
            }
            HttpError::Status { .. }
            | HttpError::PageLimit { .. }
            | HttpError::BadPage { .. }
            | HttpError::BadLink { .. }
            | HttpError::Refused { .. } => false,
        }
    }
}

impl From<HttpError> for HoistError {
    fn from(err: HttpError) -> Self {
        HoistError::Network(err.to_string())
    }
}

/// Why `get_same_origin` stopped: a redirect it refused, or a failed request.
enum SameOrigin {
    Refused(&'static str),
    Ureq(ureq::Error),
}

struct Response {
    status: u16,
    body: Vec<u8>,
    link_next: Option<String>,
    retry_after: Option<u64>,
    /// `x-ratelimit-remaining` and `x-ratelimit-reset` (Unix seconds).
    rate_remaining: Option<u64>,
    rate_reset: Option<i64>,
    /// The one response header a caller asked for (`get_json_header`); never logged.
    wanted: Option<String>,
}

impl Response {
    fn rate_limited(&self) -> bool {
        self.status == 429
            || (self.status == 403
                && (self.retry_after.is_some() || self.rate_remaining == Some(0)))
    }

    /// Seconds the server asks to wait: `Retry-After`, else the time to the rate-limit reset
    /// (not while requests remain: that reset is of a limit that was not hit).
    fn wait_secs(&self, now: i64) -> Option<u64> {
        let reset = || {
            let at = self.rate_reset.filter(|_| {
                self.rate_limited() && self.rate_remaining.is_none_or(|left| left == 0)
            })?;
            Some(u64::try_from(at.saturating_sub(now)).unwrap_or(0).max(1))
        };
        self.retry_after.or_else(reset)
    }
}

/// The last response of a call.
struct Answer {
    resp: Response,
    /// An earlier attempt may have taken effect (see `HttpError::Rejected`).
    ambiguous: bool,
    /// When to try again, for a wait too long to sit out (RFC 3339).
    until: Option<String>,
}

pub struct Http {
    service: Service,
    token: Secret,
    base: String,
    agent: ureq::Agent,
    /// Writes never follow redirects: ureq would turn a 303 into an unauthenticated GET.
    write_agent: ureq::Agent,
    verbose: bool,
    max_sleep_ms: Option<u64>,
    max_pages: u32,
    /// Refuse a response reached through a redirect to another host (secrets-repo content).
    same_host_only: bool,
    /// A response header to keep (`get_json_header`).
    want: Option<String>,
    /// Who makes the calls about API tokens (`tokens_through`).
    cf: Option<Cf>,
}

/// The one agent configuration: status codes are data, TLS is validated against the platform
/// roots (rustls, no OpenSSL).
fn build_agent(follow_redirects: bool) -> ureq::Agent {
    let max_redirects = if follow_redirects { 10 } else { 0 };
    ureq::Agent::config_builder()
        .max_redirects(max_redirects)
        .max_redirects_will_error(false)
        .http_status_as_error(false)
        .tls_config(
            ureq::tls::TlsConfig::builder()
                .root_certs(ureq::tls::RootCerts::PlatformVerifier)
                .build(),
        )
        .timeout_connect(Some(Duration::from_secs(10)))
        .timeout_recv_response(Some(Duration::from_secs(30)))
        .timeout_recv_body(Some(Duration::from_secs(30)))
        .build()
        .into()
}

/// Anonymous GET of a public URL (a deployed site); returns the final status code. No
/// `Authorization` header is ever sent, so no token can reach these hosts. The error is a
/// short description without the URL query or any header.
pub fn probe(url: &str) -> Result<u16, String> {
    build_agent(true)
        .get(url)
        .header("User-Agent", concat!("hoist/", env!("CARGO_PKG_VERSION")))
        .call()
        .map(|r| r.status().as_u16())
        .map_err(|e| e.to_string())
}

/// Anonymous GET of a public URL; status and the first 64 KiB of the body (a health check).
/// No `Authorization` header is sent. The error is a short description without the URL query.
pub fn fetch(url: &str) -> Result<(u16, String), String> {
    use std::io::Read;
    let resp = build_agent(true)
        .get(url)
        .header("User-Agent", concat!("hoist/", env!("CARGO_PKG_VERSION")))
        .call()
        .map_err(|e| e.to_string())?;
    let status = resp.status().as_u16();
    let mut buf = Vec::new();
    resp.into_body()
        .into_reader()
        .take(65_536)
        .read_to_end(&mut buf)
        .map_err(|e| e.to_string())?;
    Ok((status, String::from_utf8_lossy(&buf).into_owned()))
}

const MAX_ATTEMPTS: u32 = 3;
const JSON: &str = "application/json";
/// A longer wait is not slept: the call fails at once and names the time.
const MAX_RETRY_AFTER_SECS: u64 = 60;
/// Pause before the second attempt after a transport error or 502/503/504; doubled for the third.
const BACKOFF_MS: u64 = 500;

impl Http {
    /// Base URL from `HOIST_GITHUB_API`, `HOIST_CLOUDFLARE_API`, `HOIST_GITHUB_UPLOADS`,
    /// `HOIST_NPM_REGISTRY` or `HOIST_CRATES_API`; sleep cap from
    /// `HOIST_MAX_SLEEP_MS`.
    pub fn new(service: Service, token: Secret) -> Http {
        let mut http = Http::with_base(service, token, &service.base_from_env());
        http.max_sleep_ms = std::env::var("HOIST_MAX_SLEEP_MS")
            .ok()
            .and_then(|v| v.trim().parse().ok());
        http
    }

    pub fn with_base(service: Service, token: Secret, base: &str) -> Http {
        Http {
            service,
            token,
            base: base.trim_end_matches('/').to_string(),
            agent: build_agent(true),
            write_agent: build_agent(false),
            verbose: false,
            max_sleep_ms: None,
            max_pages: 1000,
            same_host_only: false,
            want: None,
            cf: None,
        }
    }

    /// A client for the same service and base as `other`, with its sleep cap, page cap and
    /// verbosity, but another token (e.g. a freshly minted one).
    pub fn with_base_like(other: &Http, token: Secret) -> Http {
        let mut http = Http::with_base(other.service, token, &other.base);
        http.max_sleep_ms = other.max_sleep_ms;
        http.max_pages = other.max_pages;
        http.verbose = other.verbose;
        http
    }

    /// Sleep `secs` seconds, capped like a rate-limit sleep (`HOIST_MAX_SLEEP_MS`).
    /// The token behind this client, for handing to a child process through its environment.
    pub(crate) fn token(&self) -> &Secret {
        &self.token
    }

    pub fn pause(&self, secs: u64) {
        self.sleep(secs);
    }

    /// A GitHub App installation token (`ghs_…`, e.g. from actions/create-github-app-token): its
    /// repository read does not prove admin, so the admin preflight takes another route.
    pub fn app_installation(&self) -> bool {
        matches!(self.service, Service::Github) && self.token.expose().starts_with("ghs_")
    }

    /// Log `GET <path> <status> <ms>` to stderr for every request.
    pub fn verbose(mut self, on: bool) -> Http {
        self.verbose = on;
        self
    }

    /// Cloudflare only: list, create and delete API tokens with the owner's sign-in in `cf` and not
    /// with this client's token. Every other call stays as it is.
    pub fn tokens_through(mut self, cf: Cf) -> Http {
        self.cf = Some(cf);
        self
    }

    /// Upper bound on a rate-limit sleep, in milliseconds (tests use 0).
    pub fn max_sleep_ms(mut self, ms: u64) -> Http {
        self.max_sleep_ms = Some(ms);
        self
    }

    /// GETs follow only redirects that keep the base's scheme, host and port (with the token,
    /// e.g. a renamed repo's 301); a redirect anywhere else fails without being requested.
    pub fn same_host_only(mut self) -> Http {
        self.same_host_only = true;
        self
    }

    /// Cap on pages followed by `get_all` (default 1000); hitting it is an error.
    pub fn max_pages(mut self, n: u32) -> Http {
        self.max_pages = n;
        self
    }

    /// `get_json`, also returning response header `name` of the successful response (e.g.
    /// GitHub's `github-authentication-token-expiration`). The header is never logged.
    pub fn get_json_header(
        &self,
        path: &str,
        name: &str,
    ) -> Result<(Fetched, Option<String>), HttpError> {
        let mut http = Http::with_base_like(self, self.token.clone());
        http.same_host_only = self.same_host_only;
        http.want = Some(name.to_ascii_lowercase());
        match http.fetch(path)? {
            Err(fetched) => Ok((fetched, None)),
            Ok(resp) => Ok((Fetched::Ok(http.parse(path, &resp.body)?), resp.wanted)),
        }
    }

    pub fn get_json(&self, path: &str) -> Result<Fetched, HttpError> {
        match self.fetch(path)? {
            Err(fetched) => Ok(fetched),
            Ok(resp) => Ok(Fetched::Ok(self.parse(path, &resp.body)?)),
        }
    }

    /// All pages of a list endpoint as one JSON array. GitHub follows `Link: rel="next"`;
    /// `array_key` names the array inside an object body (else the body is the array).
    /// Cloudflare concatenates `result` across `result_info.page/total_pages`; a list without
    /// `total_pages` is read page by page until a 404, an empty page, a page shorter than
    /// `result_info.per_page` (or than the page before) or a repeated page.
    pub fn get_all(&self, path: &str, array_key: Option<&str>) -> Result<Fetched, HttpError> {
        match self.service {
            Service::Cloudflare => self.get_all_cloudflare(path),
            _ => self.get_all_github(path, array_key),
        }
    }

    fn get_all_github(&self, path: &str, array_key: Option<&str>) -> Result<Fetched, HttpError> {
        let mut items = Vec::new();
        let mut current = with_query(path, "per_page=100");
        let mut pages = 0u32;
        loop {
            let resp = match self.fetch(&current)? {
                Err(fetched) => return Ok(fetched),
                Ok(resp) => resp,
            };
            let body = self.parse(&current, &resp.body)?;
            let page = match array_key {
                Some(key) => body.get(key).cloned(),
                None => Some(body),
            };
            match page {
                Some(Value::Array(mut more)) => items.append(&mut more),
                _ => return Err(self.invalid(&current)),
            }
            pages += 1;
            let Some(link) = resp.link_next else { break };
            if pages >= self.max_pages {
                return Err(self.page_limit(&current));
            }
            current = self.relative(&link).ok_or_else(|| HttpError::BadLink {
                service: self.service,
                path: current.clone(),
            })?;
        }
        Ok(Fetched::Ok(Value::Array(items)))
    }

    fn get_all_cloudflare(&self, path: &str) -> Result<Fetched, HttpError> {
        let mut items = Vec::new();
        let mut page = 1u32;
        let mut last: Option<Vec<Value>> = None;
        loop {
            let current = with_query(path, &format!("page={page}"));
            // Past page 1 of a list whose page count is unknown (`last` is set), a 404 means the
            // list has ended. Every other failure (403, a 5xx, a body that is no list) is what it
            // would be on page 1: unknown or an error, never a silent partial list.
            let guessing = last.is_some();
            let resp = match self.fetch(&current)? {
                Ok(resp) => resp,
                Err(Fetched::NotFound) if guessing => break,
                Err(fetched) => return Ok(fetched),
            };
            let body = self.parse(&current, &resp.body)?;
            let more = match body.get("result") {
                Some(Value::Array(more)) => more.clone(),
                _ => return Err(self.invalid(&current)),
            };
            let info = body.get("result_info");
            let at = info.and_then(|i| i.get("page")).and_then(Value::as_u64);
            let total = info
                .and_then(|i| i.get("total_pages"))
                .and_then(Value::as_u64);
            // Our own counter drives the loop; a server that does not echo the page we
            // asked for (a stuck pager) is an error, never an endless loop.
            if let Some(got) = at.filter(|&got| got != u64::from(page)) {
                return Err(HttpError::BadPage {
                    service: self.service,
                    path: current,
                    got,
                    wanted: page,
                });
            }
            // No `total_pages` (no `result_info`, or one without it): the page count is unknown,
            // so read on until a 404, an empty page, a page shorter than the last one (the last
            // page), or a page equal to the last one (an endpoint that ignores `page`).
            let per_page = info.and_then(|i| i.get("per_page")).and_then(Value::as_u64);
            let Some(total) = total else {
                if more.is_empty() || last.as_ref() == Some(&more) {
                    break;
                }
                // A page shorter than the page size the server reports, or than the page before
                // it, is the last one: no further request guesses at an end.
                let short = last.as_ref().is_some_and(|l| more.len() < l.len())
                    || per_page.is_some_and(|n| (more.len() as u64) < n);
                items.extend(more.iter().cloned());
                if short {
                    break;
                }
                last = Some(more);
                if page >= self.max_pages {
                    return Err(self.page_limit(&current));
                }
                page += 1;
                continue;
            };
            items.extend(more);
            if u64::from(page) < total {
                if page >= self.max_pages {
                    return Err(self.page_limit(&current));
                }
                page += 1;
            } else {
                break;
            }
        }
        Ok(Fetched::Ok(Value::Array(items)))
    }

    /// Turn a `Link` target into a request path: relative paths pass through, absolute URLs
    /// must stay on the configured base (the token is never sent elsewhere).
    fn relative(&self, link: &str) -> Option<String> {
        if link.starts_with('/') {
            return Some(link.to_string());
        }
        link.strip_prefix(&self.base)
            .filter(|rest| rest.starts_with('/'))
            .map(str::to_string)
    }

    fn page_limit(&self, path: &str) -> HttpError {
        HttpError::PageLimit {
            service: self.service,
            path: path.to_string(),
        }
    }

    fn invalid(&self, path: &str) -> HttpError {
        self.invalid_for("GET", path)
    }

    fn invalid_for(&self, method: &'static str, path: &str) -> HttpError {
        HttpError::InvalidJson {
            service: self.service,
            method,
            path: path.to_string(),
        }
    }

    fn parse(&self, path: &str, body: &[u8]) -> Result<Value, HttpError> {
        serde_json::from_slice(body).map_err(|_| self.invalid(path))
    }

    /// `send` with retries when `retry`: up to `MAX_ATTEMPTS`, after a transport error, a 502,
    /// 503 or 504 (a short backoff) or a rate limit (the wait the server names).
    fn exchange(
        &self,
        method: &'static str,
        path: &str,
        payload: Option<&[u8]>,
        content_type: &str,
        retry: bool,
    ) -> Result<Answer, HttpError> {
        let mut ambiguous = false;
        let mut attempt = 1;
        loop {
            let more = retry && attempt < MAX_ATTEMPTS;
            let backoff = BACKOFF_MS << (attempt - 1);
            attempt += 1;
            let resp = match self.send(method, path, payload, content_type) {
                Err(HttpError::Transport { .. }) if more => {
                    ambiguous = true;
                    self.sleep_ms(backoff);
                    continue;
                }
                sent => sent?,
            };
            let gateway = matches!(resp.status, 502..=504);
            let now = now_secs();
            let wait = resp.wait_secs(now);
            let until = wait
                .filter(|secs| *secs > MAX_RETRY_AFTER_SECS && (gateway || resp.rate_limited()))
                .map(|secs| {
                    let secs = i64::try_from(secs).unwrap_or(i64::MAX);
                    format_rfc3339(now.saturating_add(secs))
                });
            if !more || until.is_some() || !(gateway || resp.rate_limited()) {
                return Ok(Answer {
                    resp,
                    ambiguous,
                    until,
                });
            }
            ambiguous |= gateway;
            match wait {
                Some(secs) => self.sleep(secs),
                None if gateway => self.sleep_ms(backoff),
                None => self.sleep(1),
            }
        }
    }

    /// One logical GET, retried. `Err(fetched)` is a non-success outcome that callers return as is.
    fn fetch(&self, path: &str) -> Result<Result<Response, Fetched>, HttpError> {
        let Answer { resp, until, .. } = self.exchange("GET", path, None, JSON, true)?;
        if resp.rate_limited() {
            return Ok(Err(Fetched::Forbidden(rate_limited(until.as_deref()))));
        }
        match resp.status {
            200..=299 => Ok(Ok(resp)),
            404 => Ok(Err(Fetched::NotFound)),
            401 => Err(HttpError::Unauthorized {
                service: self.service,
                ambiguous: false,
            }),
            403 => Ok(Err(Fetched::Forbidden(hint(&resp.body, 403)))),
            status => Err(HttpError::Status {
                service: self.service,
                path: path.to_string(),
                status,
            }),
        }
    }

    /// A redirect off the API host; the one refusal a moved or renamed repo explains.
    const ANOTHER_HOST: &'static str = "redirected to another host; refused; if the repo moved or was renamed, update its owner/name";

    /// GET `url` without automatic redirects. Up to 5 redirects are followed, with the token,
    /// only while they keep the base's scheme, host and port; any other is refused unrequested.
    fn get_same_origin(&self, url: &str) -> Result<ureq::http::Response<ureq::Body>, SameOrigin> {
        use ureq::http::Uri;
        let bad = SameOrigin::Refused;
        let origin = |u: &Uri| (u.scheme().cloned(), u.authority().cloned());
        let base: Uri = self
            .base
            .parse()
            .map_err(|_| bad("the API base is not a URL"))?;
        let mut url: Uri = url.parse().map_err(|_| bad("not a URL"))?;
        for _ in 0..=5 {
            let started = std::time::Instant::now();
            let resp = self
                .headers(self.write_agent.get(&url.to_string()), "GET")
                .call()
                .map_err(SameOrigin::Ureq)?;
            let to = resp.headers().get("location").and_then(|l| l.to_str().ok());
            let (true, Some(to)) = (resp.status().is_redirection(), to) else {
                return Ok(resp);
            };
            if self.verbose {
                // Each hop by its path: a query (`?ref=`) never reaches the log.
                let ms = started.elapsed().as_millis();
                let status = resp.status().as_u16().to_string();
                eprintln!("{}", log_line("GET", url.path(), &status, ms));
            }
            // A browser reads `/\host` as `//host`: another host, refused as one.
            if to.starts_with("/\\") {
                return Err(bad(Self::ANOTHER_HOST));
            }
            let to = match to {
                // `//host/...` is a network-path reference: another host, scheme kept.
                _ if to.starts_with("//") => {
                    format!("{}:{to}", base.scheme_str().unwrap_or("https"))
                }
                _ if to.starts_with('/') => format!(
                    "{}://{}{to}",
                    base.scheme_str().unwrap_or("https"),
                    url.authority().map_or("", |a| a.as_str())
                ),
                _ => to.to_string(),
            };
            url = to
                .parse()
                .map_err(|_| bad("redirected to an invalid URL; refused"))?;
            if origin(&url) != origin(&base) {
                return Err(bad(Self::ANOTHER_HOST));
            }
        }
        Err(bad("too many redirects; refused"))
    }

    fn sleep(&self, retry_after_secs: u64) {
        self.sleep_ms(retry_after_secs.min(MAX_RETRY_AFTER_SECS) * 1000);
    }

    fn sleep_ms(&self, mut ms: u64) {
        if let Some(cap) = self.max_sleep_ms {
            ms = ms.min(cap);
        }
        if ms > 0 {
            std::thread::sleep(Duration::from_millis(ms));
        }
    }

    /// One write. 2xx is `Ok`; 401 is `Unauthorized`; any other failure is `Rejected`.
    /// `Put`, `Patch` and `Delete` are retried (max 3 attempts) on a transport error, a 502, 503
    /// or 504 and a rate limit; `Post` never is. [`HttpError::is_ambiguous`] says whether a failed
    /// write may have landed.
    pub fn send_json(
        &self,
        method: Method,
        path: &str,
        body: Option<&Value>,
    ) -> Result<Written, HttpError> {
        let payload = body.map(|b| serde_json::to_vec(b).expect("a JSON value serializes"));
        self.write(method, path, payload.as_deref(), JSON)
    }

    /// `DELETE` of something that must be gone: a 404 is a success when an earlier attempt of this
    /// call may have deleted it. Any other 404 stays an error.
    pub fn delete(&self, path: &str) -> Result<Written, HttpError> {
        match self.send_json(Method::Delete, path, None) {
            Err(HttpError::Rejected {
                status: 404,
                ambiguous: true,
                ..
            }) => Ok(Written {
                status: 404,
                body: None,
            }),
            sent => sent,
        }
    }

    /// One write with a raw body (a release asset), sent as `content_type`. Same rules as
    /// `send_json`: no redirects, `Post` never retried; the body never appears in errors or logs.
    pub fn send_bytes(
        &self,
        method: Method,
        path: &str,
        content_type: &str,
        bytes: &[u8],
    ) -> Result<Written, HttpError> {
        self.write(method, path, Some(bytes), content_type)
    }

    fn write(
        &self,
        method: Method,
        path: &str,
        payload: Option<&[u8]>,
        content_type: &str,
    ) -> Result<Written, HttpError> {
        let Answer {
            resp,
            ambiguous,
            until,
        } = self.exchange(
            method.as_str(),
            path,
            payload,
            content_type,
            method.retries(),
        )?;
        match resp.status {
            200..=299 => {
                let body = if resp.body.iter().all(u8::is_ascii_whitespace) {
                    None
                } else {
                    Some(
                        serde_json::from_slice(&resp.body)
                            .map_err(|_| self.invalid_for(method.as_str(), path))?,
                    )
                };
                Ok(Written {
                    status: resp.status,
                    body: if resp.status == 204 { None } else { body },
                })
            }
            401 => Err(HttpError::Unauthorized {
                service: self.service,
                ambiguous,
            }),
            status => {
                let mut message = write_message(self.service, &resp.body, status);
                if let Some(until) = &until {
                    let why = match resp.rate_limited() {
                        true => rate_limited(Some(until)),
                        false => format!("try again after {until}"),
                    };
                    message = format!("{message}; {why}");
                }
                Err(HttpError::Rejected {
                    service: self.service,
                    method,
                    path: path.to_string(),
                    status,
                    message,
                    ambiguous,
                })
            }
        }
    }

    fn headers<B>(
        &self,
        request: ureq::RequestBuilder<B>,
        method: &str,
    ) -> ureq::RequestBuilder<B> {
        let github = matches!(self.service, Service::Github | Service::GithubUploads);
        let accept = if github {
            "application/vnd.github+json"
        } else {
            "application/json"
        };
        let agent = match self.service {
            Service::Crates => CRATES_USER_AGENT,
            _ => concat!("hoist/", env!("CARGO_PKG_VERSION")),
        };
        let mut request = request.header("Accept", accept).header("User-Agent", agent);
        // An empty token means an anonymous request (registry reads).
        if !self.token.expose().is_empty() {
            // crates.io reads want the bare token, as cargo sends it (spec §16.5); the
            // trusted-publishing token revoke (a DELETE) keeps `Bearer`.
            let value = match (self.service, method) {
                (Service::Crates, "GET") => self.token.expose().to_string(),
                _ => format!("Bearer {}", self.token.expose()),
            };
            request = request.header("Authorization", value);
        }
        if github {
            request = request.header("X-GitHub-Api-Version", "2022-11-28");
        }
        request
    }

    fn send_cf(
        &self,
        cf: &Cf,
        method: &'static str,
        path: &str,
        body: Option<&[u8]>,
    ) -> Result<Response, HttpError> {
        let started = Instant::now();
        let done = cf.call(method, path, body);
        if self.verbose {
            let outcome = match &done {
                Ok((status, _)) => status.to_string(),
                Err(_) => "error".into(),
            };
            let ms = started.elapsed().as_millis();
            eprintln!("cf: {}", log_line(method, path, &outcome, ms));
        }
        let (status, body) = done.map_err(|e| HttpError::Cf {
            detail: e.why,
            ambiguous: e.maybe,
        })?;
        Ok(Response {
            status,
            body,
            link_next: None,
            retry_after: None,
            rate_remaining: None,
            rate_reset: None,
            wanted: None,
        })
    }

    fn send(
        &self,
        method: &'static str,
        path: &str,
        body: Option<&[u8]>,
        content_type: &str,
    ) -> Result<Response, HttpError> {
        if let Some(cf) = self.cf.as_ref().filter(|_| Cf::takes(method, path, body)) {
            return self.send_cf(cf, method, path, body);
        }
        let url = format!("{}{path}", self.base);
        let started = Instant::now();
        let json = |r: ureq::RequestBuilder<ureq::typestate::WithBody>| {
            let r = r.header("Content-Type", content_type);
            match body {
                Some(bytes) => r.send(bytes),
                None => r.send_empty(),
            }
        };
        let result = match method {
            "POST" => json(self.headers(self.write_agent.post(&url), "POST")),
            "PUT" => json(self.headers(self.write_agent.put(&url), "PUT")),
            "PATCH" => json(self.headers(self.write_agent.patch(&url), "PATCH")),
            "DELETE" => {
                let r = self.headers(self.write_agent.delete(&url), "DELETE");
                match body {
                    Some(_) => json(r.force_send_body()),
                    None => r.call(),
                }
            }
            _ if self.same_host_only => match self.get_same_origin(&url) {
                Ok(resp) => Ok(resp),
                Err(SameOrigin::Ureq(e)) => Err(e),
                Err(SameOrigin::Refused(detail)) => {
                    let (service, path) = (self.service, path.to_string());
                    return Err(HttpError::Refused {
                        service,
                        path,
                        detail,
                    });
                }
            },
            _ => self.headers(self.agent.get(&url), "GET").call(),
        };
        let transport = |detail: String| HttpError::Transport {
            service: self.service,
            method,
            path: path.to_string(),
            detail,
        };
        let mut response = match result {
            Ok(response) => response,
            Err(err) => {
                if self.verbose {
                    eprintln!(
                        "{}",
                        log_line(method, path, "error", started.elapsed().as_millis())
                    );
                }
                return Err(transport(err.to_string()));
            }
        };
        let status = response.status().as_u16();
        let header = |name: &str| {
            response
                .headers()
                .get(name)
                .and_then(|v| v.to_str().ok())
                .map(str::to_string)
        };
        let link_next = header("link").and_then(|v| parse_link_next(&v));
        let retry_after = header("retry-after").and_then(|v| v.trim().parse().ok());
        let rate_remaining = header("x-ratelimit-remaining").and_then(|v| v.trim().parse().ok());
        let rate_reset = header("x-ratelimit-reset").and_then(|v| v.trim().parse().ok());
        let wanted = self.want.as_deref().and_then(header);
        let body = response
            .body_mut()
            .read_to_vec()
            .map_err(|err| transport(err.to_string()))?;
        if self.verbose {
            eprintln!(
                "{}",
                log_line(
                    method,
                    path,
                    &status.to_string(),
                    started.elapsed().as_millis()
                )
            );
        }
        Ok(Response {
            status,
            body,
            link_next,
            retry_after,
            rate_remaining,
            rate_reset,
            wanted,
        })
    }
}

fn rate_limited(until: Option<&str>) -> String {
    match until {
        Some(t) => format!("rate limited until {t}; try again after that"),
        None => "rate limited".to_string(),
    }
}

/// The path without its query string (cursors and filters stay out of logs and errors).
fn bare(path: &str) -> &str {
    path.split('?').next().unwrap_or(path)
}

fn log_line(method: &str, path: &str, outcome: &str, ms: u128) -> String {
    format!("{method} {} {outcome} {ms}ms", bare(path))
}

fn with_query(path: &str, param: &str) -> String {
    let sep = if path.contains('?') { '&' } else { '?' };
    format!("{path}{sep}{param}")
}

/// Permission hint: GitHub `message`, Cloudflare `errors[0].message`, Fly.io `error`, else the
/// status text.
fn hint(body: &[u8], status: u16) -> String {
    let json: Option<Value> = serde_json::from_slice(body).ok();
    let from_body = json.as_ref().and_then(|v| {
        v.get("message")
            .and_then(Value::as_str)
            .or_else(|| {
                v.get("errors")
                    .and_then(|e| e.get(0))
                    .and_then(|e| e.get("message").or_else(|| e.get("detail")))
                    .and_then(Value::as_str)
            })
            .or_else(|| v.get("error").and_then(Value::as_str))
            .map(str::to_string)
    });
    from_body.unwrap_or_else(|| match status {
        403 => "Forbidden".to_string(),
        other => format!("status {other}"),
    })
}

/// The message of a rejected write. GitHub: `message` plus every `errors[]` entry (a string, or
/// an object with `message`, `code`, `field`), e.g. `Validation Failed: key is invalid (field
/// key, code custom)`. Never the request body. Other services: [`hint`].
fn write_message(service: Service, body: &[u8], status: u16) -> String {
    if !matches!(service, Service::Github | Service::GithubUploads) {
        return hint(body, status);
    }
    let json: Option<Value> = serde_json::from_slice(body).ok();
    let top = json
        .as_ref()
        .and_then(|v| v.get("message"))
        .and_then(Value::as_str);
    let details: Vec<String> = json
        .as_ref()
        .and_then(|v| v.get("errors"))
        .and_then(Value::as_array)
        .into_iter()
        .flatten()
        .filter_map(error_entry)
        .collect();
    match (top, details.is_empty()) {
        (Some(top), true) => top.to_string(),
        (Some(top), false) => format!("{top}: {}", details.join("; ")),
        (None, false) => details.join("; "),
        (None, true) => hint(body, status),
    }
}

fn error_entry(e: &Value) -> Option<String> {
    if let Some(s) = e.as_str() {
        return Some(s.to_string());
    }
    let text = |k: &str| e.get(k).and_then(Value::as_str).filter(|s| !s.is_empty());
    let (message, code, field) = (text("message"), text("code"), text("field"));
    let mut extra = Vec::new();
    if let Some(r) = text("resource") {
        extra.push(format!("resource {r}"));
    }
    if let Some(f) = field {
        extra.push(format!("field {f}"));
    }
    let lead = match (message, code) {
        (Some(m), c) => {
            if let Some(c) = c {
                extra.push(format!("code {c}"));
            }
            m
        }
        (None, Some(c)) => c,
        (None, None) => return None,
    };
    Some(if extra.is_empty() {
        lead.to_string()
    } else {
        format!("{lead} ({})", extra.join(", "))
    })
}

/// The `rel="next"` target of a `Link` header.
fn parse_link_next(value: &str) -> Option<String> {
    value.split(',').find_map(|part| {
        let (target, params) = part.split_once(';')?;
        let is_next = params
            .split(';')
            .any(|p| p.trim().replace(' ', "") == "rel=\"next\"");
        let target = target.trim().strip_prefix('<')?.strip_suffix('>')?;
        is_next.then(|| target.to_string())
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_wait_is_the_time_to_a_reset_that_was_hit() {
        const NOW: i64 = 1_800_000_000;
        let wait = |status, retry_after, rate_remaining, reset_in: i64| {
            let resp = Response {
                status,
                body: Vec::new(),
                link_next: None,
                retry_after,
                rate_remaining,
                rate_reset: Some(NOW + reset_in),
                wanted: None,
            };
            resp.wait_secs(NOW)
        };
        assert_eq!(wait(403, None, Some(0), 7), Some(7));
        assert_eq!(wait(429, None, None, 7), Some(7));
        assert_eq!(wait(429, None, Some(0), 3600), Some(3600));
        // A reset that just passed still waits a moment.
        assert_eq!(wait(429, None, Some(0), -5), Some(1));
        assert_eq!(wait(429, Some(2), Some(0), 7), Some(2), "Retry-After wins");
        // The reset of a limit that was not hit says nothing.
        assert_eq!(wait(429, None, Some(9), 7), None);
        assert_eq!(wait(503, None, Some(0), 7), None);
    }

    #[test]
    fn display_and_log_drop_the_query() {
        let path = || "/x?after=SECRETCURSOR".to_string();
        let service = Service::Github;
        let errors = [
            HttpError::Transport {
                service,
                method: "GET",
                path: path(),
                detail: "refused".into(),
            },
            HttpError::InvalidJson {
                service,
                method: "GET",
                path: path(),
            },
            HttpError::Status {
                service,
                path: path(),
                status: 500,
            },
            HttpError::PageLimit {
                service,
                path: path(),
            },
            HttpError::BadLink {
                service,
                path: path(),
            },
            HttpError::BadPage {
                service,
                path: path(),
                got: 1,
                wanted: 2,
            },
        ];
        for err in errors {
            let text = err.to_string();
            assert!(!text.contains("SECRETCURSOR"), "{text}");
            assert!(text.contains("GET /x"), "{text}");
        }
        assert_eq!(log_line("GET", &path(), "200", 12), "GET /x 200 12ms");
        assert_eq!(log_line("PUT", &path(), "error", 12), "PUT /x error 12ms");
        let rejected = HttpError::Rejected {
            service,
            method: Method::Put,
            path: path(),
            status: 422,
            message: "Validation Failed".into(),
            ambiguous: false,
        };
        let text = rejected.to_string();
        assert!(!text.contains("SECRETCURSOR"), "{text}");
        assert_eq!(text, "GitHub rejected PUT /x (422): Validation Failed");
        let unauthorized = HttpError::Unauthorized {
            service,
            ambiguous: false,
        };
        assert!(!unauthorized.to_string().contains("SECRETCURSOR"));
    }

    #[test]
    fn github_write_message_carries_errors_not_the_body() {
        let body = br#"{"message":"Validation Failed","errors":["plain",{"resource":"Key","code":"custom","field":"key","message":"key is invalid","value":"SECRETVALUE"},{"code":"missing_field","field":"title"}],"request":"SECRETBODY"}"#;
        let m = write_message(Service::Github, body, 422);
        assert_eq!(
            m,
            "Validation Failed: plain; key is invalid (resource Key, field key, code custom); \
             missing_field (field title)"
        );
        assert!(!m.contains("SECRET"));
        assert_eq!(
            write_message(Service::Github, br#"{"message":"nope"}"#, 422),
            "nope"
        );
        assert_eq!(
            write_message(
                Service::Cloudflare,
                br#"{"errors":[{"message":"bad"}]}"#,
                400
            ),
            "bad"
        );
    }

    #[test]
    fn link_next_is_found() {
        let header = r#"<https://x/a?page=1>; rel="prev", <https://x/a?page=3>; rel="next""#;
        assert_eq!(
            parse_link_next(header).as_deref(),
            Some("https://x/a?page=3")
        );
        assert_eq!(parse_link_next(r#"<https://x/a>; rel="last""#), None);
    }

    #[test]
    fn hint_reads_github_and_cloudflare_bodies() {
        assert_eq!(hint(br#"{"message":"nope"}"#, 403), "nope");
        assert_eq!(
            hint(br#"{"errors":[{"message":"bad scope"}]}"#, 403),
            "bad scope"
        );
        assert_eq!(hint(b"<html>", 403), "Forbidden");
    }
}

#[cfg(test)]
mod oidc_service_tests {
    use super::*;

    #[test]
    #[should_panic(expected = "Http::with_base")]
    fn actions_oidc_needs_an_explicit_base() {
        let _ = Http::new(Service::ActionsOidc, Secret::from(""));
    }
}
