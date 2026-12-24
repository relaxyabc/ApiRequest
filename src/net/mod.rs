pub mod http;
pub mod sio;
pub mod sse;
pub mod ws;

use crate::model::{AuthType, BodyType, RawType, Request};
use crate::vars::render;
use anyhow::{bail, Result};
use std::collections::BTreeMap;
use std::path::PathBuf;

pub enum BodyPayload {
    None,
    Raw(Vec<u8>, Option<String>),
    Urlencoded(Vec<(String, String)>),
    FormData { fields: Vec<(String, String)>, files: Vec<(String, PathBuf)> },
    Binary(PathBuf),
}

pub struct PreparedRequest {
    pub method: String,
    pub url: String,
    pub headers: Vec<(String, String)>,
    pub body: BodyPayload,
}

/// Merge params into the URL, keeping params already present in the URL string.
fn merge_url(url: &str, params: &[(String, String)]) -> String {
    if params.is_empty() {
        return url.to_string();
    }
    let mut out = url.to_string();
    let query: Vec<String> = params
        .iter()
        .map(|(k, v)| {
            let k = urlencode(k);
            let v = urlencode(v);
            if v.is_empty() {
                k
            } else {
                format!("{}={}", k, v)
            }
        })
        .collect();
    let sep = if out.contains('?') { '&' } else { '?' };
    if out.ends_with('?') || out.ends_with('&') {
        out.push_str(&query.join("&"));
    } else {
        out.push(sep);
        out.push_str(&query.join("&"));
    }
    out
}

/// Only encode characters that would break the query string.
fn urlencode(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' | b'~' | b':' | b'/' | b'@' | b'!' | b'$' | b'&' | b'\'' | b'(' | b')' | b'*' | b',' | b';' | b'=' => {
                out.push(b as char)
            }
            _ => out.push_str(format!("%{:02X}", b).as_str()),
        }
    }
    out
}

pub fn build_prepared(req: &Request, vars: &BTreeMap<String, String>) -> Result<PreparedRequest> {
    let mut headers: Vec<(String, String)> = Vec::new();
    for h in req.headers.iter().filter(|h| h.enabled && !h.key.trim().is_empty()) {
        headers.push((h.key.trim().to_string(), render(&h.value, vars)));
    }

    let params: Vec<(String, String)> = req
        .params
        .iter()
        .filter(|p| p.enabled && !p.key.trim().is_empty())
        .map(|p| (p.key.trim().to_string(), render(&p.value, vars)))
        .collect();

    let mut url = render(req.url.trim(), vars);
    let body = build_body(req, vars)?;
    if let BodyPayload::Raw(_, Some(ct)) = &body {
        if !headers.iter().any(|(k, _)| k.eq_ignore_ascii_case("content-type")) {
            headers.push(("Content-Type".into(), ct.clone()));
        }
    }

    match req.auth.get_type() {
        AuthType::None => {}
        AuthType::Basic => {
            let raw = format!("{}:{}", render(&req.auth.username, vars), render(&req.auth.password, vars));
            headers.push(("Authorization".into(), format!("Basic {}", base64(raw.as_bytes()))));
        }
        AuthType::Bearer => {
            headers.push(("Authorization".into(), format!("Bearer {}", render(&req.auth.token, vars))));
        }
        AuthType::Apikey => {
            let key = render(&req.auth.key, vars);
            let value = render(&req.auth.value, vars);
            if !key.is_empty() {
                if req.auth.placement == "query" {
                    params_push(&mut url, &key, &value);
                } else {
                    headers.push((key, value));
                }
            }
        }
    }

    let url = merge_url(&url, &params);
    let method = if req.method.is_empty() { "GET".to_string() } else { req.method.to_uppercase() };

    Ok(PreparedRequest { method, url, headers, body })
}

fn params_push(url: &mut String, key: &str, value: &str) {
    let pair = format!("{}={}", urlencode(key), urlencode(value));
    if url.contains('?') {
        url.push('&');
    } else {
        url.push('?');
    }
    url.push_str(&pair);
}

fn build_body(req: &Request, vars: &BTreeMap<String, String>) -> Result<BodyPayload> {
    let body = &req.body;
    match body.get_type() {
        BodyType::None => Ok(BodyPayload::None),
        BodyType::Urlencoded => Ok(BodyPayload::Urlencoded(
            body.urlencoded
                .iter()
                .filter(|k| k.enabled && !k.key.trim().is_empty())
                .map(|k| (k.key.trim().to_string(), render(&k.value, vars)))
                .collect(),
        )),
        BodyType::FormData => {
            let mut fields = Vec::new();
            let mut files = Vec::new();
            for f in body.form.iter().filter(|f| f.enabled && !f.key.trim().is_empty()) {
                if f.is_file {
                    let path = PathBuf::from(render(&f.value, vars));
                    if !path.exists() {
                        bail!("表单文件不存在: {}", path.display());
                    }
                    files.push((f.key.trim().to_string(), path));
                } else {
                    fields.push((f.key.trim().to_string(), render(&f.value, vars)));
                }
            }
            Ok(BodyPayload::FormData { fields, files })
        }
        BodyType::Raw => {
            let text = render(&body.raw, vars);
            let ct = match body.get_raw_type() {
                RawType::Auto => None,
                t => t.content_type().map(|s| s.to_string()),
            };
            Ok(BodyPayload::Raw(text.into_bytes(), ct))
        }
        BodyType::Binary => {
            let path = PathBuf::from(render(&body.binary_path, vars));
            if !path.exists() {
                bail!("二进制文件不存在: {}", path.display());
            }
            Ok(BodyPayload::Binary(path))
        }
    }
}

pub fn base64(input: &[u8]) -> String {
    const TABLE: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity((input.len() + 2) / 3 * 4);
    for chunk in input.chunks(3) {
        let b0 = chunk[0] as u32;
        let b1 = chunk.get(1).copied().unwrap_or(0) as u32;
        let b2 = chunk.get(2).copied().unwrap_or(0) as u32;
        let n = (b0 << 16) | (b1 << 8) | b2;
        out.push(TABLE[(n >> 18) as usize & 63] as char);
        out.push(TABLE[(n >> 12) as usize & 63] as char);
        out.push(if chunk.len() > 1 { TABLE[(n >> 6) as usize & 63] as char } else { '=' });
        out.push(if chunk.len() > 2 { TABLE[n as usize & 63] as char } else { '=' });
    }
    out
}

pub fn format_size(bytes: usize) -> String {
    if bytes < 1024 {
        format!("{} B", bytes)
    } else if bytes < 1024 * 1024 {
        format!("{:.1} KB", bytes as f64 / 1024.0)
    } else {
        format!("{:.2} MB", bytes as f64 / 1024.0 / 1024.0)
    }
}

pub fn pretty_body(body: &[u8], content_type: Option<&str>) -> String {
    let is_json = content_type.map(|c| c.contains("json")).unwrap_or(false)
        || body.first().map(|b| *b == b'{' || *b == b'[').unwrap_or(false);
    if is_json {
        if let Ok(v) = serde_json::from_slice::<serde_json::Value>(body) {
            return serde_json::to_string_pretty(&v).unwrap_or_default();
        }
    }
    String::from_utf8_lossy(body).to_string()
}
