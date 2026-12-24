mod common;

use common::FakeApi;
use hoist::auth::Secret;
use hoist::http::{Fetched, Http, HttpError, Method, Service, Written, seg};
use serde_json::json;

fn github(api: &FakeApi) -> Http {
    Http::with_base(Service::Github, Secret::from("tok"), &api.url()).max_sleep_ms(0)
}

#[test]
fn paginates_github_link_header() {
    let api = FakeApi::start(&[
        (
            "GET /repos/acme/x/items",
            200,
            "items_page1.json",
            &[("Link", r#"<{base}/repos/acme/x/items?page=2>; rel="next""#)],
        ),
        (
            "GET /repos/acme/x/items?page=2",
            200,
            "items_page2.json",
            &[],
        ),
    ]);
    let got = github(&api).get_all("/repos/acme/x/items", None).unwrap();
    assert_eq!(got, Fetched::Ok(json!([{"id":1},{"id":2},{"id":3}])));
    assert_eq!(api.requests().len(), 2);
}

#[test]
fn retries_after_429() {
    let api = FakeApi::start(&[
        ("GET /r", 429, "rate_limited.json", &[("Retry-After", "1")]),
        ("GET /r", 200, "empty.json", &[]),
    ]);
    let got = github(&api).get_json("/r").unwrap();
    assert_eq!(got, Fetched::Ok(json!({})));
    assert_eq!(api.requests().len(), 2);
}

#[test]
fn gives_up_after_three_rate_limited_attempts() {
    let api = FakeApi::start(&[("GET /r", 429, "rate_limited.json", &[("Retry-After", "1")])]);
    let got = github(&api).get_json("/r").unwrap();
    assert_eq!(got, Fetched::Forbidden("rate limited".into()));
    assert_eq!(api.requests().len(), 3);
}

#[test]
fn forbidden_carries_hint() {
    let api = FakeApi::start(&[("GET /r", 403, "forbidden_pat.json", &[])]);
    let got = github(&api).get_json("/r").unwrap();
    assert_eq!(
        got,
        Fetched::Forbidden("Resource not accessible by personal access token".into())
    );
    assert_eq!(api.requests().len(), 1);
}

#[test]
fn not_found_and_unauthorized_and_unmatched() {
    let api = FakeApi::start(&[
        ("GET /gone", 404, "empty.json", &[]),
        ("GET /nope", 401, "empty.json", &[]),
    ]);
    let http = github(&api);
    assert_eq!(http.get_json("/gone").unwrap(), Fetched::NotFound);
    // A rejected token is an error, never a degraded "unknown" (it would read as in sync).
    let err = http.get_json("/nope").unwrap_err();
    assert!(matches!(err, HttpError::Unauthorized { .. }), "{err:?}");
    assert_eq!(
        err.to_string(),
        "GitHub rejected the token (401); check GITHUB_TOKEN/GH_TOKEN"
    );
    assert_eq!(http.get_json("/unrouted").unwrap(), Fetched::NotFound);
    assert_eq!(api.requests().len(), 3);
}

#[test]
fn cloudflare_pages_are_concatenated_and_forbidden_hint_read() {
    let api = FakeApi::start(&[
        ("GET /accounts/a/projects", 200, "cf_page1.json", &[]),
        ("GET /accounts/a/projects?page=2", 200, "cf_page2.json", &[]),
        ("GET /bad", 403, "cf_forbidden.json", &[]),
    ]);
    let http = Http::with_base(Service::Cloudflare, Secret::from("cf"), &api.url());
    let got = http.get_all("/accounts/a/projects", None).unwrap();
    assert_eq!(
        got,
        Fetched::Ok(json!([{"name":"a"},{"name":"b"},{"name":"c"}]))
    );
    assert_eq!(
        http.get_json("/bad").unwrap(),
        Fetched::Forbidden("Authentication error".into())
    );
}

#[test]
fn sends_bearer_token() {
    let api = FakeApi::start(&[
        ("GET /a", 200, "empty.json", &[]),
        ("GET /list", 200, "items_page2.json", &[]),
    ]);
    let http = github(&api);
    http.get_json("/a").unwrap();
    http.get_all("/list", None).unwrap();
    assert!(
        api.requests()
            .iter()
            .all(|r| r.auth.as_deref() == Some("Bearer tok"))
    );
}

#[test]
fn crates_sends_the_raw_token_and_bridge_sends_bearer() {
    let api = FakeApi::start(&[("GET /a", 200, "empty.json", &[])]);
    Http::with_base(Service::Crates, Secret::from("cio-tok"), &api.url())
        .get_json("/a")
        .unwrap();
    Http::with_base(Service::SearchConsole, Secret::from("sc-tok"), &api.url())
        .get_json("/a")
        .unwrap();
    let reqs = api.requests();
    assert_eq!(reqs[0].auth.as_deref(), Some("cio-tok"));
    assert_eq!(reqs[1].auth.as_deref(), Some("Bearer sc-tok"));
}

#[test]
fn only_get_requests() {
    let api = FakeApi::start(&[
        ("GET /one", 200, "empty.json", &[]),
        ("GET /many", 200, "items_page2.json", &[]),
        ("GET /secret", 403, "forbidden_pat.json", &[]),
    ]);
    let http = github(&api);
    http.get_json("/one").unwrap();
    http.get_all("/many", None).unwrap();
    http.get_json("/secret").unwrap();
    http.get_json("/missing").unwrap();
    assert_eq!(api.requests().len(), 4);
    api.assert_only_get();
}

#[test]
fn transport_error_names_service_and_path_only() {
    let http = Http::with_base(
        Service::Github,
        Secret::from("hoist-canary-7f3a"),
        "http://127.0.0.1:9",
    );
    let err = http.get_json("/repos/acme/x").unwrap_err().to_string();
    assert!(
        err.contains("GitHub") && err.contains("/repos/acme/x"),
        "{err}"
    );
    assert!(!err.contains("hoist-canary"), "{err}");
}

#[test]
fn secret_debug_is_redacted() {
    let secret = Secret::from("s3cr3t");
    assert_eq!(format!("{secret:?}"), "***");
    assert_eq!(format!("{secret}"), "***");
}

#[test]
fn cloudflare_stuck_page_terminates_with_error() {
    // The server always answers page 1 of 2, whatever was asked.
    let api = FakeApi::start(&[("GET /cf", 200, "cf_page1.json", &[])]);
    let http = Http::with_base(Service::Cloudflare, Secret::from("cf"), &api.url());
    let err = http.get_all("/cf", None).unwrap_err().to_string();
    assert!(err.contains("Cloudflare") && err.contains("/cf"), "{err}");
    assert!(api.requests().len() <= 3, "{:?}", api.requests());
}

#[test]
fn cloudflare_page_cap_is_an_error() {
    let api = FakeApi::start(&[("GET /cf", 200, "cf_page1.json", &[])]);
    let http = Http::with_base(Service::Cloudflare, Secret::from("cf"), &api.url()).max_pages(1);
    let err = http.get_all("/cf", None).unwrap_err().to_string();
    assert!(err.contains("Cloudflare") && err.contains("/cf"), "{err}");
}

#[test]
fn github_page_cap_is_an_error() {
    let api = FakeApi::start(&[(
        "GET /loop",
        200,
        "items_page2.json",
        &[("Link", r#"</loop?page=2>; rel="next""#)],
    )]);
    let http = github(&api).max_pages(3);
    let err = http.get_all("/loop", None).unwrap_err().to_string();
    assert!(err.contains("GitHub") && err.contains("/loop"), "{err}");
    assert_eq!(api.requests().len(), 3);
}

#[test]
fn github_foreign_link_is_an_error() {
    let api = FakeApi::start(&[(
        "GET /l",
        200,
        "items_page2.json",
        &[(
            "Link",
            r#"<https://elsewhere.example/l?page=2>; rel="next""#,
        )],
    )]);
    let err = github(&api).get_all("/l", None).unwrap_err().to_string();
    assert!(err.contains("GitHub") && err.contains("/l"), "{err}");
    assert_eq!(api.requests().len(), 1);
}

#[test]
fn cloudflare_401_names_the_cloudflare_token() {
    let api = FakeApi::start(&[("GET /x", 401, "cloudflare/forbidden.json", &[])]);
    let http = Http::with_base(Service::Cloudflare, Secret::from("tok"), &api.url());
    let err = http.get_all("/x", None).unwrap_err();
    assert_eq!(
        err.to_string(),
        "Cloudflare rejected the token (401); check CLOUDFLARE_API_TOKEN"
    );
}

#[test]
fn put_returns_written_with_body() {
    let api = FakeApi::start(&[("PUT /x", 201, "created.json", &[])]);
    let sent = json!({"enabled": true});
    let got = github(&api)
        .send_json(Method::Put, "/x", Some(&sent))
        .unwrap();
    assert_eq!(
        got,
        Written {
            status: 201,
            body: Some(json!({"id":1}))
        }
    );
    let requests = api.requests();
    assert_eq!(requests.len(), 1);
    assert_eq!(requests[0].method, "PUT");
    let logged: serde_json::Value =
        serde_json::from_str(requests[0].body.as_deref().expect("body")).unwrap();
    assert_eq!(logged, sent);
}

#[test]
fn delete_204_has_no_body() {
    let api = FakeApi::start(&[("DELETE /x", 204, "", &[])]);
    let got = github(&api).send_json(Method::Delete, "/x", None).unwrap();
    assert_eq!(
        got,
        Written {
            status: 204,
            body: None
        }
    );
}

#[test]
fn post_is_not_retried() {
    let api = FakeApi::start(&[("POST /x", 429, "rate_limited.json", &[("Retry-After", "0")])]);
    let err = github(&api)
        .send_json(Method::Post, "/x", Some(&json!({})))
        .unwrap_err();
    assert!(
        matches!(err, HttpError::Rejected { status: 429, .. }),
        "{err:?}"
    );
    assert_eq!(api.requests().len(), 1);
}

#[test]
fn put_is_retried_once_after_429() {
    let api = FakeApi::start(&[
        ("PUT /x", 429, "rate_limited.json", &[("Retry-After", "0")]),
        ("PUT /x", 200, "empty.json", &[]),
    ]);
    let got = github(&api)
        .send_json(Method::Put, "/x", Some(&json!({})))
        .unwrap();
    assert_eq!(got.status, 200);
    assert_eq!(api.requests().len(), 2);
}

#[test]
fn rejected_message_never_contains_request_body() {
    let api = FakeApi::start(&[("PUT /x", 422, "unprocessable.json", &[])]);
    let err = github(&api)
        .send_json(
            Method::Put,
            "/x?sig=SECRETQUERY",
            Some(&json!({"value":"hoist-canary-body"})),
        )
        .unwrap_err();
    let text = err.to_string();
    assert!(!text.contains("hoist-canary-body"), "{text}");
    assert!(!text.contains("SECRETQUERY"), "{text}");
    assert!(
        text.contains("GitHub")
            && text.contains("PUT /x")
            && text.contains("422")
            && text.contains("Validation Failed"),
        "{text}"
    );
}

#[test]
fn write_401_is_unauthorized() {
    let api = FakeApi::start(&[("PATCH /x", 401, "empty.json", &[])]);
    let err = github(&api)
        .send_json(Method::Patch, "/x", Some(&json!({})))
        .unwrap_err();
    assert!(matches!(err, HttpError::Unauthorized { .. }), "{err:?}");
}

#[test]
fn seg_encodes_reserved() {
    assert_eq!(seg("a/b c?"), "a%2Fb%20c%3F");
    assert_eq!(seg("keelstack-landing"), "keelstack-landing");
    assert_eq!(seg("A-z_0.9~"), "A-z_0.9~");
    assert_eq!(seg("é"), "%C3%A9");
}

#[test]
fn write_redirect_is_rejected_and_not_followed() {
    let api = FakeApi::start(&[("PATCH /x", 301, "", &[("Location", "/moved")])]);
    let err = github(&api)
        .send_json(Method::Patch, "/x", Some(&json!({"a": 1})))
        .unwrap_err();
    assert!(
        matches!(err, HttpError::Rejected { status: 301, .. }),
        "{err:?}"
    );
    let requests = api.requests();
    assert_eq!(requests.len(), 1, "{requests:?}");
    assert!(requests.iter().all(|r| r.path != "/moved"));
}

// ---- retries ----

/// `method /x` answers `statuses` in order (0 = no HTTP answer, the last repeats).
fn answers(method: &str, statuses: &[u16]) -> FakeApi {
    let key = format!("{method} /x");
    let routes: Vec<common::RouteSpec> = statuses
        .iter()
        .map(|s| (key.as_str(), *s, "{}", &[][..]))
        .collect();
    FakeApi::start(&routes)
}

const RETRIED: [Method; 3] = [Method::Put, Method::Patch, Method::Delete];

#[test]
fn idempotent_calls_retry_transport_errors_and_gateway_statuses() {
    for bad in [0, 502, 503, 504] {
        let api = answers("GET", &[bad, bad, 200]);
        assert_eq!(
            github(&api).get_json("/x").unwrap(),
            Fetched::Ok(json!({})),
            "{bad}"
        );
        let api = answers("GET", &[bad, 200]);
        github(&api).same_host_only().get_json("/x").unwrap();
        for method in RETRIED {
            let api = answers(method.as_str(), &[bad, bad, 200]);
            let got = github(&api).send_json(method, "/x", None).unwrap();
            assert_eq!((got.status, api.requests().len()), (200, 3), "{method:?}");
        }
        let api = answers("PUT", &[bad, 200]);
        github(&api)
            .send_bytes(Method::Put, "/x", "text/plain", b"abc")
            .unwrap();
        let bodies: Vec<_> = api.requests().into_iter().map(|r| r.raw).collect();
        assert_eq!(bodies, [b"abc", b"abc"]);
    }
}

#[test]
fn retries_stop_after_three_attempts() {
    for bad in [0, 503] {
        let api = answers("GET", &[bad]);
        github(&api).get_json("/x").unwrap_err();
        assert_eq!(api.requests().len(), 3);
        let api = answers("PUT", &[bad]);
        let err = github(&api).send_json(Method::Put, "/x", None).unwrap_err();
        assert!(err.is_ambiguous(), "{err:?}");
        assert_eq!(api.requests().len(), 3);
    }
}

#[test]
fn a_500_and_every_post_are_not_retried() {
    let api = answers("PUT", &[500, 200]);
    let err = github(&api).send_json(Method::Put, "/x", None).unwrap_err();
    assert!(err.is_ambiguous(), "{err:?}");
    assert_eq!(api.requests().len(), 1);
    for bad in [0, 502, 503, 504] {
        let api = answers("POST", &[bad, 200]);
        let http = github(&api);
        let err = http.send_json(Method::Post, "/x", None).unwrap_err();
        assert!(err.is_ambiguous(), "{err:?}");
        http.send_bytes(Method::Post, "/x", "text/plain", b"a")
            .unwrap();
        assert_eq!(api.requests().len(), 2, "one request per call");
    }
}

#[test]
fn a_refusal_after_an_unclear_attempt_stays_ambiguous() {
    for bad in [0, 503] {
        for refused in [401, 403, 404, 422] {
            let api = answers("PUT", &[bad, refused]);
            let err = github(&api).send_json(Method::Put, "/x", None).unwrap_err();
            assert!(err.is_ambiguous(), "{bad} then {refused}: {err:?}");
        }
    }
    for refused in [401, 403, 404, 422, 429] {
        let api = answers("PUT", &[refused]);
        let err = github(&api).send_json(Method::Put, "/x", None).unwrap_err();
        assert!(!err.is_ambiguous(), "{refused}: {err:?}");
    }
    // The rate limit alone never makes a refusal unclear.
    let api = answers("PUT", &[429, 422]);
    let err = github(&api).send_json(Method::Put, "/x", None).unwrap_err();
    assert!(!err.is_ambiguous(), "{err:?}");
}

#[test]
fn a_retried_delete_still_reports_404() {
    for bad in [0, 503] {
        let api = answers("DELETE", &[bad, 404]);
        let err = github(&api)
            .send_json(Method::Delete, "/x", None)
            .unwrap_err();
        assert!(
            matches!(err, HttpError::Rejected { status: 404, .. }),
            "{err:?}"
        );
    }
}

#[test]
fn delete_takes_a_404_as_done_only_after_an_unclear_attempt() {
    for bad in [0, 503] {
        let api = answers("DELETE", &[bad, 404]);
        github(&api).delete("/x").unwrap();
        assert_eq!(api.requests().len(), 2);
    }
    for statuses in [&[404][..], &[429, 404], &[503, 403]] {
        let api = answers("DELETE", statuses);
        github(&api).delete("/x").unwrap_err();
    }
}

/// GET and PUT of a route rate limited with `headers`, then fine: the two errors (none when the
/// call passed) and the number of requests.
fn limited(status: u16, headers: &[(&str, &str)]) -> (Option<String>, Option<String>, usize) {
    let api = FakeApi::start(&[
        ("GET /x", status, "{}", headers),
        ("GET /x", 200, "{}", &[]),
        ("PUT /x", status, "{}", headers),
        ("PUT /x", 200, "{}", &[]),
    ]);
    let http = github(&api);
    let get = match http.get_json("/x").unwrap() {
        Fetched::Forbidden(why) => Some(why),
        _ => None,
    };
    let put = http.send_json(Method::Put, "/x", None).err();
    if let Some(err) = &put {
        assert!(!err.is_ambiguous(), "{err:?}");
    }
    (get, put.map(|e| e.to_string()), api.requests().len())
}

#[test]
fn a_near_rate_limit_reset_is_waited_for() {
    let reset = (hoist::timeutil::now_secs() + 30).to_string();
    let headers = [
        ("x-ratelimit-remaining", "0"),
        ("x-ratelimit-reset", reset.as_str()),
    ];
    for status in [403, 429] {
        assert_eq!(limited(status, &headers), (None, None, 4));
    }
}

#[test]
fn a_far_rate_limit_reset_fails_at_once_and_names_the_time() {
    let at = hoist::timeutil::now_secs() + 3000;
    let when = hoist::timeutil::format_rfc3339(at);
    let reset = at.to_string();
    let headers = [
        ("x-ratelimit-remaining", "0"),
        ("x-ratelimit-reset", reset.as_str()),
    ];
    for status in [403, 429] {
        let (get, put, n) = limited(status, &headers);
        assert_eq!(n, 2, "one request per call");
        for text in [get.unwrap(), put.unwrap()] {
            assert!(
                text.contains("rate limited") && text.contains(&when),
                "{text}"
            );
        }
    }
    // Retry-After comes first, and one beyond the cap is not slept short.
    let (get, put, n) = limited(429, &[("Retry-After", "3600"), ("x-ratelimit-reset", "1")]);
    assert_eq!(n, 2);
    assert!(get.unwrap().contains("rate limited until 20"));
    assert!(put.unwrap().contains("rate limited until 20"));
    let far = u64::MAX.to_string();
    assert_eq!(limited(429, &[("Retry-After", far.as_str())]).2, 2);
}
