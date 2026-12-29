use crate::net::{BodyPayload, PreparedRequest};
use anyhow::{anyhow, Result};
use reqwest::blocking::{Client, Response};
use reqwest::header::{HeaderMap, HeaderName, HeaderValue};
use std::time::Instant;

#[derive(Clone)]
pub struct HttpResult {
    pub status: u16,
    pub time_ms: u128,
    pub headers: Vec<(String, String)>,
    pub body: Vec<u8>,
    pub content_type: Option<String>,
}

pub fn client() -> Result<Client> {
    Ok(Client::builder()
        .danger_accept_invalid_certs(true)
        .connect_timeout(std::time::Duration::from_secs(30))
        .build()?)
}

pub fn header_map(headers: &[(String, String)]) -> HeaderMap {
    let mut map = HeaderMap::new();
    for (k, v) in headers {
        if let (Ok(name), Ok(val)) = (HeaderName::from_bytes(k.as_bytes()), HeaderValue::from_str(v)) {
            map.insert(name, val);
        }
    }
    map
}

pub fn build_request(client: &Client, prep: &PreparedRequest) -> Result<reqwest::blocking::RequestBuilder> {
    let url = reqwest::Url::parse(&prep.url).map_err(|e| anyhow!("URL 无效: {}", e))?;
    let headers = header_map(&prep.headers);
    let builder = client.request(reqwest::Method::from_bytes(prep.method.as_bytes())?, url).headers(headers);
    let builder = match &prep.body {
        BodyPayload::None => builder,
        BodyPayload::Raw(bytes, ct) => {
            let mut b = builder.body(bytes.clone());
            if let Some(ct) = ct {
                b = b.header(reqwest::header::CONTENT_TYPE, ct);
            }
            b
        }
        BodyPayload::Urlencoded(pairs) => {
            let form: Vec<(&str, &str)> = pairs.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
            builder.form(&form)
        }
        BodyPayload::FormData { fields, files } => {
            let mut form = reqwest::blocking::multipart::Form::new();
            for (k, v) in fields {
                form = form.text(k.clone(), v.clone());
            }
            for (k, path) in files {
                form = form.file(k.clone(), path)?;
            }
            builder.multipart(form)
        }
        BodyPayload::Binary(path) => builder.body(std::fs::read(path)?),
    };
    Ok(builder)
}

pub fn send(prep: PreparedRequest) -> HttpResult {
    let start = Instant::now();
    match try_send(&prep) {
        Ok(resp) => {
            let status = resp.status().as_u16();
            let headers = resp_headers(&resp);
            let ct = resp.headers().get(reqwest::header::CONTENT_TYPE).and_then(|v| v.to_str().ok()).map(|s| s.to_string());
            let body = resp.bytes().map(|b| b.to_vec()).unwrap_or_default();
            HttpResult { status, time_ms: start.elapsed().as_millis(), headers, body, content_type: ct }
        }
        Err(e) => HttpResult { status: 0, time_ms: start.elapsed().as_millis(), headers: vec![], body: e.to_string().into_bytes(), content_type: None },
    }
}

fn try_send(prep: &PreparedRequest) -> Result<Response> {
    let client = client()?;
    let builder = build_request(&client, prep)?;
    let resp = builder.send()?;
    Ok(resp)
}

pub fn resp_headers(resp: &Response) -> Vec<(String, String)> {
    let mut out = Vec::new();
    for (k, v) in resp.headers() {
        out.push((k.to_string(), String::from_utf8_lossy(v.as_bytes()).to_string()));
    }
    out.sort_by(|a, b| a.0.to_lowercase().cmp(&b.0.to_lowercase()));
    out
}

pub fn open_stream(prep: &PreparedRequest) -> Result<(u16, Vec<(String, String)>, Response)> {
    let client = client()?;
    let builder = build_request(&client, prep)?;
    let resp = builder.send()?;
    let status = resp.status().as_u16();
    let headers = resp_headers(&resp);
    Ok((status, headers, resp))
}
