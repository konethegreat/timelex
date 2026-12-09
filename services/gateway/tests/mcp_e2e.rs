// Written by Kone Tshivhinda & Claude
//! End-to-end MCP dispatch through `services/gateway` (`POST /mcp`) to a real
//! `crates/timelex-mcp` (`rmcp`) service protected by `timelex-auth`.

use std::borrow::Cow;
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use axum::body::Body;
use axum::extract::Request;
use axum::http::{header, Method, StatusCode};
use axum::middleware::{self, Next};
use axum::response::Response;
use axum::Router;
use http_body_util::BodyExt;
use rmcp::model::{
    CallToolRequestParams, CallToolResponse, CallToolResult, ContentBlock, Implementation, ListToolsResult,
    PaginatedRequestParams, ProtocolVersion, ServerCapabilities, ServerConfig, Tool,
};
use rmcp::service::RequestContext;
use rmcp::{ErrorData as McpError, RoleServer, ServerHandler};
use serde_json::{json, Value};
use timelex_auth::{generate_keypair, Caller, Signer, Verifier};
use timelex_gateway::config::{sha256, Config};
use timelex_identity::{ApiKeyToken, TenantId};
use tower::ServiceExt;
use uuid::Uuid;

const PROVIDER_ORIGIN: &str = "https://app.timelex.example";
const PROTOCOL_VERSION: &str = "2026-07-28";

static OPERATOR_KEY: std::sync::LazyLock<String> =
    std::sync::LazyLock::new(|| format!("operator-{}", Uuid::new_v4().simple()));

static TENANT_KEY: std::sync::LazyLock<String> = std::sync::LazyLock::new(|| {
    let tenant = TenantId::from_uuid(Uuid::from_u128(0x0191a2b3c4d57e6f8a9b0c1d2e3f4a5b));
    ApiKeyToken::new(tenant, [9u8; 32]).expose_secret().to_owned()
});

#[derive(Clone, Default)]
struct VaultMcpHandler;

impl ServerHandler for VaultMcpHandler {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new("timelex-vault-mcp", "0.1.0"))
    }

    fn supported_protocol_versions(&self) -> Cow<'static, [ProtocolVersion]> {
        timelex_mcp::supported_versions()
    }

    async fn list_tools(
        &self,
        _request: Option<PaginatedRequestParams>,
        _context: RequestContext<RoleServer>,
    ) -> Result<ListToolsResult, McpError> {
        let schema = json!({
            "type": "object",
            "properties": {
                "includeRevoked": { "type": "boolean" }
            }
        })
        .as_object()
        .cloned()
        .expect("schema object");
        let tool = Tool::new(
            "list_secrets",
            "List configured secret metadata for the tenant",
            Arc::new(schema),
        );
        Ok(ListToolsResult::with_all_items(vec![tool]))
    }

    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        _context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, McpError> {
        match request.name.as_ref() {
            "list_secrets" => {
                let include_revoked = request
                    .arguments
                    .as_ref()
                    .and_then(|args| args.get("includeRevoked"))
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                let payload = json!({
                    "tool": "list_secrets",
                    "includeRevoked": include_revoked,
                    "secrets": []
                });
                Ok(CallToolResult::success(vec![ContentBlock::text(payload.to_string())]).into())
            }
            other => Err(McpError::invalid_params(format!("unknown tool {other}"), None)),
        }
    }
}

async fn require_gateway_token(
    verifier: Arc<Verifier>,
    req: Request,
    next: Next,
) -> Result<Response, StatusCode> {
    let auth = req
        .headers()
        .get(header::AUTHORIZATION)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.strip_prefix("Bearer "))
        .ok_or(StatusCode::UNAUTHORIZED)?;

    let claims = verifier.verify(auth).map_err(|_| StatusCode::UNAUTHORIZED)?;
    match claims.caller {
        Caller::Principal(_) => Ok(next.run(req).await),
        Caller::Service | Caller::Operator => Err(StatusCode::FORBIDDEN),
    }
}

async fn start_stub_identity() -> String {
    let app = Router::new().route(
        "/v1/authenticate",
        axum::routing::post(|| async {
            let reply = json!({
                "tenantId": Uuid::from_u128(11),
                "userId": Uuid::from_u128(22),
                "keyId": Uuid::from_u128(33),
                "roles": ["admin"],
                "permissions": ["keys:manage", "settings:manage", "time:read"]
            });
            (
                StatusCode::OK,
                [(header::CONTENT_TYPE, "application/json")],
                reply.to_string(),
            )
        }),
    );
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    format!("http://{addr}")
}

async fn start_vault_mcp(public_key_b64: &str) -> String {
    let verifier = Arc::new(Verifier::from_config("vault", &format!("k1={public_key_b64}")).unwrap());
    let mcp_config =
        timelex_mcp::Config::new(vec![PROVIDER_ORIGIN.to_string()], vec!["127.0.0.1".to_string()])
            .expect("valid timelex-mcp config");

    let app = timelex_mcp::router(&mcp_config, VaultMcpHandler).layer(middleware::from_fn(
        move |req: Request, next: Next| {
            let verifier = verifier.clone();
            require_gateway_token(verifier, req, next)
        },
    ));

    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    tokio::spawn(async move { axum::serve(listener, app).await.unwrap() });
    format!("http://{addr}")
}

fn build_gateway(private_key_pkcs8: &str, identity_url: &str, vault_url: &str) -> timelex_gateway::Gateway {
    timelex_gateway::app_with(Config {
        signer: Signer::from_base64("k1", private_key_pkcs8).unwrap(),
        operator_key_hashes: vec![sha256(OPERATOR_KEY.as_str())],
        service_urls: HashMap::from([
            ("identity".to_owned(), identity_url.to_owned()),
            ("vault".to_owned(), vault_url.to_owned()),
        ]),
        upstream_timeout: Duration::from_secs(5),
        rate_limit_per_minute: 600,
        rate_limit_burst: 120,
        internal_addr: "127.0.0.1:8089".parse().unwrap(),
    })
    .unwrap()
}

fn parse_mcp_json(body: &str) -> Value {
    let json_text = if body.trim_start().starts_with("data:") {
        body.lines()
            .find_map(|line| line.strip_prefix("data: "))
            .expect("SSE data line")
    } else {
        body
    };
    serde_json::from_str(json_text).expect("valid JSON-RPC payload")
}

fn tools_call_payload(name: &str, arguments: Value, with_meta: bool) -> Value {
    let mut params = json!({
        "name": name,
        "arguments": arguments
    });
    if with_meta {
        params["_meta"] = json!({
            "io.modelcontextprotocol/protocolVersion": PROTOCOL_VERSION,
            "io.modelcontextprotocol/clientInfo": { "name": "timelex-test", "version": "0.1.0" },
            "io.modelcontextprotocol/clientCapabilities": {}
        });
    }
    json!({
        "jsonrpc": "2.0",
        "id": 1,
        "method": "tools/call",
        "params": params
    })
}

async fn post_mcp(gateway: &Router, headers: &[(&str, &str)], body: Value) -> (StatusCode, String) {
    let mut req = Request::builder()
        .method(Method::POST)
        .uri("/mcp")
        .header(header::AUTHORIZATION, format!("Bearer {}", TENANT_KEY.as_str()))
        .header(header::CONTENT_TYPE, "application/json")
        .header(header::ACCEPT, "application/json, text/event-stream");
    for (k, v) in headers {
        req = req.header(*k, *v);
    }
    let response = gateway
        .clone()
        .oneshot(req.body(Body::from(body.to_string())).unwrap())
        .await
        .unwrap();
    let status = response.status();
    let bytes = response.into_body().collect().await.unwrap().to_bytes();
    (status, String::from_utf8_lossy(&bytes).into_owned())
}

#[tokio::test]
async fn post_mcp_dispatches_tool_call_end_to_end_through_timelex_mcp() {
    let kp = generate_keypair().unwrap();
    let identity_url = start_stub_identity().await;
    let vault_url = start_vault_mcp(&kp.public_base64).await;
    let gw = build_gateway(&kp.private_pkcs8_base64, &identity_url, &vault_url);

    let (status, text) = post_mcp(
        &gw.public,
        &[
            ("mcp-protocol-version", PROTOCOL_VERSION),
            ("mcp-method", "tools/call"),
            ("mcp-name", "list_secrets"),
            ("origin", PROVIDER_ORIGIN),
        ],
        tools_call_payload("list_secrets", json!({ "includeRevoked": true }), true),
    )
    .await;

    assert_eq!(status, StatusCode::OK, "unexpected response: {text}");
    let rpc = parse_mcp_json(&text);
    assert_eq!(rpc["jsonrpc"], "2.0");
    assert_eq!(rpc["id"], 1);
    let content_text = rpc["result"]["content"][0]["text"]
        .as_str()
        .expect("tool content text");
    let inner: Value = serde_json::from_str(content_text).unwrap();
    assert_eq!(inner["tool"], "list_secrets");
    assert_eq!(inner["includeRevoked"], true);
    assert_eq!(inner["secrets"], json!([]));

    let usage_resp = gw
        .internal
        .oneshot(
            Request::builder()
                .method(Method::GET)
                .uri("/internal/usage")
                .body(Body::empty())
                .unwrap(),
        )
        .await
        .unwrap();
    assert_eq!(usage_resp.status(), StatusCode::OK);
    let usage_bytes = usage_resp.into_body().collect().await.unwrap().to_bytes();
    let usage: Value = serde_json::from_slice(&usage_bytes).unwrap();
    assert_eq!(usage["totals"]["requests"], 1);
}

#[tokio::test]
async fn post_mcp_enforces_origin_and_protocol_metadata_in_timelex_mcp() {
    let kp = generate_keypair().unwrap();
    let identity_url = start_stub_identity().await;
    let vault_url = start_vault_mcp(&kp.public_base64).await;
    let gw = build_gateway(&kp.private_pkcs8_base64, &identity_url, &vault_url);

    // Disallowed Origin is rejected with 403 by timelex-mcp and relayed by the gateway.
    let (status, _) = post_mcp(
        &gw.public,
        &[
            ("mcp-protocol-version", PROTOCOL_VERSION),
            ("mcp-method", "tools/call"),
            ("mcp-name", "list_secrets"),
            ("origin", "https://evil.example"),
        ],
        tools_call_payload("list_secrets", json!({}), true),
    )
    .await;
    assert_eq!(status, StatusCode::FORBIDDEN);

    // Missing _meta on an otherwise valid tools/call is rejected by timelex-mcp.
    let (status, text) = post_mcp(
        &gw.public,
        &[
            ("mcp-protocol-version", PROTOCOL_VERSION),
            ("mcp-method", "tools/call"),
            ("mcp-name", "list_secrets"),
            ("origin", PROVIDER_ORIGIN),
        ],
        tools_call_payload("list_secrets", json!({}), false),
    )
    .await;
    assert!(
        status == StatusCode::BAD_REQUEST || status == StatusCode::UNPROCESSABLE_ENTITY,
        "expected 4xx when _meta is missing, got {status}: {text}"
    );
}

#[tokio::test]
async fn post_mcp_rejects_unrouted_methods_and_unconfigured_services() {
    let kp = generate_keypair().unwrap();
    let identity_url = start_stub_identity().await;
    let vault_url = start_vault_mcp(&kp.public_base64).await;
    let gw = build_gateway(&kp.private_pkcs8_base64, &identity_url, &vault_url);

    // tools/list is not routed at the gateway yet (501).
    let (status, _) = post_mcp(
        &gw.public,
        &[
            ("mcp-protocol-version", PROTOCOL_VERSION),
            ("mcp-method", "tools/list"),
            ("origin", PROVIDER_ORIGIN),
        ],
        json!({ "jsonrpc": "2.0", "id": 2, "method": "tools/list" }),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_IMPLEMENTED);

    // Unknown tool in contracts/mcp/routes.json returns 404.
    let (status, _) = post_mcp(
        &gw.public,
        &[
            ("mcp-protocol-version", PROTOCOL_VERSION),
            ("mcp-method", "tools/call"),
            ("mcp-name", "nonexistent_tool"),
            ("origin", PROVIDER_ORIGIN),
        ],
        tools_call_payload("nonexistent_tool", json!({}), true),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_FOUND);

    // Known tool whose service URL is not configured returns 501.
    let (status, _) = post_mcp(
        &gw.public,
        &[
            ("mcp-protocol-version", PROTOCOL_VERSION),
            ("mcp-method", "tools/call"),
            ("mcp-name", "search_matters"),
            ("origin", PROVIDER_ORIGIN),
        ],
        tools_call_payload("search_matters", json!({}), true),
    )
    .await;
    assert_eq!(status, StatusCode::NOT_IMPLEMENTED);
}
