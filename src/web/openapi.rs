//! One route table for Axum and Aide. Only the offline exporter builds schemas;
//! serving requests doesn't need a second router or an OpenAPI document.
use std::sync::Arc;

use aide::axum::ApiRouter;
use aide::generate::{self, GenContext};
use aide::openapi::{OpenApi, Operation, Response};
use aide::operation::OperationOutput;
use axum::Router;
use schemars::generate::{Contract, SchemaSettings};
use serde_json::{Value, json};

use super::{api, auth, error::ApiError};
use crate::state::AppState;

#[cfg(test)]
mod tests;

macro_rules! routes {
    ($serve:ident, $describe:ident; $($method:ident $path:literal => $handler:path, $id:literal, $summary:literal;)*) => {
        pub(super) fn $serve() -> Router<Arc<AppState>> {
            Router::new()$(.route($path, axum::routing::$method($handler)))*
        }

        fn $describe() -> ApiRouter<Arc<AppState>> {
            ApiRouter::new()$(.api_route_with($path, aide::axum::routing::$method($handler), |mut item| {
                let op = item.inner_mut().$method.as_mut().unwrap();
                op.operation_id = Some($id.into());
                op.summary = Some($summary.into());
                item
            }))*
        }
    };
}

routes! {
    sessions, session_docs;
    post "/api/login" => auth::login::login, "login", "Start a session";
    post "/api/logout" => auth::login::logout, "logout", "Clear the session cookie";
}

routes! {
    admin, admin_docs;
    get "/api/status" => api::status, "getStatus", "Get node, cluster, service and time status";
    get "/api/leases" => api::leases::list, "listLeases", "List active DHCP leases";
    delete "/api/leases/{ip}" => api::leases::release, "releaseLease", "Release a lease";
    post "/api/leases/{ip}/reserve" => api::leases::reserve, "reserveLease", "Turn a lease into a reservation";
    get "/api/devices" => api::devices::list, "listDevices", "List all known devices";
    delete "/api/devices/{mac}" => api::devices::remove, "removeDevice", "Forget an offline device until it gets another lease";
    get "/api/reservations" => api::reservations::list, "listReservations", "List DHCP reservations";
    put "/api/reservations" => api::reservations::upsert, "upsertReservation", "Create or replace a reservation by MAC address";
    delete "/api/reservations/{mac}" => api::reservations::remove, "removeReservation", "Delete a reservation";
    get "/api/settings" => api::settings::show, "getSettings", "Get shared DHCP, DNS, NTP and metrics settings";
    put "/api/settings" => api::settings::replace, "replaceSettings", "Replace shared settings at the supplied revision";
    get "/api/dhcp/servers" => api::dhcp::servers, "previewServers", "Preview DNS and NTP servers offered to a subnet";
    get "/api/node" => api::node::show, "getNode", "Get this node's local settings";
    put "/api/node" => api::node::replace, "replaceNode", "Replace this node's local settings";
    post "/api/node/pin" => api::node::pin, "pinPeer", "Add a discovered peer to this node's configured peers";
    get "/api/dns/stats" => api::dns::stats, "getDnsStats", "Get DNS counters, rankings, upstream and cache statistics";
    get "/api/dns/check" => api::dns::check, "checkDns", "Explain filtering and rewrites for a domain, ignoring the local DHCP zone";
    get "/api/filtering" => api::filtering::show, "getFiltering", "Get DNS filter settings";
    put "/api/filtering" => api::filtering::replace, "replaceFiltering", "Replace filter settings at the supplied revision";
    get "/api/filtering/status" => api::filtering::status, "getFilterStatus", "Get protection state and per-list rule counts";
    post "/api/filtering/protection" => api::filtering::protect, "setProtection", "Resume, pause or disable DNS blocking";
    post "/api/filtering/refresh" => api::filtering::refresh, "refreshFilters", "Request a refresh of all filter lists";
    get "/api/notifications" => api::notifications::show, "getNotifications", "Get notification events and services";
    put "/api/notifications" => api::notifications::replace, "replaceNotifications", "Replace notification settings at the supplied revision";
    post "/api/notifications/test" => api::notifications::test, "testNotifications", "Send a test with the supplied settings without saving them";
    get "/api/config" => api::config::show, "getConfig", "Read shared TOML with the admin password and metrics token cleared";
    put "/api/config" => api::config::replace, "replaceConfig", "Replace shared TOML without checking the revision; empty password and metrics token preserve existing values";
}

impl OperationOutput for ApiError {
    type Inner = String;

    fn inferred_responses(
        ctx: &mut GenContext,
        op: &mut Operation,
    ) -> Vec<(Option<u16>, Response)> {
        vec![(Some(400), String::operation_response(ctx, op).unwrap())]
    }
}

fn generate(contract: Contract) -> Value {
    generate::reset_context();
    generate::on_error(|err| panic!("OpenAPI generation failed: {err}"));
    generate::in_context(|ctx| {
        ctx.schema = SchemaSettings::draft2020_12()
            .with(|s| {
                s.contract = contract;
                s.definitions_path = "#/components/schemas/".into();
            })
            .into_generator();
    });
    let mut api = OpenApi::default();
    let _ = admin_docs().merge(session_docs()).finish_api(&mut api);
    serde_json::to_value(api).unwrap()
}

/// Copy only reachable schemas, keeping request and response names distinct even
/// when Serde uses the same Rust type (defaults, omitted fields, write-only secrets).
fn collect(value: &mut Value, source: &Value, schemas: &mut Value, prefix: &str) {
    match value {
        Value::Object(object) => {
            if let Some(Value::String(reference)) = object.get_mut("$ref") {
                let name = reference.strip_prefix("#/components/schemas/").unwrap();
                let key = format!("{prefix}{name}");
                if schemas.get(&key).is_none() {
                    let mut schema = source.get(name).unwrap().clone();
                    schemas[&key] = Value::Null;
                    collect(&mut schema, source, schemas, prefix);
                    schemas[&key] = schema;
                }
                *reference = format!("#/components/schemas/{key}");
            }
            for child in object.values_mut() {
                collect(child, source, schemas, prefix);
            }
        }
        Value::Array(items) => {
            for child in items {
                collect(child, source, schemas, prefix);
            }
        }
        _ => {}
    }
}

/// Generate the public API without starting listeners or loading configuration.
pub fn openapi() -> Value {
    let mut input = generate(Contract::Deserialize);
    let mut output = generate(Contract::Serialize);
    let mut paths = input["paths"].take();
    let mut schemas = json!({});
    for (path, methods) in paths.as_object_mut().unwrap() {
        for (method, op) in methods.as_object_mut().unwrap() {
            op.as_object_mut().unwrap().remove("responses");
            collect(op, &input["components"]["schemas"], &mut schemas, "Input");
            let mut responses = output["paths"][path][method]["responses"].take();
            collect(
                &mut responses,
                &output["components"]["schemas"],
                &mut schemas,
                "",
            );
            op["responses"] = responses;
            document_http(method, op);
        }
    }
    json!({
        "openapi": "3.1.0",
        "info": {
            "title": "Gerty admin API", "version": env!("CARGO_PKG_VERSION"),
            "description": "Use HTTPS (default port 8067). Browser writes must be same-origin. For revision-checked edits, send the revision from GET and reload after a stale revision error."
        },
        "paths": paths,
        "security": [{"basic": []}, {"session": []}],
        "components": {
            "schemas": schemas,
            "securitySchemes": {
                "basic": {"type": "http", "scheme": "basic"},
                "session": {"type": "apiKey", "in": "cookie", "name": auth::COOKIE_NAME}
            },
            "responses": errors()
        }
    })
}

fn errors() -> Value {
    let text = |description: &str| {
        json!({
            "description": description,
            "content": {"text/plain": {"schema": {"type": "string"}}}
        })
    };
    let mut errors = json!({
        "BadRequest": text("Invalid request or rejected change, including a stale revision."),
        "Unauthorized": text("Missing or incorrect credentials."),
        "Forbidden": text("Cross-site change refused."),
        "NotFound": text("No matching lease or device."),
        "TooLarge": text("Request body exceeds the size limit (2 MiB)."),
        "UnsupportedMediaType": text("Expected a JSON content type."),
        "InvalidJson": text("JSON does not match the request type."),
        "Locked": text("Too many failed logins."),
        "Busy": {"description": "Password verification is busy."}
    });
    errors["Locked"]["headers"]["Retry-After"] = json!({
        "description": "Seconds until the next login attempt.", "schema": {"type": "integer"}
    });
    errors
}

// Middleware, extractor rejections and raw Responses aren't visible in typed returns.
fn document_http(method: &str, op: &mut Value) {
    let id = op["operationId"].as_str().unwrap().to_owned();
    let session = matches!(id.as_str(), "login" | "logout");
    if session {
        op["security"] = json!([]);
        op["responses"] = json!({"204": {
            "description": "Session cookie updated.",
            "headers": {"Set-Cookie": {"schema": {"type": "string"}, "description": "Sets or clears gerty_session (Secure, HttpOnly, SameSite=Lax)."}}
        }});
    } else {
        let success = &mut op["responses"]["200"];
        assert!(success.is_object(), "missing successful response for {id}");
        success["description"] = json!("Success");
    }
    let error = |name: &str| json!({"$ref": format!("#/components/responses/{name}")});
    if id != "logout" {
        op["responses"]["401"] = error("Unauthorized");
        op["responses"]["429"] = error("Locked");
        op["responses"]["503"] = error("Busy");
    }
    if method != "get" {
        op["responses"]["403"] = error("Forbidden");
    }
    if op["parameters"].is_array()
        || op["responses"]["400"].is_object()
        || op["requestBody"].is_object()
    {
        op["responses"]["400"] = error("BadRequest");
    }
    if matches!(
        id.as_str(),
        "releaseLease" | "reserveLease" | "removeDevice"
    ) {
        op["responses"]["404"] = error("NotFound");
    }
    if op["requestBody"].is_object() {
        op["responses"]["413"] = error("TooLarge");
        if op["requestBody"]["content"]["application/json"].is_object() {
            op["responses"]["415"] = error("UnsupportedMediaType");
            op["responses"]["422"] = error("InvalidJson");
        }
    }
    let toml = json!({"text/plain": {"schema": {"type": "string", "description": "UTF-8 shared configuration in TOML format."}}});
    match id.as_str() {
        "getConfig" => op["responses"]["200"]["content"] = toml,
        "replaceConfig" => op["requestBody"]["content"] = toml,
        _ => {}
    }
}
