use crate::model::{Auth, FormEntry, Kind, Kv, Node, Request};
use anyhow::{bail, Result};
use serde_json::{json, Map, Value};

/// Apifox exports either OpenAPI (with x-apifox-* extensions) or its own project format
/// (`apiCollection`). Detect which one and import it.
pub fn import(text: &str, base_var: Option<&str>) -> Result<Vec<Node>> {
    let doc: Value = serde_json::from_str(text).map_err(|e| anyhow::anyhow!("JSON 解析失败: {}", e))?;
    if doc.get("apiCollection").and_then(Value::as_array).is_some() {
        return import_project(&doc);
    }
    super::openapi::import(text, base_var)
}

fn import_project(doc: &Value) -> Result<Vec<Node>> {
    let mut root = Vec::new();
    let groups = doc.get("apiCollection").and_then(Value::as_array).map(|a| a.as_slice()).unwrap_or(&[]);
    for group in groups {
        let name = group.get("name").and_then(Value::as_str).unwrap_or("导入的分组").to_string();
        let mut folder = Node::folder(&name);
        if let Some(children) = group.get("children").and_then(Value::as_array) {
            walk_children(children, &mut folder.children);
        }
        root.push(folder);
    }
    if root.is_empty() {
        bail!("Apifox 项目中没有接口");
    }
    Ok(root)
}

fn walk_children(children: &[Value], out: &mut Vec<Node>) {
    for child in children {
        let Some(obj) = child.as_object() else { continue };
        let name = obj.get("name").and_then(Value::as_str).unwrap_or("").to_string();
        if let Some(sub) = obj.get("children").and_then(Value::as_array) {
            let mut folder = Node::folder(&name);
            walk_children(sub, &mut folder.children);
            out.push(folder);
        } else if let Some(api) = obj.get("api") {
            let mut r = Request::new(Kind::Http);
            r.name = name;
            apply_api(api, &Value::Object(obj.clone()), &mut r);
            out.push(Node::leaf(r));
        }
    }
}

fn param_list(api: &Value, kind: &str) -> Vec<Kv> {
    let Some(params) = api.get("parameters").and_then(Value::as_object) else { return vec![] };
    let mut out = Vec::new();
    for source in [params.get(kind).and_then(Value::as_array), api.get("commonParameters").and_then(Value::as_object).and_then(|c| c.get(kind)).and_then(Value::as_array)] {
        let Some(arr) = source else { continue };
        for p in arr {
            let key = p.get("name").and_then(Value::as_str).unwrap_or("").to_string();
            if key.is_empty() {
                continue;
            }
            let enabled = p.get("enable").and_then(Value::as_bool).unwrap_or(true) || p.get("enable").and_then(Value::as_str).map(|s| s == "1").unwrap_or(false);
            let value = p.get("value").map(vtext).unwrap_or_else(|| p.get("example").map(vtext).unwrap_or_default());
            out.push(Kv { enabled, key, value, desc: p.get("description").and_then(Value::as_str).unwrap_or("").to_string() });
        }
    }
    out
}

fn apply_api(api: &Value, owner: &Value, r: &mut Request) {
    r.method = api.get("method").and_then(Value::as_str).unwrap_or("GET").to_uppercase();
    r.url = api.get("path").and_then(Value::as_str).unwrap_or("").to_string();
    r.desc = api.get("description").and_then(Value::as_str).or_else(|| api.get("remark").and_then(Value::as_str)).unwrap_or("").to_string();

    let mut params = param_list(api, "path");
    params.extend(param_list(api, "query"));
    r.params = params;
    r.headers = param_list(api, "header");

    if let Some(body) = api.get("requestBody").and_then(Value::as_object) {
        let body_type = body.get("type").and_then(Value::as_str).unwrap_or("").to_string();
        let data = body.get("data").and_then(Value::as_array).cloned().unwrap_or_default();
        if body_type.contains("json") {
            r.body.body_type = "raw".into();
            r.body.raw_type = "json".into();
            if let Some(v) = body.get("value").filter(|v| !v.is_null()) {
                r.body.raw = serde_json::to_string_pretty(v).unwrap_or_default();
            } else if let Some(detail) = owner.get("apiDetail") {
                if let Some(v) = detail.pointer("/requestBody/value").filter(|v| !v.is_null()) {
                    r.body.raw = serde_json::to_string_pretty(v).unwrap_or_default();
                }
            }
            if r.body.raw.is_empty() && !data.is_empty() {
                let mut obj = Map::new();
                for d in &data {
                    let k = d.get("name").and_then(Value::as_str).unwrap_or("").to_string();
                    if k.is_empty() {
                        continue;
                    }
                    let raw = d.get("value").map(vtext).unwrap_or_default();
                    let v = serde_json::from_str::<Value>(&raw).unwrap_or(Value::String(raw));
                    obj.insert(k, v);
                }
                r.body.raw = serde_json::to_string_pretty(&Value::Object(obj)).unwrap_or_default();
            }
        } else if body_type.contains("multipart") {
            r.body.body_type = "form-data".into();
            for d in &data {
                let key = d.get("name").and_then(Value::as_str).unwrap_or("").to_string();
                if key.is_empty() {
                    continue;
                }
                r.body.form.push(FormEntry { key, value: d.get("value").map(vtext).unwrap_or_default(), is_file: d.get("type").and_then(Value::as_str) == Some("file"), ..Default::default() });
            }
        } else if body_type.contains("urlencoded") {
            r.body.body_type = "urlencoded".into();
            for d in &data {
                let key = d.get("name").and_then(Value::as_str).unwrap_or("").to_string();
                if key.is_empty() {
                    continue;
                }
                r.body.urlencoded.push(Kv::new(&key, &d.get("value").map(vtext).unwrap_or_default()));
            }
        } else if !body_type.is_empty() {
            r.body.body_type = "raw".into();
            r.body.raw_type = if body_type.contains("xml") { "xml".into() } else { "text".into() };
            r.body.raw = body.get("value").map(vtext).unwrap_or_default();
        }
    }

    let auth = api.get("auth");
    if let Some(auth) = auth {
        match auth.get("type").and_then(Value::as_str) {
            Some("basic") => r.auth = Auth { auth_type: "basic".into(), username: auth.pointer("/basic/username").and_then(Value::as_str).unwrap_or("").into(), password: auth.pointer("/basic/password").and_then(Value::as_str).unwrap_or("").into(), ..Default::default() },
            Some("bearer") => r.auth = Auth { auth_type: "bearer".into(), token: auth.pointer("/bearer/token").and_then(Value::as_str).unwrap_or("").into(), ..Default::default() },
            Some("apikey") => r.auth = Auth { auth_type: "apikey".into(), key: auth.pointer("/apikey/key").and_then(Value::as_str).unwrap_or("").into(), value: auth.pointer("/apikey/value").and_then(Value::as_str).unwrap_or("").into(), ..Default::default() },
            _ => {}
        }
    }
}

#[allow(dead_code)]
fn unused_json() -> Value { json!({}) }

fn vtext(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}
