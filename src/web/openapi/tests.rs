use std::collections::BTreeSet;
use std::net::SocketAddr;

use axum::Router;
use axum::body::{Body, to_bytes};
use axum::extract::{ConnectInfo, MatchedPath, Request};
use axum::http::HeaderMap;
use axum::http::header::{AUTHORIZATION, CONTENT_TYPE, COOKIE, RETRY_AFTER, SET_COOKIE};
use axum::middleware::{Next, from_fn};
use axum::response::Response;
use serde_json::{Value, json};
use tower::ServiceExt;

use super::openapi;
use crate::config::{Config, EXAMPLE, Rewrite};
use crate::leases::{Lease, LeaseState};
use crate::state::AppState;
use crate::util::now_secs;

#[test]
fn committed_spec_is_current() {
    let expected = format!("{}\n", serde_json::to_string_pretty(&openapi()).unwrap());
    let actual = std::fs::read_to_string("docs/openapi.json").unwrap();
    assert!(
        actual == expected,
        "Run cargo run --locked --example openapi > docs/openapi.json"
    );
}

// Use the path Axum actually matched, including its parameter names.
async fn capture_path(path: MatchedPath, request: Request, next: Next) -> Response {
    let mut response = next.run(request).await;
    response.extensions_mut().insert(path);
    response
}

struct Client {
    app: Router,
    spec: Value,
    seen: BTreeSet<String>,
    headers: HeaderMap,
}

impl Client {
    fn validate(&self, schema: &Value, body: &Value) {
        let mut schema = schema.clone();
        assert!(schema.is_object(), "missing schema for {body}");
        schema["components"] = self.spec["components"].clone();
        let validator = jsonschema::options()
            .should_validate_formats(true)
            .build(&schema)
            .unwrap();
        if let Err(err) = validator.validate(body) {
            panic!("{}: {err}", err.instance_path());
        }
    }

    async fn get(&mut self, uri: &str) -> Value {
        self.call("GET", uri, None, 200).await
    }

    async fn call(&mut self, method: &str, uri: &str, body: Option<Value>, status: u16) -> Value {
        let mut request = Request::builder()
            .method(method)
            .uri(uri)
            .extension(ConnectInfo("192.0.2.1:1234".parse::<SocketAddr>().unwrap()));
        request.headers_mut().unwrap().extend(self.headers.clone());
        let data = match &body {
            Some(Value::String(text)) => {
                request = request.header(CONTENT_TYPE, "text/plain");
                Body::from(text.clone())
            }
            Some(json) => {
                request = request.header(CONTENT_TYPE, "application/json");
                Body::from(json.to_string())
            }
            None => Body::empty(),
        };
        let response = self
            .app
            .clone()
            .oneshot(request.body(data).unwrap())
            .await
            .unwrap();
        let (parts, data) = response.into_parts();
        let bytes = to_bytes(data, 2 * 1024 * 1024).await.unwrap();
        assert_eq!(parts.status, status, "{method} {uri}: {bytes:?}");
        let path = parts.extensions.get::<MatchedPath>().unwrap().as_str();
        let op = &self.spec["paths"][path][method.to_ascii_lowercase()];
        if parts.status.is_success() {
            self.seen
                .insert(op["operationId"].as_str().unwrap().to_owned());
        }
        if let Some(body) = body {
            let mime = if body.is_string() {
                "text/plain"
            } else {
                "application/json"
            };
            let schema = &op["requestBody"]["content"][mime]["schema"];
            if status == 422 {
                assert!(!jsonschema::is_valid(
                    &json!({"components":self.spec["components"], "allOf":[schema]}),
                    &body
                ));
            } else {
                self.validate(schema, &body);
            }
        }
        let mut expected = &op["responses"][status.to_string()];
        if let Some(reference) = expected["$ref"].as_str() {
            expected = self.spec.pointer(&reference[1..]).unwrap();
        }
        assert!(
            expected.is_object(),
            "undocumented {status} for {method} {path}"
        );
        if status == 204 {
            assert!(bytes.is_empty() && expected.get("content").is_none());
            assert!(expected["headers"]["Set-Cookie"].is_object());
            let cookie = parts.headers[SET_COOKIE]
                .to_str()
                .unwrap()
                .split(';')
                .next()
                .unwrap();
            assert!(cookie.starts_with("gerty_session="));
            self.headers.insert(COOKIE, cookie.parse().unwrap());
            return Value::Null;
        }
        if status == 429 {
            assert!(expected["headers"]["Retry-After"].is_object());
            assert!(
                parts.headers[RETRY_AFTER]
                    .to_str()
                    .unwrap()
                    .parse::<u64>()
                    .unwrap()
                    > 0
            );
        }
        let mime = parts.headers[CONTENT_TYPE]
            .to_str()
            .unwrap()
            .split(';')
            .next()
            .unwrap();
        let body = match mime {
            "application/json" => serde_json::from_slice(&bytes).unwrap(),
            "text/plain" => Value::String(String::from_utf8(bytes.to_vec()).unwrap()),
            _ => panic!("unexpected content type {mime}"),
        };
        self.validate(&expected["content"][mime]["schema"], &body);
        body
    }
}

#[tokio::test]
async fn router_matches_contract() {
    let dir = std::env::temp_dir().join(format!("gerty-api-{}", rand::random::<u64>()));
    std::fs::create_dir(&dir).unwrap();
    let mut config: Config = toml::from_str(EXAMPLE).unwrap();
    config.node.state_dir = dir.clone();
    config.node.peer_secret = "a local test secret".into();
    config.shared.admin.password = "test".into();
    config.shared.admin.hash_plain_password().unwrap();
    config.shared.notifications = Default::default();
    config.shared.filtering.blocklist = vec!["blocked.test".into()];
    config.shared.filtering.allowlist = vec!["allowed.test".into()];
    config.shared.filtering.rewrites = vec![Rewrite {
        domain: "rewrite.test".into(),
        answer: "192.0.2.1".into(),
    }];
    let (state, _) = AppState::new(dir.join("config.toml"), config).unwrap();
    state.commit_lease(Lease {
        ip: "192.168.1.120".parse().unwrap(),
        mac: "02:00:00:00:00:01".parse().unwrap(),
        client_id: None,
        hostname: None,
        state: LeaseState::Active,
        expires_at: now_secs() + 600,
        updated_at_ms: 0,
        updated_by: String::new(),
    });
    let mut client = Client {
        app: crate::web::router(state).layer(from_fn(capture_path)),
        spec: openapi(),
        seen: BTreeSet::new(),
        headers: HeaderMap::new(),
    };
    client.call("GET", "/api/status", None, 401).await;
    client
        .headers
        .insert(AUTHORIZATION, "Basic YWRtaW46dGVzdA==".parse().unwrap());
    client.get("/api/status").await;
    client.headers.clear();
    client
        .headers
        .insert("sec-fetch-site", "cross-site".parse().unwrap());
    client.call("POST", "/api/login", None, 403).await;
    client.headers.clear();
    client.call("POST", "/api/login", None, 415).await;
    client
        .call("POST", "/api/login", Some(json!({})), 422)
        .await;
    client
        .call(
            "POST",
            "/api/login",
            Some(json!({"user":"admin","password":"test"})),
            204,
        )
        .await;
    for path in [
        "/api/status",
        "/api/leases?all=true",
        "/api/devices",
        "/api/reservations",
        "/api/dhcp/servers?cidr=192.168.1.0%2F24",
        "/api/filtering/status",
        "/api/dns/stats",
    ] {
        client.get(path).await;
    }
    for (name, result) in [
        ("rewrite", "rewritten"),
        ("allowed", "allowed"),
        ("blocked", "blocked"),
        ("other", "unlisted"),
    ] {
        let check = client
            .get(&format!("/api/dns/check?name={name}.test"))
            .await;
        assert_eq!(check["result"], result);
    }
    client.call("GET", "/api/dns/check", None, 400).await;
    client
        .call("DELETE", "/api/leases/192.168.1.121", None, 404)
        .await;
    client
        .call("POST", "/api/leases/192.168.1.120/reserve", None, 200)
        .await;
    client
        .call("DELETE", "/api/leases/192.168.1.120", None, 200)
        .await;
    client
        .call("DELETE", "/api/devices/02:00:00:00:00:01", None, 200)
        .await;
    client
        .call(
            "PUT",
            "/api/reservations",
            Some(json!({"ip":"192.168.1.20","mac":"02-00-00-00-00-01"})),
            200,
        )
        .await;
    client
        .call("DELETE", "/api/reservations/020000000001", None, 200)
        .await;

    let mut settings = client.get("/api/settings").await;
    settings["metrics"]["token"] = json!("test-metrics-token");
    settings["subnets"][0]["dns_servers"] = json!(["192.168.1.2"]);
    client
        .call("PUT", "/api/settings", Some(settings.clone()), 200)
        .await;
    client
        .call("PUT", "/api/settings", Some(settings), 400)
        .await;
    let settings = client.get("/api/settings").await;
    assert!(settings["metrics"].get("token").is_none());
    assert_eq!(settings["metrics"]["token_set"], true);
    for path in ["/api/config", "/api/filtering", "/api/notifications"] {
        let body = client.get(path).await;
        if path == "/api/notifications" {
            client
                .call("POST", "/api/notifications/test", Some(body.clone()), 400)
                .await;
            // A local ntfy stand-in exercises the per-service result without sending a notification.
            let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
            let url = format!("http://{}", listener.local_addr().unwrap());
            let stub = Router::new().route("/", axum::routing::post(|| async {}));
            let task = tokio::spawn(async move { axum::serve(listener, stub).await.unwrap() });
            let mut test = body.clone();
            test["ntfy"] = json!({"enabled":true, "server":url, "topic":"test"});
            let results = client
                .call("POST", "/api/notifications/test", Some(test), 200)
                .await;
            task.abort();
            assert_eq!(results[0]["error"], Value::Null);
        }
        client.call("PUT", path, Some(body), 200).await;
    }
    client
        .call(
            "POST",
            "/api/filtering/protection",
            Some(json!({"enabled":false,"pause_secs":60})),
            200,
        )
        .await;
    client
        .call("POST", "/api/filtering/refresh", None, 200)
        .await;
    let mut node = client.get("/api/node").await;
    for field in [
        "name",
        "available",
        "dhcp_listening_on",
        "env_peers",
        "generated_cert",
        "state_dir",
        "peer_secret",
    ] {
        node.as_object_mut().unwrap().remove(field);
    }
    client.call("PUT", "/api/node", Some(node), 200).await;
    client
        .call(
            "POST",
            "/api/node/pin",
            Some(json!({"url":"https://192.0.2.2:8067"})),
            200,
        )
        .await;
    client.call("POST", "/api/logout", None, 204).await;
    client.call("GET", "/api/status", None, 401).await;
    for status in [401, 401, 401, 401, 401, 429] {
        client
            .call(
                "POST",
                "/api/login",
                Some(json!({"user":"admin","password":"wrong"})),
                status,
            )
            .await;
    }
    for methods in client.spec["paths"].as_object().unwrap().values() {
        for op in methods.as_object().unwrap().values() {
            let id = op["operationId"].as_str().unwrap();
            assert!(client.seen.contains(id), "missing contract case for {id}");
        }
    }
    std::fs::remove_dir_all(dir).unwrap();
}
