use crate::model::{AuthType, BodyType, Kind, Project, RawType, Request};
use serde_json::{json, Map, Value};
use std::collections::{BTreeMap, HashSet};

/// Export selected HTTP requests as an OpenAPI 3.0.2 document.
pub fn export(project: &Project, selected: &HashSet<String>) -> Value {
    let mut requests: Vec<(Vec<String>, Request)> = Vec::new();
    crate::model::walk_requests(&project.root, &mut Vec::new(), &mut requests);
    let requests: Vec<(Vec<String>, Request)> = requests.into_iter().filter(|(_, r)| r.kind == Kind::Http && (selected.is_empty() || selected.contains(&r.id))).collect();

    let base = default_base(project, &requests);
    let mut paths: BTreeMap<String, Map<String, Value>> = BTreeMap::new();
    let mut tags: BTreeMap<String, Value> = BTreeMap::new();
    let mut schemes: Map<String, Value> = Map::new();
    let mut path_items_servers: BTreeMap<String, Vec<Value>> = BTreeMap::new();

    for (folder, req) in &requests {
        let (origin, path, inline_query) = split_url(&req.url);
        let op_id = format!("{}{}", capitalize(&req.name).replace(' ', "_"), short_id(&req.id));
        let mut op = Map::new();
        op.insert("summary".into(), json!(req.name));
        op.insert("operationId".into(), json!(op_id));
        if !req.desc.is_empty() {
            op.insert("description".into(), json!(req.desc));
        }
        if let Some(tag) = folder.first() {
            op.insert("tags".into(), json!([tag]));
            tags.entry(tag.clone()).or_insert_with(|| json!({"name": tag}));
        }

        let mut parameters: Vec<Value> = Vec::new();
        let remaining_path = path.clone();
        for p in req.params.iter().filter(|p| p.enabled && !p.key.trim().is_empty()) {
            let key = p.key.trim();
            let placeholder = format!("{{{}}}", key);
            if remaining_path.contains(&placeholder) {
                parameters.push(json!({"name": key, "in": "path", "required": true, "schema": {"type": "string"}, "example": p.value}));
            } else {
                parameters.push(json!({"name": key, "in": "query", "schema": {"type": "string"}, "example": p.value}));
            }
        }
        // path params that exist in the URL but not in the params list
        let mut scan = remaining_path.clone();
        while let Some(start) = scan.find('{') {
            let Some(end_rel) = scan[start..].find('}') else { break };
            let name = scan[start + 1..start + end_rel].to_string();
            if !parameters.iter().any(|p| p.get("name").and_then(Value::as_str) == Some(name.as_str()) && p.get("in").and_then(Value::as_str) == Some("path")) {
                parameters.push(json!({"name": name, "in": "path", "required": true, "schema": {"type": "string"}}));
            }
            scan = scan[start + end_rel + 1..].to_string();
        }
        for h in req.headers.iter().filter(|h| h.enabled && !h.key.trim().is_empty()) {
            let key = h.key.trim();
            if key.eq_ignore_ascii_case("content-type") || key.eq_ignore_ascii_case("authorization") {
                continue;
            }
            parameters.push(json!({"name": key, "in": "header", "schema": {"type": "string"}, "example": h.value}));
        }
        if !parameters.is_empty() {
            op.insert("parameters".into(), Value::Array(parameters));
        }

        let body = &req.body;
        match body.get_type() {
            BodyType::Raw => {
                let content_type = match body.get_raw_type() {
                    RawType::Json => "application/json",
                    RawType::Xml => "application/xml",
                    RawType::Html => "text/html",
                    RawType::Auto => {
                        if body.raw.trim_start().starts_with('{') || body.raw.trim_start().starts_with('[') {
                            "application/json"
                        } else {
                            "text/plain"
                        }
                    }
                    RawType::Text => "text/plain",
                };
                let mut media = Map::new();
                if content_type == "application/json" {
                    if let Ok(v) = serde_json::from_str::<Value>(&body.raw) {
                        media.insert("example".into(), v);
                    }
                } else {
                    media.insert("example".into(), json!(body.raw));
                }
                media.insert("schema".into(), if content_type == "application/json" { json!({"type": "object"}) } else { json!({"type": "string"}) });
                op.insert("requestBody".into(), json!({"content": {content_type: media}}));
            }
            BodyType::Urlencoded => {
                let mut props = Map::new();
                for kv in body.urlencoded.iter().filter(|k| k.enabled && !k.key.trim().is_empty()) {
                    props.insert(kv.key.trim().to_string(), json!({"type": "string", "example": kv.value}));
                }
                op.insert(
                    "requestBody".into(),
                    json!({"content": {"application/x-www-form-urlencoded": {"schema": {"type": "object", "properties": props}}}}),
                );
            }
            BodyType::FormData => {
                let mut props = Map::new();
                for f in body.form.iter().filter(|f| f.enabled && !f.key.trim().is_empty()) {
                    if f.is_file {
                        props.insert(f.key.trim().to_string(), json!({"type": "string", "format": "binary"}));
                    } else {
                        props.insert(f.key.trim().to_string(), json!({"type": "string", "example": f.value}));
                    }
                }
                op.insert("requestBody".into(), json!({"content": {"multipart/form-data": {"schema": {"type": "object", "properties": props}}}}));
            }
            BodyType::Binary => {
                op.insert("requestBody".into(), json!({"content": {"application/octet-stream": {"schema": {"type": "string", "format": "binary"}}}}));
            }
            BodyType::None => {}
        }

        match req.auth.get_type() {
            AuthType::Basic => {
                schemes.insert("basicAuth".into(), json!({"type": "http", "scheme": "basic"}));
                op.insert("security".into(), json!([{"basicAuth": []}]));
            }
            AuthType::Bearer => {
                schemes.insert("bearerAuth".into(), json!({"type": "http", "scheme": "bearer"}));
                op.insert("security".into(), json!([{"bearerAuth": []}]));
            }
            AuthType::Apikey => {
                let name = if req.auth.key.trim().is_empty() { "apiKey" } else { req.auth.key.trim() };
                let scheme_name = format!("apiKey_{}", sanitize(name));
                schemes.insert(
                    scheme_name.clone(),
                    json!({"type": "apiKey", "name": name, "in": if req.auth.placement == "query" {"query"} else {"header"}}),
                );
                op.insert("security".into(), json!([{scheme_name: []}]));
            }
            AuthType::None => {}
        }

        let method = req.method.to_lowercase();
        let path_key = if inline_query { req.url.clone() } else { path };
        let entry = paths.entry(path_key.clone()).or_default();
        entry.insert(method, Value::Object(op));
        if let Some(o) = origin {
            if Some(o.as_str()) != base.as_deref() && !inline_query {
                let servers = path_items_servers.entry(path_key).or_default();
                if !servers.iter().any(|s| s.get("url").and_then(Value::as_str) == Some(o.as_str())) {
                    servers.push(json!({"url": o}));
                }
            }
        }
    }

    let mut root = Map::new();
    root.insert("openapi".into(), json!("3.0.2"));
    root.insert("info".into(), json!({"title": project.name, "version": "1.0.0"}));
    if let Some(b) = base {
        root.insert("servers".into(), json!([{"url": b}]));
    }
    if !tags.is_empty() {
        root.insert("tags".into(), Value::Array(tags.into_values().collect()));
    }
    let mut paths_obj = Map::new();
    for (k, v) in paths {
        let mut item = v;
        if let Some(servers) = path_items_servers.remove(&k) {
            item.insert("servers".into(), Value::Array(servers));
        }
        paths_obj.insert(k, Value::Object(item));
    }
    root.insert("paths".into(), Value::Object(paths_obj));
    if !schemes.is_empty() {
        root.insert("components".into(), json!({"securitySchemes": schemes}));
    }
    Value::Object(root)
}

/// Pick a server URL: `baseUrl`-like env var if present, otherwise the most common origin.
fn default_base(project: &Project, requests: &[(Vec<String>, Request)]) -> Option<String> {
    let env = project.envs.get(project.active_env);
    if let Some(env) = env {
        for kv in &env.vars {
            let k = kv.key.trim().to_lowercase();
            if kv.enabled && (k == "baseurl" || k == "base_url" || k == "host") && !kv.value.trim().is_empty() {
                return Some(kv.value.trim().trim_end_matches('/').to_string());
            }
        }
    }
    let mut counts: BTreeMap<String, usize> = BTreeMap::new();
    for (_, r) in requests {
        if let (Some(o), _, _) = split_url(&r.url) {
            *counts.entry(o).or_default() += 1;
        }
    }
    counts.into_iter().max_by_key(|(_, c)| *c).map(|(o, _)| o)
}

fn split_url(url: &str) -> (Option<String>, String, bool) {
    let trimmed = url.trim();
    if trimmed.starts_with("{{") {
        return (None, trimmed.to_string(), false);
    }
    let (scheme, rest) = trimmed.split_once("://").map(|(a, b)| (a, b)).unwrap_or(("", trimmed));
    let (authority, path) = match rest.find('/') {
        Some(i) => (&rest[..i], rest[i..].to_string()),
        None => (rest, "/".to_string()),
    };
    let origin = if authority.is_empty() || scheme.is_empty() { None } else { Some(format!("{}://{}", scheme, authority)) };
    (origin, path, trimmed.contains('?'))
}

fn capitalize(s: &str) -> String {
    let mut c = s.chars();
    match c.next() {
        Some(f) => f.to_uppercase().collect::<String>() + c.as_str(),
        None => String::new(),
    }
}

fn sanitize(s: &str) -> String {
    s.chars().map(|c| if c.is_ascii_alphanumeric() || c == '_' { c } else { '_' }).collect()
}

fn short_id(id: &str) -> String {
    id.chars().rev().take(6).collect::<String>().chars().rev().collect()
}
