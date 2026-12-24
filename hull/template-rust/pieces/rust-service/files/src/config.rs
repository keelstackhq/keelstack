//! Service configuration: environment variables, read once at boot.

use std::net::SocketAddr;
use std::time::Duration;

const DEFAULT_PORT: u16 = 8080;
const DEFAULT_TIMEOUT_SECS: u64 = 30;

/// Settings read from the environment.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Config {
    /// Port to listen on (`PORT`, default 8080).
    pub port: u16,
    /// Time limit per request (`REQUEST_TIMEOUT_SECS`, default 30).
    pub request_timeout: Duration,
}

impl Config {
    /// Reads the process environment.
    pub fn from_env() -> Result<Self, String> {
        Self::from_lookup(|key| std::env::var(key).ok())
    }

    /// Reads settings through `lookup`, so tests never touch the process environment.
    pub fn from_lookup(lookup: impl Fn(&str) -> Option<String>) -> Result<Self, String> {
        let port = match lookup("PORT") {
            None => DEFAULT_PORT,
            Some(v) => v
                .parse()
                .map_err(|_| format!("PORT must be a number from 0 to 65535, got {v:?}"))?,
        };
        let request_timeout = match lookup("REQUEST_TIMEOUT_SECS") {
            None => DEFAULT_TIMEOUT_SECS,
            Some(v) => v.parse().ok().filter(|s| *s > 0).ok_or_else(|| {
                format!("REQUEST_TIMEOUT_SECS must be a whole number above 0, got {v:?}")
            })?,
        };
        Ok(Self {
            port,
            request_timeout: Duration::from_secs(request_timeout),
        })
    }

    /// Address to bind: all interfaces, so the platform proxy can reach it.
    #[must_use]
    pub fn bind_addr(&self) -> SocketAddr {
        SocketAddr::from(([0, 0, 0, 0], self.port))
    }
}

#[cfg(test)]
mod tests {
    use super::Config;

    #[test]
    fn port_defaults_to_8080() {
        let config = Config::from_lookup(|_| None).unwrap();
        assert_eq!(config.port, 8080);
        assert_eq!(config.bind_addr().to_string(), "0.0.0.0:8080");
    }

    #[test]
    fn port_is_read_from_the_lookup() {
        let config = Config::from_lookup(|k| (k == "PORT").then(|| "9090".to_owned())).unwrap();
        assert_eq!(config.port, 9090);
    }

    #[test]
    fn the_request_timeout_has_a_default_and_an_override() {
        let none = Config::from_lookup(|_| None).unwrap();
        assert_eq!(none.request_timeout.as_secs(), 30);
        let set = |v: &'static str| {
            Config::from_lookup(move |k| (k == "REQUEST_TIMEOUT_SECS").then(|| v.to_owned()))
        };
        assert_eq!(set("5").unwrap().request_timeout.as_secs(), 5);
        assert!(set("0").unwrap_err().contains("REQUEST_TIMEOUT_SECS"));
    }

    #[test]
    fn a_bad_port_says_what_to_fix() {
        let err = Config::from_lookup(|_| Some("eighty".to_owned())).unwrap_err();
        assert!(err.contains("PORT"), "{err}");
    }
}
