use crate::model::{Auth, Body, FormEntry, Kind, Kv, Node, Request};
use anyhow::{bail, Result};
use serde_json::{json, Value};
use std::collections::HashMap;

/// Import Postman Collection v2.0 / v2.1 (and the legacy v1 format) into a folder tree.
pub fn import(text: &str) -> Result<Vec<Node>> {
    let doc: Value = serde_json::from_str(text).map_err(|e| anyhow::anyhow!("JSON 解析失败: {}", e))?;
    let info = doc.get("info").and_then(Value::as_object);
    if info.map(|i| i.contains_key("schema")).unwrap_or(false) {
        let mut root = Vec::new();
        if let Some(items) = doc.get("item").and_then(Value::as_array) {
            walk_items(items, &mut root)?;
        }
        if root.is_empty() {
            bail!("Postman 集合中没有接口");
        }
        return Ok(root);
    }
    if doc.get("requests").is_some() {
        return import_v1(&doc);
    }
    bail!("不是 Postman 集合文件（缺少 info.schema / requests）");
}

fn walk_items(items: &[Value], out: &mut Vec<Node>) -> Result<()> {
    for item in items {
        let Some(obj) = item.as_object() else { continue };
        let name = obj.get("name").and_then(Value::as_str).unwrap_or("").to_string();
        if let Some(children) = obj.get("item").and_then(Value::as_array) {
            let mut folder = Node::folder(&name);
            walk_items(children, &mut folder.children)?;
            out.push(folder);
        } else if let Some(req) = obj.get("request") {
            let mut r = Request::new(Kind::Http);
            r.name = if name.is_empty() { "导入的接口".into() } else { name };
            apply_v2_request(req, &mut r);
            out.push(Node::leaf(r));
        }
    }
    Ok(())
}

fn apply_v2_request(src: &Value, r: &mut Request) {
    if let Some(s) = src.as_str() {
        r.url = s.to_string();
        r.method = "GET".into();
        return;
    }
    let Some(obj) = src.as_object() else { return };
    r.method = obj.get("method").and_then(Value::as_str).unwrap_or("GET").to_uppercase();
    match obj.get("url") {
        Some(Value::String(s)) => r.url = s.clone(),
        Some(url) => {
            if let Some(raw) = url.get("raw").and_then(Value::as_str) {
                r.url = raw.to_string();
            }
            if let Some(q) = url.get("query").and_then(Value::as_array) {
                for p in q {
                    let key = p.get("key").and_then(Value::as_str).unwrap_or("").to_string();
                    if key.is_empty() {
                        continue;
                    }
                    let value = p.get("value").map(value_text).unwrap_or_default();
                    r.params.push(Kv { enabled: !p.get("disabled").and_then(Value::as_bool).unwrap_or(false), key, value, desc: String::new() });
                }
            }
        }
        None => {}
    }
    if let Some(headers) = obj.get("header").and_then(Value::as_array) {
        for h in headers {
            let key = h.get("key").and_then(Value::as_str).unwrap_or("").to_string();
            if key.is_empty() {
                continue;
            }
            let value = h.get("value").map(value_text).unwrap_or_default();
            r.headers.push(Kv { enabled: !h.get("disabled").and_then(Value::as_bool).unwrap_or(false), key, value, desc: h.get("description").and_then(Value::as_str).unwrap_or("").to_string() });
        }
    }
    if let Some(desc) = obj.get("description") {
        r.desc = value_text(desc);
    }
    if let Some(body) = obj.get("body") {
        apply_body(body, &mut r.body);
    }
    if let Some(auth) = obj.get("auth") {
        apply_auth(auth, &mut r.auth);
    }
}

fn apply_body(body: &Value, b: &mut Body) {
    let mode = body.get("mode").and_then(Value::as_str).unwrap_or("");
    match mode {
        "raw" => {
            b.body_type = "raw".into();
            b.raw = body.get("raw").and_then(Value::as_str).unwrap_or("").to_string();
            let lang = body.pointer("/options/raw/language").and_then(Value::as_str).unwrap_or("");
            b.raw_type = match lang {
                "json" => "json".into(),
                "xml" => "xml".into(),
                "html" => "html".into(),
                _ => {
                    let t = b.raw.trim_start();
                    if t.starts_with('{') || t.starts_with('[') {
                        "json".into()
                    } else {
                        "text".into()
                    }
                }
            };
            if b.raw_type == "json" {
                b.raw = serde_json::from_str::<Value>(&b.raw).ok().and_then(|v| serde_json::to_string_pretty(&v).ok()).unwrap_or_else(|| b.raw.clone());
            }
        }
        "urlencoded" => {
            b.body_type = "urlencoded".into();
            if let Some(arr) = body.get("urlencoded").and_then(Value::as_array) {
                for p in arr {
                    let key = p.get("key").and_then(Value::as_str).unwrap_or("").to_string();
                    if key.is_empty() {
                        continue;
                    }
                    let value = p.get("value").map(value_text).unwrap_or_default();
                    b.urlencoded.push(Kv { enabled: !p.get("disabled").and_then(Value::as_bool).unwrap_or(false), key, value, desc: String::new() });
                }
            }
        }
        "formdata" => {
            b.body_type = "form-data".into();
            if let Some(arr) = body.get("formdata").and_then(Value::as_array) {
                for p in arr {
                    let key = p.get("key").and_then(Value::as_str).unwrap_or("").to_string();
                    if key.is_empty() {
                        continue;
                    }
                    let is_file = p.get("type").and_then(Value::as_str) == Some("file");
                    let value = if is_file { p.get("src").map(value_text).unwrap_or_default() } else { p.get("value").map(value_text).unwrap_or_default() };
                    b.form.push(FormEntry { enabled: !p.get("disabled").and_then(Value::as_bool).unwrap_or(false), key, value, is_file, desc: String::new() });
                }
            }
        }
        "file" => {
            b.body_type = "binary".into();
            b.binary_path = body.pointer("/file/src").and_then(Value::as_str).unwrap_or("").to_string();
        }
        "graphql" => {
            b.body_type = "raw".into();
            b.raw_type = "json".into();
            let query = body.pointer("/graphql/query").and_then(Value::as_str).unwrap_or("");
            let variables = body.pointer("/graphql/variables").and_then(Value::as_str).unwrap_or("{}");
            b.raw = json!({ "query": query, "variables": serde_json::from_str::<Value>(variables).unwrap_or(json!({})) }).to_string();
        }
        _ => {}
    }
}

fn apply_auth(auth: &Value, a: &mut Auth) {
    match auth.get("type").and_then(Value::as_str).unwrap_or("") {
        "basic" => {
            a.auth_type = "basic".into();
            a.username = auth.pointer("/basic/username").and_then(Value::as_str).unwrap_or("").to_string();
            a.password = auth.pointer("/basic/password").and_then(Value::as_str).unwrap_or("").to_string();
        }
        "bearer" => {
            a.auth_type = "bearer".into();
            a.token = auth
                .get("bearer")
                .and_then(Value::as_array)
                .and_then(|arr| arr.iter().find(|k| k.get("key").and_then(Value::as_str) == Some("token")))
                .and_then(|k| k.get("value"))
                .map(value_text)
                .unwrap_or_default();
        }
        "apikey" => {
            a.auth_type = "apikey".into();
            let list = auth.get("apikey").and_then(Value::as_array);
            let get = |key: &str| list.and_then(|arr| arr.iter().find(|k| k.get("key").and_then(Value::as_str) == Some(key))).and_then(|k| k.get("value")).map(value_text);
            a.key = get("key").unwrap_or_default();
            a.value = get("value").unwrap_or_default();
            a.placement = if get("in").as_deref() == Some("query") { "query".into() } else { "header".into() };
        }
        _ => {}
    }
}

fn import_v1(doc: &Value) -> Result<Vec<Node>> {
    let mut by_id: HashMap<String, Node> = HashMap::new();
    let mut order: Vec<String> = Vec::new();
    if let Some(reqs) = doc.get("requests").and_then(Value::as_array) {
        for r in reqs {
            let Some(obj) = r.as_object() else { continue };
            let mut req = Request::new(Kind::Http);
            req.id = obj.get("id").and_then(Value::as_str).unwrap_or("").to_string();
            req.name = obj.get("name").and_then(Value::as_str).unwrap_or("导入的接口").to_string();
            req.method = obj.get("method").and_then(Value::as_str).unwrap_or("GET").to_uppercase();
            req.url = obj.get("url").and_then(Value::as_str).unwrap_or("").to_string();
            if let Some(headers) = obj.get("headers").and_then(Value::as_str) {
                for line in headers.lines() {
                    if let Some((k, v)) = line.split_once(':') {
                        req.headers.push(Kv::new(k.trim(), v.trim()));
                    }
                }
            }
            if let Some(data) = obj.get("data").and_then(Value::as_str) {
                match obj.get("dataMode").and_then(Value::as_str).unwrap_or("") {
                    "urlencoded" => {
                        req.body.body_type = "urlencoded".into();
                        for pair in data.split('&') {
                            if let Some((k, v)) = pair.split_once('=') {
                                req.body.urlencoded.push(Kv::new(k, v));
                            }
                        }
                    }
                    "params" => {
                        req.body.body_type = "form-data".into();
                        for pair in data.split('&') {
                            if let Some((k, v)) = pair.split_once('=') {
                                req.body.form.push(FormEntry { key: k.into(), value: v.into(), ..Default::default() });
                            }
                        }
                    }
                    _ => {
                        req.body.body_type = "raw".into();
                        let is_json = obj.get("rawDataHelper").and_then(Value::as_str) == Some("json");
                        req.body.raw_type = if is_json { "json".into() } else { "text".into() };
                        req.body.raw = data.to_string();
                    }
                }
            }
            if let Some(auth) = obj.get("auth") {
                if auth.get("type").and_then(Value::as_str) == Some("basic") {
                    req.auth = Auth {
                        auth_type: "basic".into(),
                        username: r.pointer("/auth/basic/username").and_then(Value::as_str).unwrap_or("").to_string(),
                        password: r.pointer("/auth/basic/password").and_then(Value::as_str).unwrap_or("").to_string(),
                        ..Default::default()
                    };
                }
            }
            let id = req.id.clone();
            by_id.insert(id.clone(), Node::leaf(req));
            order.push(id);
        }
    }
    let mut root = Vec::new();
    let foldered: Vec<String> = doc
        .get("folders")
        .and_then(Value::as_array)
        .map(|folders| {
            for f in folders {
                let mut folder = Node::folder(f.get("name").and_then(Value::as_str).unwrap_or("文件夹"));
                if let Some(ids) = f.get("order").and_then(Value::as_array) {
                    for id in ids.iter().filter_map(Value::as_str) {
                        if let Some(node) = by_id.remove(id) {
                            folder.children.push(node);
                        }
                    }
                }
                root.push(folder);
            }
            Vec::new()
        })
        .unwrap_or_default();
    let _ = foldered;
    for id in &order {
        if let Some(node) = by_id.remove(id) {
            root.push(node);
        }
    }
    if root.is_empty() {
        bail!("Postman 集合中没有接口");
    }
    Ok(root)
}

fn value_text(v: &Value) -> String {
    match v {
        Value::String(s) => s.clone(),
        Value::Null => String::new(),
        other => other.to_string(),
    }
}
