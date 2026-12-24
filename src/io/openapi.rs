use crate::model::{Auth, FormEntry, Kind, Kv, Node, Request};
use anyhow::{bail, Result};
use serde_json::{json, Map, Value};

/// Import Swagger 2.0 / OpenAPI 3.x (also used for Apifox exports, which are OpenAPI based).
/// Returns the folder tree for the imported APIs.
pub fn import(text: &str, base_var: Option<&str>) -> Result<Vec<Node>> {
    let doc: Value = serde_json::from_str(text).map_err(|e| anyhow::anyhow!("JSON 解析失败: {}", e))?;
    let is_swagger2 = doc.get("swagger").and_then(Value::as_str).map(|s| s.starts_with("2.")).unwrap_or(false);
    let is_openapi3 = doc.get("openapi").and_then(Value::as_str).map(|s| s.starts_with("3.")).unwrap_or(false);
    if !is_swagger2 && !is_openapi3 {
        bail!("不是 Swagger 2.0 / OpenAPI 3 文档（缺少 swagger / openapi 字段）");
    }
    let base = base_url(&doc, is_swagger2, base_var);
    let mut root: Vec<Node> = Vec::new();
    let paths = match doc.get("paths").and_then(Value::as_object) {
        Some(p) => p,
        None => bail!("文档缺少 paths"),
    };
    for (path, item) in paths {
        let Some(item) = item.as_object() else { continue };
        let path_level_params = item.get("parameters").cloned().unwrap_or(Value::Null);
        for (method, op) in item {
            let m = method.to_uppercase();
            if !matches!(m.as_str(), "GET" | "POST" | "PUT" | "DELETE" | "PATCH" | "HEAD" | "OPTIONS") {
                continue;
            }
            let Some(op) = op.as_object() else { continue };
            let req = build_request(&doc, is_swagger2, &base, path, &m, op, &path_level_params);
            let folder = folder_path(&doc, op, path);
            let node = Node::leaf(req);
            insert_path(&mut root, &folder, node);
        }
    }
    Ok(root)
}

fn base_url(doc: &Value, is_swagger2: bool, base_var: Option<&str>) -> String {
    if let Some(v) = base_var {
        return format!("{{{{{}}}}}", v);
    }
    if is_swagger2 {
        let scheme = doc.get("schemes").and_then(Value::as_array).and_then(|a| a.first()).and_then(Value::as_str).unwrap_or("https");
        let host = doc.get("host").and_then(Value::as_str).unwrap_or("");
        let base_path = doc.get("basePath").and_then(Value::as_str).unwrap_or("");
        if host.is_empty() {
            return String::new();
        }
        return format!("{}://{}{}", scheme, host, base_path);
    }
    let servers = doc.get("servers").and_then(Value::as_array);
    let Some(server) = servers.and_then(|s| s.first()) else { return String::new() };
    let mut url = server.get("url").and_then(Value::as_str).unwrap_or("").to_string();
    if let Some(vars) = server.get("variables").and_then(Value::as_object) {
        for (k, v) in vars {
            let default = v.get("default").and_then(Value::as_str).unwrap_or("");
            url = url.replace(&format!("{{{}}}", k), default);
        }
    }
    url.trim_end_matches('/').to_string()
}

fn folder_path(doc: &Value, op: &Map<String, Value>, path: &str) -> Vec<String> {
    if let Some(f) = op.get("x-apifox-folder").and_then(Value::as_str) {
        return f.split('/').map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect();
    }
    if let Some(f) = op.get("x-apifox-folder") {
        if let Some(arr) = f.as_array() {
            return arr.iter().filter_map(|v| v.as_str().map(|s| s.to_string())).filter(|s| !s.is_empty()).collect();
        }
    }
    if let Some(tags) = op.get("tags").and_then(Value::as_array) {
        let tag = tags.first().and_then(Value::as_str).map(|s| s.to_string());
        let tag = match tag {
            Some(t) if !t.is_empty() => t,
            _ => {
                if let Some(t) = op.get("tag").and_then(Value::as_str) {
                    t.to_string()
                } else {
                    return vec![path.to_string()];
                }
            }
        };
        let _ = doc;
        return vec![tag];
    }
    vec![path.to_string()]
}

fn insert_path(root: &mut Vec<Node>, folder: &[String], node: Node) {
    let mut current = root;
    for name in folder {
        if let Some(pos) = current.iter().position(|n| n.is_folder() && n.name == *name) {
            current = &mut current[pos].children;
        } else {
            let mut f = Node::folder(name);
            f.children = Vec::new();
            current.push(f);
            let last = current.len() - 1;
            current = &mut current[last].children;
        }
    }
    current.push(node);
}

fn resolve_ref<'a>(doc: &'a Value, reference: &str) -> Option<&'a Value> {
    let pointer = reference.strip_prefix("#/")?;
    let mut cur = doc;
    for part in pointer.split('/') {
        cur = cur.get(part)?;
    }
    Some(cur)
}

pub fn deref<'a>(doc: &'a Value, schema: &'a Value, depth: usize) -> &'a Value {
    if depth > 16 {
        return schema;
    }
    match schema.get("$ref").and_then(Value::as_str) {
        Some(r) => match resolve_ref(doc, r) {
            Some(s) => deref(doc, s, depth + 1),
            None => schema,
        },
        None => schema,
    }
}

fn schema_type(schema: &Value) -> Option<String> {
    match schema.get("type") {
        Some(Value::String(s)) => Some(s.clone()),
        Some(Value::Array(a)) => a.iter().find_map(|v| v.as_str()).map(|s| s.to_string()),
        _ => None,
    }
}

pub fn example_from_schema(doc: &Value, schema: &Value, depth: usize) -> Value {
    let schema = deref(doc, schema, 0);
    if depth > 8 {
        return Value::Null;
    }
    if let Some(ex) = schema.get("example").filter(|v| !v.is_null()) {
        return ex.clone();
    }
    if let Some(d) = schema.get("default").filter(|v| !v.is_null()) {
        return d.clone();
    }
    if let Some(en) = schema.get("enum").and_then(Value::as_array) {
        if let Some(first) = en.first() {
            return first.clone();
        }
    }
    for key in ["anyOf", "oneOf"] {
        if let Some(arr) = schema.get(key).and_then(Value::as_array) {
            if let Some(first) = arr.iter().find(|v| schema_type(v).as_deref() != Some("null")).or(arr.first()) {
                return example_from_schema(doc, first, depth + 1);
            }
        }
    }
    if let Some(arr) = schema.get("allOf").and_then(Value::as_array) {
        let mut merged = Map::new();
        for part in arr {
            if let Some(obj) = example_from_schema(doc, part, depth + 1).as_object() {
                for (k, v) in obj {
                    merged.insert(k.clone(), v.clone());
                }
            }
        }
        return Value::Object(merged);
    }
    match schema_type(schema).as_deref() {
        Some("object") => {
            let mut obj = Map::new();
            if let Some(props) = schema.get("properties").and_then(Value::as_object) {
                for (k, v) in props {
                    obj.insert(k.clone(), example_from_schema(doc, v, depth + 1));
                }
            }
            Value::Object(obj)
        }
        Some("array") => match schema.get("items") {
            Some(items) => Value::Array(vec![example_from_schema(doc, items, depth + 1)]),
            None => Value::Array(vec![]),
        },
        Some("string") => Value::String(string_example(schema)),
        Some("integer") => Value::from(1),
        Some("number") => Value::from(1.5),
        Some("boolean") => Value::Bool(true),
        Some("null") => Value::Null,
        _ => {
            if schema.get("properties").is_some() {
                return example_from_schema(doc, &json!({"type": "object", "properties": schema["properties"]}), depth + 1);
            }
            if schema.get("items").is_some() {
                return example_from_schema(doc, &json!({"type": "array", "items": schema["items"]}), depth + 1);
            }
            Value::String("string".into())
        }
    }
}

fn string_example(schema: &Value) -> String {
    match schema.get("format").and_then(Value::as_str).unwrap_or("") {
        "date-time" => "2026-01-01T00:00:00Z".into(),
        "date" => "2026-01-01".into(),
        "time" => "00:00:00".into(),
        "email" => "user@example.com".into(),
        "uuid" | "uuidv4" => "550e8400-e29b-41d4-a716-446655440000".into(),
        "uri" | "url" => "https://example.com".into(),
        "binary" => "binary".into(),
        "int32" | "int64" => "1".into(),
        "float" | "double" => "1.5".into(),
        _ => "string".into(),
    }
}

#[allow(clippy::too_many_arguments)]
fn build_request(doc: &Value, is_swagger2: bool, base: &str, path: &str, method: &str, op: &Map<String, Value>, path_params: &Value) -> Request {
    let mut req = Request::new(Kind::Http);
    req.method = method.to_string();
    req.name = op
        .get("summary")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .map(|s| s.trim().to_string())
        .or_else(|| op.get("operationId").and_then(Value::as_str).map(|s| s.trim().to_string()))
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| format!("{} {}", method, path));
    req.url = if base.is_empty() { path.to_string() } else { format!("{}{}", base.trim_end_matches('/'), ensure_slash(path)) };
    req.desc = op.get("description").and_then(Value::as_str).unwrap_or("").to_string();

    // parameters
    let mut params: Vec<(String, String)> = Vec::new();
    let mut path_values: Vec<(String, String)> = Vec::new();
    let mut header_values: Vec<(String, String)> = Vec::new();
    let collect = |list: &Value, params: &mut Vec<(String, String)>, paths: &mut Vec<(String, String)>, headers: &mut Vec<(String, String)>| {
        let Some(arr) = list.as_array() else { return };
        for p in arr {
            let p = deref(doc, p, 0);
            let Some(p) = p.as_object() else { continue };
            let name = p.get("name").and_then(Value::as_str).unwrap_or("").to_string();
            if name.is_empty() {
                continue;
            }
            let location = p.get("in").and_then(Value::as_str).unwrap_or("query").to_string();
            let value = p
                .get("example")
                .filter(|v| !v.is_null())
                .and_then(value_to_string)
                .or_else(|| p.get("schema").map(|s| value_to_string(&example_from_schema(doc, s, 0))).flatten())
                .unwrap_or_default();
            match location.as_str() {
                "path" => paths.push((name, value)),
                "header" => headers.push((name, value)),
                "query" => params.push((name, value)),
                _ => {}
            }
        }
    };
    collect(path_params, &mut params, &mut path_values, &mut header_values);
    collect(op.get("parameters").unwrap_or(&Value::Null), &mut params, &mut path_values, &mut header_values);

    for (k, v) in path_values {
        req.params.push(Kv::new(&k, &v));
    }
    for (k, v) in params {
        req.params.push(Kv::new(&k, &v));
    }
    for (k, v) in header_values {
        req.headers.push(Kv::new(&k, &v));
    }

    // body
    if is_swagger2 {
        let consumes = doc.get("consumes").and_then(Value::as_array).cloned().unwrap_or_default();
        let op_consumes = op.get("consumes").and_then(Value::as_array).cloned().unwrap_or(consumes);
        let multipart = op_consumes.iter().any(|c| c.as_str().map(|s| s.contains("multipart")).unwrap_or(false));
        let arr = op.get("parameters").and_then(Value::as_array).cloned().unwrap_or_default();
        for p in arr.iter().map(|p| deref(doc, p, 0)) {
            let Some(p) = p.as_object() else { continue };
            match p.get("in").and_then(Value::as_str) {
                Some("body") => {
                    if let Some(schema) = p.get("schema") {
                        req.body.body_type = "raw".into();
                        req.body.raw_type = "json".into();
                        req.body.raw = serde_json::to_string_pretty(&example_from_schema(doc, schema, 0)).unwrap_or_default();
                    }
                }
                Some("formData") => {
                    let name = p.get("name").and_then(Value::as_str).unwrap_or("").to_string();
                    let val = p.get("example").and_then(Value::as_str).or_else(|| p.get("default").and_then(Value::as_str)).unwrap_or("").to_string();
                    if multipart || p.get("type").and_then(Value::as_str) == Some("file") {
                        req.body.body_type = "form-data".into();
                        req.body.form.push(FormEntry { key: name, value: val, is_file: p.get("type").and_then(Value::as_str) == Some("file"), ..Default::default() });
                    } else {
                        req.body.body_type = "urlencoded".into();
                        req.body.urlencoded.push(Kv::new(&name, &val));
                    }
                }
                _ => {}
            }
        }
    } else if let Some(rb) = op.get("requestBody").map(|rb| deref(doc, rb, 0)) {
        if let Some(content) = rb.get("content").and_then(Value::as_object) {
            let mut keys: Vec<&String> = content.keys().collect();
            keys.sort_by(|a, b| media_rank(a).cmp(&media_rank(b)));
            if let Some(mt) = keys.first() {
                let media = &content[*mt];
                let example = media.get("example").cloned().or_else(|| media.pointer("/examples").and_then(Value::as_object).and_then(|e| e.values().next()).and_then(|e| e.get("value")).cloned());
                if mt.starts_with("multipart/form-data") {
                    req.body.body_type = "form-data".into();
                    let schema = media.get("schema").map(|s| deref(doc, s, 0));
                    if let Some(props) = schema.and_then(|s| s.get("properties")).and_then(Value::as_object) {
                        for (k, v) in props {
                            let t = schema_type(v);
                            req.body.form.push(FormEntry { key: k.clone(), value: value_to_string(&example_from_schema(doc, v, 0)).unwrap_or_default(), is_file: t.as_deref() == Some("binary") || v.get("format").and_then(Value::as_str) == Some("binary"), ..Default::default() });
                        }
                    }
                } else if mt.starts_with("application/x-www-form-urlencoded") {
                    req.body.body_type = "urlencoded".into();
                    let schema_example = media.get("schema").map(|s| example_from_schema(doc, s, 0));
                    let obj = example.as_ref().and_then(Value::as_object).or_else(|| schema_example.as_ref().and_then(Value::as_object));
                    if let Some(obj) = obj {
                        for (k, v) in obj {
                            req.body.urlencoded.push(Kv::new(k, &value_to_string(v).unwrap_or_default()));
                        }
                    }
                } else if mt.contains("json") {
                    req.body.body_type = "raw".into();
                    req.body.raw_type = "json".into();
                    let ex = example.unwrap_or_else(|| media.get("schema").map(|s| example_from_schema(doc, s, 0)).unwrap_or(Value::Null));
                    req.body.raw = serde_json::to_string_pretty(&ex).unwrap_or_default();
                } else if mt.contains("xml") {
                    req.body.body_type = "raw".into();
                    req.body.raw_type = "xml".into();
                    req.body.raw = example.and_then(|e| if let Value::String(s) = e { Some(s) } else { serde_json::to_string(&e).ok() }).unwrap_or_default();
                } else {
                    req.body.body_type = "raw".into();
                    req.body.raw_type = "text".into();
                    req.body.raw = example.and_then(|e| if let Value::String(s) = e { Some(s) } else { serde_json::to_string(&e).ok() }).unwrap_or_default();
                }
            }
        }
    }

    // auth
    let sec = op
        .get("security")
        .cloned()
        .or_else(|| doc.get("security").cloned())
        .and_then(|s| s.as_array().cloned())
        .unwrap_or_default();
    let schemes = if is_swagger2 { doc.pointer("/securityDefinitions") } else { doc.pointer("/components/securitySchemes") };
    for requirement in &sec {
        let Some(obj) = requirement.as_object() else { continue };
        for (name, _) in obj {
            let Some(scheme) = schemes.and_then(|s| s.get(name)).map(|s| deref(doc, s, 0)) else { continue };
            let t = scheme.get("type").and_then(Value::as_str).unwrap_or("");
            match t {
                "basic" => req.auth = Auth { auth_type: "basic".into(), ..Default::default() },
                "http" if scheme.get("scheme").and_then(Value::as_str) == Some("bearer") => {
                    req.auth = Auth { auth_type: "bearer".into(), ..Default::default() }
                }
                "apiKey" => {
                    req.auth = Auth {
                        auth_type: "apikey".into(),
                        key: scheme.get("name").and_then(Value::as_str).unwrap_or("").to_string(),
                        placement: if scheme.get("in").and_then(Value::as_str) == Some("query") { "query".into() } else { "header".into() },
                        ..Default::default()
                    }
                }
                _ => {}
            }
        }
    }
    req
}

fn media_rank(mt: &str) -> u8 {
    if mt.contains("json") {
        0
    } else if mt.starts_with("multipart/form-data") {
        1
    } else if mt.starts_with("application/x-www-form-urlencoded") {
        2
    } else {
        3
    }
}

fn ensure_slash(path: &str) -> String {
    if path.starts_with('/') {
        path.to_string()
    } else {
        format!("/{}", path)
    }
}

pub fn value_to_string(v: &Value) -> Option<String> {
    match v {
        Value::String(s) => Some(s.clone()),
        Value::Null => None,
        other => Some(other.to_string()),
    }
}