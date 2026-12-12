// Written by Kone Tshivhinda & Claude
//! Contract checks that need no running service: the MCP routing table must match the catalogue in
//! `contracts/mcp/tools.md`. The gateway routes `tools/call` from this table (ADR-0013), so a tool
//! that exists in one file and not the other would be a silent hole in the outward MCP face.

use std::collections::BTreeSet;

use serde::Deserialize;

#[derive(Deserialize)]
struct Routes {
    version: String,
    tools: Vec<Route>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Route {
    name: String,
    service: String,
    read_only: bool,
}

fn routes() -> Routes {
    serde_json::from_str(include_str!("../../../contracts/mcp/routes.json"))
        .expect("contracts/mcp/routes.json is not valid JSON for this shape")
}

/// `(service, tool, read_only)` from the catalogue table in `contracts/mcp/tools.md`.
fn catalogue() -> BTreeSet<(String, String, bool)> {
    let mut out = BTreeSet::new();
    for line in include_str!("../../../contracts/mcp/tools.md").lines() {
        let line = line.trim();
        if !line.starts_with('|') {
            continue;
        }
        let columns: Vec<&str> = line.trim_matches('|').split('|').map(str::trim).collect();
        if columns.len() != 4 {
            continue;
        }
        let (service, tool, access) = (columns[0], columns[1].trim_matches('`'), columns[2]);
        if service == "Service" || service.starts_with("---") {
            continue;
        }
        let read_only = match access {
            "R" => true,
            "W" => false,
            other => panic!("catalogue row {service}/{tool} has access {other:?}, expected R or W"),
        };
        assert!(
            out.insert((service.to_owned(), tool.to_owned(), read_only)),
            "duplicate catalogue row {service}/{tool}"
        );
    }
    assert!(
        !out.is_empty(),
        "no catalogue rows found in contracts/mcp/tools.md"
    );
    out
}

#[test]
fn mcp_routes_match_the_catalogue() {
    let routes = routes();
    assert_eq!(routes.version, "0.1.0");

    let from_json: BTreeSet<(String, String, bool)> = routes
        .tools
        .iter()
        .map(|r| (r.service.clone(), r.name.clone(), r.read_only))
        .collect();
    assert_eq!(
        from_json.len(),
        routes.tools.len(),
        "a tool appears twice in contracts/mcp/routes.json"
    );
    assert_eq!(
        from_json,
        catalogue(),
        "contracts/mcp/routes.json and contracts/mcp/tools.md disagree; update both"
    );
}

#[test]
fn every_route_names_a_tool_and_a_service() {
    for route in routes().tools {
        assert!(!route.name.is_empty(), "empty tool name");
        assert!(!route.service.is_empty(), "tool {} has no service", route.name);
        assert!(
            route
                .service
                .bytes()
                .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-'),
            "tool {} names an invalid service {:?}",
            route.name,
            route.service
        );
    }
}

#[derive(Debug, Eq, PartialEq, Ord, PartialOrd)]
struct OpenApiOp {
    path: String,
    method: String,
    operation_id: String,
    params: BTreeSet<(String, String)>,
}

fn parse_openapi_ops(yaml: &str) -> Vec<OpenApiOp> {
    let mut ops = Vec::new();
    let mut in_paths = false;
    let mut current_path: Option<String> = None;
    let mut current_method: Option<String> = None;
    let mut current_op_id: Option<String> = None;
    let mut in_params = false;
    let mut param_name: Option<String> = None;
    let mut param_in: Option<String> = None;
    let mut current_params: BTreeSet<(String, String)> = BTreeSet::new();

    let flush_param = |param_name: &mut Option<String>,
                       param_in: &mut Option<String>,
                       current_params: &mut BTreeSet<(String, String)>| {
        if let (Some(n), Some(i)) = (param_name.take(), param_in.take()) {
            current_params.insert((n, i));
        }
    };

    let flush_op = |ops: &mut Vec<OpenApiOp>,
                    current_path: &Option<String>,
                    current_method: &mut Option<String>,
                    current_op_id: &mut Option<String>,
                    current_params: &mut BTreeSet<(String, String)>,
                    param_name: &mut Option<String>,
                    param_in: &mut Option<String>| {
        flush_param(param_name, param_in, current_params);
        if let (Some(p), Some(m), Some(id)) = (current_path, current_method.take(), current_op_id.take()) {
            ops.push(OpenApiOp {
                path: p.clone(),
                method: m,
                operation_id: id,
                params: std::mem::take(current_params),
            });
        } else {
            current_params.clear();
        }
    };

    for raw_line in yaml.lines() {
        let trimmed = raw_line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        let indent = raw_line.len() - raw_line.trim_start().len();
        if indent == 0 {
            if in_paths {
                flush_op(
                    &mut ops,
                    &current_path,
                    &mut current_method,
                    &mut current_op_id,
                    &mut current_params,
                    &mut param_name,
                    &mut param_in,
                );
            }
            in_paths = trimmed == "paths:";
            in_params = false;
            continue;
        }
        if !in_paths {
            continue;
        }
        if indent == 2 && trimmed.starts_with('/') && trimmed.ends_with(':') {
            flush_op(
                &mut ops,
                &current_path,
                &mut current_method,
                &mut current_op_id,
                &mut current_params,
                &mut param_name,
                &mut param_in,
            );
            current_path = Some(trimmed.trim_end_matches(':').to_owned());
            in_params = false;
            continue;
        }
        if indent == 4 && trimmed.ends_with(':') {
            let method = trimmed.trim_end_matches(':');
            if matches!(method, "get" | "post" | "put" | "delete" | "patch") {
                flush_op(
                    &mut ops,
                    &current_path,
                    &mut current_method,
                    &mut current_op_id,
                    &mut current_params,
                    &mut param_name,
                    &mut param_in,
                );
                current_method = Some(method.to_ascii_uppercase());
                in_params = false;
                continue;
            }
        }
        if indent == 6 {
            in_params = trimmed == "parameters:";
            if let Some(rest) = trimmed.strip_prefix("operationId:") {
                current_op_id = Some(rest.trim().to_owned());
            }
            continue;
        }
        if in_params && indent >= 8 {
            if let Some(rest) = trimmed.strip_prefix("- name:") {
                flush_param(&mut param_name, &mut param_in, &mut current_params);
                param_name = Some(rest.trim().to_owned());
            } else if let Some(rest) = trimmed.strip_prefix("name:") {
                param_name = Some(rest.trim().to_owned());
            } else if let Some(rest) = trimmed.strip_prefix("in:") {
                param_in = Some(rest.trim().to_owned());
            }
        }
    }
    if in_paths {
        flush_op(
            &mut ops,
            &current_path,
            &mut current_method,
            &mut current_op_id,
            &mut current_params,
            &mut param_name,
            &mut param_in,
        );
    }
    ops
}

#[test]
fn gateway_openapi_covers_every_matters_operation_and_router_registers_them() {
    use std::collections::HashMap;
    use std::time::Duration;

    use axum::body::Body;
    use axum::http::{Method, Request, StatusCode};
    use timelex_auth::{generate_keypair, Signer};
    use timelex_gateway::config::{sha256, Config};
    use tower::ServiceExt;

    let matters_ops: Vec<OpenApiOp> =
        parse_openapi_ops(include_str!("../../../contracts/openapi/matters.v1.yaml"))
            .into_iter()
            .filter(|op| op.path != "/health")
            .collect();
    assert_eq!(
        matters_ops.len(),
        9,
        "expected 9 non-health operations in matters.v1.yaml"
    );

    let gateway_ops = parse_openapi_ops(include_str!("../../../contracts/openapi/gateway.v1.yaml"));

    let kp = generate_keypair().unwrap();
    let gw = timelex_gateway::app_with(Config {
        signer: Signer::from_base64("k1", &kp.private_pkcs8_base64).unwrap(),
        operator_key_hashes: vec![sha256("unused-operator-key")],
        service_urls: HashMap::from([("identity".to_owned(), "http://127.0.0.1:1".to_owned())]),
        upstream_timeout: Duration::from_secs(1),
        rate_limit_per_minute: 600,
        rate_limit_burst: 120,
        internal_addr: "127.0.0.1:8089".parse().unwrap(),
    })
    .unwrap();

    let rt = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
        .unwrap();

    for expected in &matters_ops {
        let actual = gateway_ops
            .iter()
            .find(|g| g.path == expected.path && g.method == expected.method)
            .unwrap_or_else(|| {
                panic!(
                    "gateway.v1.yaml is missing {} {} ({})",
                    expected.method, expected.path, expected.operation_id
                )
            });
        assert_eq!(
            actual.operation_id, expected.operation_id,
            "operationId mismatch for {} {}",
            expected.method, expected.path
        );
        assert_eq!(
            actual.params, expected.params,
            "parameter mismatch for {} {}",
            expected.method, expected.path
        );

        let concrete_path = expected
            .path
            .replace("{matterId}", "m-1")
            .replace("{kind}", "clients");
        let method = Method::from_bytes(expected.method.as_bytes()).unwrap();
        let response = rt
            .block_on(
                gw.public.clone().oneshot(
                    Request::builder()
                        .method(method)
                        .uri(&concrete_path)
                        .body(Body::empty())
                        .unwrap(),
                ),
            )
            .unwrap();
        assert_eq!(
            response.status(),
            StatusCode::UNAUTHORIZED,
            "gateway router did not match {} {} (got {})",
            expected.method,
            concrete_path,
            response.status()
        );
    }
}
