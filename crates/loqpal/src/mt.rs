//! Native translation proxy: routing, upstream forwarding and batch translation.
//! Replaces the former Python/uvicorn adapter so the proxy needs no external runtime.
use crate::runtime::secret;
use anyhow::{anyhow, Result};
use axum::{
    body::Body,
    extract::{connect_info::ConnectInfo, State},
    http::{HeaderMap, StatusCode},
    response::{IntoResponse, Response},
    routing::{get, post},
    Router,
};
use futures_util::StreamExt;
use serde_json::{json, Value};
use std::{net::SocketAddr, sync::Arc};

#[derive(Clone)]
pub struct Config {
    pub host: String,
    pub port: u16,
    pub model: String,
    pub credential: String,
    pub upstream: String,
}

fn error(status: StatusCode, code: &str) -> Response {
    (status, axum::Json(json!({"error": code}))).into_response()
}

/// Loopback peers are trusted; remote callers must present the current key.
fn authorize(
    peer: SocketAddr,
    headers: &HeaderMap,
    credential: &str,
) -> Result<Option<String>, Response> {
    let key =
        secret(credential).map_err(|e| error(StatusCode::SERVICE_UNAVAILABLE, &e.to_string()))?;
    if !peer.ip().is_loopback() {
        let expect = format!("Bearer {}", key);
        let got = headers
            .get("authorization")
            .and_then(|v| v.to_str().ok())
            .unwrap_or("");
        if key.is_empty() || got != expect {
            return Err(error(StatusCode::UNAUTHORIZED, "Unauthorized"));
        }
    }
    Ok(Some(key))
}

fn upstream_header(key: &Option<String>) -> Option<String> {
    key.as_ref()
        .filter(|k| !k.is_empty())
        .map(|k| format!("Bearer {k}"))
}

pub fn build_chat_body(data: Value, model: &str, pdf: bool) -> Value {
    let mut data = data;
    let need_model = !data.get("model").map(|m| m.is_string()).unwrap_or(false);
    let need_temp = data.get("temperature").is_none();
    let need_kw = pdf
        || !data
            .get("chat_template_kwargs")
            .map(|v| v.is_object())
            .unwrap_or(false);
    if let Some(obj) = data.as_object_mut() {
        if need_model {
            obj.insert("model".into(), json!(model));
        }
        if need_temp {
            obj.insert("temperature".into(), json!(0.1));
        }
        if need_kw {
            obj.insert(
                "chat_template_kwargs".into(),
                json!({"enable_thinking": false}),
            );
        }
    }
    data
}

/// Strip a leading "N." / "N．" / "N、" enumerator, returning the 0-based index and remainder.
fn leading_index(line: &str) -> Option<(usize, &str)> {
    let mut digits = String::new();
    for (i, c) in line.char_indices() {
        if c.is_ascii_digit() && digits.len() < 9 {
            digits.push(c);
        } else if matches!(c, '.' | '．' | '、') && !digits.is_empty() {
            let n: usize = digits.parse().ok()?;
            if n == 0 {
                return None;
            }
            return Some((n - 1, line[i + c.len_utf8()..].trim_start()));
        } else {
            return None;
        }
    }
    None
}

// Retained translation helper; the streaming path inlines the same logic today.
#[allow(dead_code)]
pub fn strip_num(line: &str) -> String {
    leading_index(line)
        .map(|(_, r)| r.to_string())
        .unwrap_or_else(|| line.to_string())
}

/// Remove repeated leading enumerators (the local model sometimes doubles "N.").
fn strip_all(line: &str) -> String {
    let mut s = line.trim().to_string();
    while let Some((_, r)) = leading_index(&s) {
        let next = r.to_string();
        if next == s {
            break;
        }
        s = next;
    }
    s
}

pub fn parse_line(line: &str) -> Option<(usize, String)> {
    let (i, rest) = leading_index(line)?;
    Some((i, rest.to_string()))
}

pub fn translations(answer: &str, count: usize) -> Vec<String> {
    let lines: Vec<&str> = answer
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .collect();
    if count == 1 {
        return vec![lines
            .iter()
            .map(|l| strip_all(l))
            .collect::<Vec<_>>()
            .join("\n")];
    }
    let mut results = vec![String::new(); count];
    let parsed: Vec<Option<(usize, String)>> = lines.iter().map(|l| parse_line(l)).collect();
    if parsed.iter().any(|p| p.is_some()) {
        let mut index: Option<usize> = None;
        for (line, p) in lines.iter().zip(parsed) {
            let text = match p {
                Some((i, rest)) => {
                    index = Some(i);
                    strip_all(&rest)
                }
                None => match index {
                    Some(_) => (*line).to_string(),
                    None => continue,
                },
            };
            if let Some(i) = index {
                if i < count {
                    results[i] = format!("{}\n{}", results[i], text).trim().to_string();
                }
            }
        }
    } else {
        for (i, l) in lines.iter().take(count).enumerate() {
            results[i] = l.to_string();
        }
    }
    results
}

pub fn prompt(source: &str, target: &str, texts: &[&str], placeholders: &[Value]) -> String {
    let lang = |c: &str| -> String {
        LANGUAGES
            .iter()
            .find(|(k, _)| *k == c)
            .map(|(_, v)| v.to_string())
            .unwrap_or_else(|| c.to_string())
    };
    let mut out = vec![
        format!("Translate from {} to {}.", lang(source), lang(target)),
        "Return only the translated texts, one numbered line per item, in the original order."
            .to_string(),
    ];
    if placeholders.len() == 2 {
        let a = placeholders[0].as_str().unwrap_or("");
        let b = placeholders[1].as_str().unwrap_or("");
        out.push(format!("Keep placeholders like {a}N{b} unchanged."));
    } else if placeholders.len() == 3 && !placeholders[2].as_str().unwrap_or("").is_empty() {
        let tag = placeholders[2].as_str().unwrap_or("");
        out.push(format!("Preserve tags like <{tag}N></{tag}N> exactly."));
    }
    for (i, t) in texts.iter().enumerate() {
        out.push(format!("{}. {}", i + 1, t));
    }
    out.join("\n")
}

const LANGUAGES: &[(&str, &str)] = &[
    ("zh", "Chinese"),
    ("zh-CN", "Simplified Chinese"),
    ("zh-TW", "Traditional Chinese"),
    ("en", "English"),
    ("ja", "Japanese"),
    ("ko", "Korean"),
    ("fr", "French"),
    ("de", "German"),
    ("es", "Spanish"),
    ("ru", "Russian"),
    ("it", "Italian"),
    ("pt", "Portuguese"),
    ("ar", "Arabic"),
    ("th", "Thai"),
    ("vi", "Vietnamese"),
    ("id", "Indonesian"),
    ("ms", "Malay"),
    ("tr", "Turkish"),
    ("nl", "Dutch"),
    ("pl", "Polish"),
    ("uk", "Ukrainian"),
    ("hi", "Hindi"),
];

async fn forward(
    cfg: Arc<Config>,
    key: Option<String>,
    path: &str,
    body: Option<Value>,
) -> Response {
    let client = reqwest::Client::builder()
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .unwrap_or_default();
    let url = format!("{}{}", cfg.upstream, path);
    let mut req = if body.is_some() {
        client.post(url)
    } else {
        client.get(url)
    };
    if let Some(h) = upstream_header(&key) {
        req = req.header("authorization", h);
    }
    let req = match &body {
        Some(b) => req.json(b).build(),
        None => req.build(),
    };
    let req = match req {
        Ok(r) => r,
        Err(e) => return error(StatusCode::BAD_GATEWAY, &anyhow!(e).to_string()),
    };
    let resp = match client.execute(req).await {
        Ok(r) => r,
        Err(e) => return error(StatusCode::BAD_GATEWAY, &anyhow!(e).to_string()),
    };
    let status = StatusCode::from_u16(resp.status().as_u16()).unwrap_or(StatusCode::BAD_GATEWAY);
    let ctype = resp
        .headers()
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("application/json")
        .to_string();
    if body.is_some() {
        // stream the body straight through (SSE friendly)
        let stream = resp
            .bytes_stream()
            .map(|r| r.map_err(std::io::Error::other));
        return Response::builder()
            .status(status)
            .header("content-type", ctype)
            .body(Body::from_stream(stream))
            .unwrap_or_else(|_| error(StatusCode::BAD_GATEWAY, "stream"));
    }
    match resp.text().await {
        Ok(text) => Response::builder()
            .status(status)
            .header("content-type", ctype)
            .body(Body::from(text))
            .unwrap_or_else(|_| error(StatusCode::BAD_GATEWAY, "body")),
        Err(_) => error(StatusCode::BAD_GATEWAY, "body"),
    }
}

async fn health() -> Response {
    axum::Json(json!({
        "status": "ok", "service": "loqpal-translation-proxy", "runtime": "rust",
        "endpoints": {"immersive_translate": ["/translate", "/v1/chat/completions"], "pdf2zh_nothink": "/pdf2zh/v1"}
    }))
    .into_response()
}

async fn models(
    State(cfg): State<Arc<Config>>,
    ci: ConnectInfo<SocketAddr>,
    headers: HeaderMap,
) -> Response {
    let key = match authorize(ci.0, &headers, &cfg.credential) {
        Ok(k) => k,
        Err(r) => return r,
    };
    forward(cfg, key, "/v1/models", None).await
}

async fn chat(
    State(cfg): State<Arc<Config>>,
    ci: ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    body: String,
) -> Response {
    let key = match authorize(ci.0, &headers, &cfg.credential) {
        Ok(k) => k,
        Err(r) => return r,
    };
    let data: Value = serde_json::from_str(&body).unwrap_or(json!({}));
    let data = build_chat_body(data, &cfg.model, false);
    forward(cfg, key, "/v1/chat/completions", Some(data)).await
}

async fn chat_pdf(
    State(cfg): State<Arc<Config>>,
    ci: ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    body: String,
) -> Response {
    let key = match authorize(ci.0, &headers, &cfg.credential) {
        Ok(k) => k,
        Err(r) => return r,
    };
    let data: Value = serde_json::from_str(&body).unwrap_or(json!({}));
    let data = build_chat_body(data, &cfg.model, true);
    forward(cfg, key, "/v1/chat/completions", Some(data)).await
}

async fn translate(
    State(cfg): State<Arc<Config>>,
    ci: ConnectInfo<SocketAddr>,
    headers: HeaderMap,
    body: String,
) -> Response {
    let key = match authorize(ci.0, &headers, &cfg.credential) {
        Ok(k) => k,
        Err(r) => return r,
    };
    let body: Value = match serde_json::from_str(&body) {
        Ok(v) => v,
        Err(_) => {
            return error(
                StatusCode::UNPROCESSABLE_ENTITY,
                "Invalid translation input",
            )
        }
    };
    let source = body
        .get("source_lang")
        .and_then(Value::as_str)
        .unwrap_or("auto");
    let target = body
        .get("target_lang")
        .and_then(Value::as_str)
        .unwrap_or("en");
    let texts = match body.get("text_list").and_then(Value::as_array) {
        Some(t) => t,
        None => {
            return error(
                StatusCode::UNPROCESSABLE_ENTITY,
                "Invalid translation input",
            )
        }
    };
    let markers = body
        .get("placeholders")
        .and_then(Value::as_array)
        .cloned()
        .unwrap_or_default();
    if texts.is_empty() {
        return axum::Json(json!({"translations": []})).into_response();
    }
    let refs: Vec<&str> = texts.iter().filter_map(Value::as_str).collect();
    if refs.len() != texts.len() {
        return error(
            StatusCode::UNPROCESSABLE_ENTITY,
            "Invalid translation input",
        );
    }
    let message = json!({"role": "user", "content": prompt(source, target, &refs, &markers)});
    let payload = build_chat_body(
        json!({"messages": [message], "top_p": 0.9, "max_tokens": 4096}),
        &cfg.model,
        false,
    );
    let resp = forward(cfg, key, "/v1/chat/completions", Some(payload)).await;
    let (parts, body) = resp.into_parts();
    let bytes = match axum::body::to_bytes(body, 2 * 1024 * 1024).await {
        Ok(b) => b,
        Err(_) => return error(StatusCode::BAD_GATEWAY, "Translation unavailable"),
    };
    let v: Value = match serde_json::from_slice(&bytes) {
        Ok(v) => v,
        Err(_) => return error(StatusCode::BAD_GATEWAY, "Translation unavailable"),
    };
    let answer = v["choices"][0]["message"]["content"].as_str().unwrap_or("");
    let answer = strip_think(answer);
    let out: Vec<Value> = translations(&answer, refs.len())
        .into_iter()
        .map(|t| json!({"detected_source_lang": source, "text": t}))
        .collect();
    let _ = parts;
    axum::Json(json!({"translations": out})).into_response()
}

fn strip_think(s: &str) -> String {
    if let Some(start) = s.find("<think>") {
        if let Some(end) = s[start..].find("</think>") {
            let mut out = s[..start].to_string();
            out.push_str(&s[start + end + "</think>".len()..]);
            return out;
        }
    }
    s.to_string()
}

pub fn router(cfg: Config) -> Router {
    let cfg = Arc::new(cfg);
    Router::new()
        .route("/", get(health).post(translate))
        .route("/translate", post(translate))
        .route("/v1/models", get(models))
        .route("/pdf2zh/v1/models", get(models))
        .route("/v1/chat/completions", post(chat))
        .route("/pdf2zh/v1/chat/completions", post(chat_pdf))
        .with_state(cfg)
}

pub async fn serve(cfg: Config) -> Result<()> {
    let addr: SocketAddr = format!("{}:{}", cfg.host, cfg.port).parse()?;
    let listener = tokio::net::TcpListener::bind(addr).await?;
    let app = router(cfg).into_make_service_with_connect_info::<SocketAddr>();
    axum::serve(listener, app).await?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn chat_body_pins_model_and_disables_thinking() {
        let v = build_chat_body(json!({"messages": []}), "alias", false);
        assert_eq!(v["model"], "alias");
        assert_eq!(v["temperature"], 0.1);
        assert_eq!(v["chat_template_kwargs"]["enable_thinking"], false);
        let v2 = build_chat_body(
            json!({"model": "x", "chat_template_kwargs": {"enable_thinking": true}}),
            "alias",
            false,
        );
        assert_eq!(v2["model"], "x");
        assert_eq!(v2["chat_template_kwargs"]["enable_thinking"], true);
    }
    #[test]
    fn translation_parsing_matches_protocol() {
        assert_eq!(translations("1. 你好\n2. 再见", 2), vec!["你好", "再见"]);
        assert_eq!(translations("你好", 1), vec!["你好"]);
        assert_eq!(translations("1. a\nb\n2. c", 2), vec!["a\nb", "c"]);
        assert_eq!(translations("x\ny", 2), vec!["x", "y"]);
        // the local model sometimes doubles its own enumerator
        assert_eq!(translations("1. 1. 你好", 1), vec!["你好"]);
        assert_eq!(translations("1. 1. a\n2. 2. b", 2), vec!["a", "b"]);
    }
}
