pub mod apifox;
pub mod curl;
pub mod export;
pub mod openapi;
pub mod postman;
pub mod yapi;

use crate::model::Node;
use anyhow::Result;
use serde_json::Value;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Format {
    Swagger,
    Postman,
    Apifox,
    YApi,
    Curl,
}

impl Format {
    pub fn id(self) -> &'static str {
        match self {
            Format::Swagger => "swagger",
            Format::Postman => "postman",
            Format::Apifox => "apifox",
            Format::YApi => "yapi",
            Format::Curl => "curl",
        }
    }
    pub fn from_id(s: &str) -> Format {
        match s {
            "postman" => Format::Postman,
            "apifox" => Format::Apifox,
            "yapi" => Format::YApi,
            "curl" => Format::Curl,
            _ => Format::Swagger,
        }
    }
    pub fn from_file_name(name: &str) -> Format {
        let n = name.to_lowercase();
        if n.contains("postman") {
            Format::Postman
        } else if n.contains("apifox") {
            Format::Apifox
        } else if n.contains("yapi") {
            Format::YApi
        } else {
            Format::Swagger
        }
    }
}

/// Parse JSON or YAML text into a JSON value.
pub fn parse_doc(text: &str) -> Option<Value> {
    if let Ok(v) = serde_json::from_str::<Value>(text) {
        return Some(v);
    }
    serde_yaml_ng::from_str::<Value>(text).ok()
}

/// Convert YAML input to JSON text so the JSON-based importers can consume it.
fn normalize(text: &str) -> String {
    if serde_json::from_str::<Value>(text).is_ok() {
        return text.to_string();
    }
    match serde_yaml_ng::from_str::<Value>(text) {
        Ok(v) => serde_json::to_string(&v).unwrap_or_else(|_| text.to_string()),
        Err(_) => text.to_string(),
    }
}

/// Guess the format from the document content; used when the user does not pick one explicitly.
pub fn detect(text: &str) -> Option<Format> {
    let doc: Value = parse_doc(text)?;
    let schema = doc.pointer("/info/schema").and_then(Value::as_str).unwrap_or("");
    if schema.contains("postman") || doc.get("requests").is_some() && doc.get("info").is_some() {
        return Some(Format::Postman);
    }
    if doc.get("apiCollection").is_some() {
        return Some(Format::Apifox);
    }
    if doc.get("swagger").is_some() || doc.get("openapi").is_some() {
        return Some(Format::Swagger);
    }
    if doc.get("list").and_then(Value::as_array).is_some() && doc.get("list").and_then(Value::as_array).map(|a| a.iter().any(|i| i.get("req_query").is_some() || i.get("req_body_other").is_some())).unwrap_or(false) {
        return Some(Format::YApi);
    }
    if let Some(arr) = doc.as_array() {
        if arr.iter().any(|i| i.get("path").is_some() && (i.get("req_query").is_some() || i.get("req_body_other").is_some())) {
            return Some(Format::YApi);
        }
    }
    None
}

pub fn import_text(format: Format, text: &str, base_var: Option<&str>) -> Result<Vec<Node>> {
    if format != Format::Curl {
        let normalized = normalize(text);
        let t = normalized.as_str();
        return match format {
            Format::Swagger => openapi::import(t, base_var),
            Format::Postman => postman::import(t),
            Format::Apifox => apifox::import(t, base_var),
            Format::YApi => yapi::import(t),
            Format::Curl => unreachable!(),
        };
    }
    match format {
        Format::Swagger => openapi::import(text, base_var),
        Format::Postman => postman::import(text),
        Format::Apifox => apifox::import(text, base_var),
        Format::YApi => yapi::import(text),
        Format::Curl => {
            let nodes = curl::split_commands(text).iter().map(|c| curl::parse(c).map(crate::model::Node::leaf)).collect::<Result<Vec<_>>>()?;
            Ok(nodes)
        }
    }
}
