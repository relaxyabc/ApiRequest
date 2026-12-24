use crate::model::{FormEntry, Kind, Kv, Node, Request};
use anyhow::{bail, Result};
use serde_json::Value;

/// Import a YApi interface export (`/api/interface/list` style JSON: `{"list":[...]}` or a bare array).
pub fn import(text: &str) -> Result<Vec<Node>> {
    let doc: Value = serde_json::from_str(text).map_err(|e| anyhow::anyhow!("JSON 解析失败: {}", e))?;
    let list = match &doc {
        Value::Array(a) => a.as_slice(),
        Value::Object(_) => match doc.get("list").and_then(Value::as_array) {
            Some(l) => l.as_slice(),
            None => bail!("不是 YApi 导出文件（缺少 list 字段）"),
        },
        _ => bail!("不是 YApi 导出文件"),
    };
    let mut root: Vec<Node> = Vec::new();
    for item in list {
        let Some(obj) = item.as_object() else { continue };
        let mut r = Request::new(Kind::Http);
        r.name = obj.get("title").and_then(Value::as_str).unwrap_or("导入的接口").to_string();
        r.method = obj.get("method").and_then(Value::as_str).unwrap_or("GET").to_uppercase();
        r.url = obj.get("path").and_then(Value::as_str).unwrap_or("").to_string();
        r.desc = obj.get("desc").and_then(Value::as_str).unwrap_or("").to_string();

        let kv_list = |key: &str, enabled_key: &str| -> Vec<Kv> {
            obj.get(key)
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .map(|p| {
                            let required = p.get("required").and_then(Value::as_str).map(|s| s == "1").unwrap_or(true);
                            Kv {
                                enabled: if enabled_key.is_empty() { true } else { p.get(enabled_key).and_then(Value::as_str).map(|s| s == "1").unwrap_or(true) },
                                key: p.get("name").and_then(Value::as_str).unwrap_or("").to_string(),
                                value: p.get("value").and_then(Value::as_str).or_else(|| p.get("example").and_then(Value::as_str)).unwrap_or("").to_string(),
                                desc: if required { "required".into() } else { String::new() },
                            }
                        })
                        .collect()
                })
                .unwrap_or_default()
        };
        r.params = kv_list("req_query", "");
        r.headers = kv_list("req_headers", "enable");
        r.params.splice(0..0, kv_list("req_params", ""));

        match obj.get("req_body_type").and_then(Value::as_str).unwrap_or("") {
            "form" => {
                r.body.body_type = "urlencoded".into();
                if let Some(form) = obj.get("req_body_form").and_then(Value::as_array) {
                    for f in form {
                        if f.get("type").and_then(Value::as_str) == Some("file") {
                            r.body.body_type = "form-data".into();
                        }
                    }
                    for f in form {
                        let is_file = f.get("type").and_then(Value::as_str) == Some("file");
                        let key = f.get("name").and_then(Value::as_str).unwrap_or("").to_string();
                        let value = f.get("example").and_then(Value::as_str).unwrap_or("").to_string();
                        if r.body.body_type == "form-data" {
                            r.body.form.push(FormEntry { key, value, is_file, ..Default::default() });
                        } else {
                            r.body.urlencoded.push(Kv::new(&key, &value));
                        }
                    }
                }
            }
            "json" => {
                r.body.body_type = "raw".into();
                r.body.raw_type = "json".into();
                r.body.raw = obj
                    .get("req_body_other")
                    .and_then(Value::as_str)
                    .and_then(|s| serde_json::from_str::<Value>(s).ok())
                    .and_then(|v| example_from_json_schema(&v, 0))
                    .map(|v| v.to_string())
                    .unwrap_or_default();
            }
            _ => {
                if let Some(raw) = obj.get("req_body_other").and_then(Value::as_str) {
                    if !raw.trim().is_empty() {
                        r.body.body_type = "raw".into();
                        r.body.raw_type = "text".into();
                        r.body.raw = raw.to_string();
                    }
                }
            }
        }
        if obj.get("status").and_then(Value::as_str) == Some("done") {
            r.desc = if r.desc.is_empty() { "已完成".to_string() } else { r.desc.clone() };
        }
        let group = obj
            .get("catname")
            .or_else(|| obj.get("category_name"))
            .or_else(|| obj.get("category"))
            .and_then(Value::as_str)
            .map(|s| s.to_string())
            .filter(|s| !s.is_empty());
        let node = Node::leaf(r);
        match group {
            Some(g) => {
                if let Some(f) = root.iter_mut().find(|n| n.is_folder() && n.name == g) {
                    f.children.push(node);
                } else {
                    let mut f = Node::folder(&g);
                    f.children.push(node);
                    root.push(f);
                }
            }
            None => root.push(node),
        }
    }
    if root.is_empty() {
        bail!("YApi 导出文件中没有接口");
    }
    Ok(root)
}

/// YApi stores JSON schemas (json-schema draft 4 style); turn them into sample JSON.
fn example_from_json_schema(schema: &Value, depth: u32) -> Option<Value> {
    if depth > 8 {
        return None;
    }
    if let Some(t) = schema.get("type").and_then(Value::as_str) {
        match t {
            "object" => {
                let mut obj = serde_json::Map::new();
                if let Some(props) = schema.get("properties").and_then(Value::as_object) {
                    for (k, v) in props {
                        obj.insert(k.clone(), example_from_json_schema(v, depth + 1).unwrap_or(Value::Null));
                    }
                }
                return Some(Value::Object(obj));
            }
            "array" => return schema.get("items").and_then(|it| example_from_json_schema(it, depth + 1)).map(|v| Value::Array(vec![v])),
            "string" => return Some(Value::String("string".into())),
            "number" | "integer" => return Some(Value::from(1)),
            "boolean" => return Some(Value::Bool(true)),
            _ => {}
        }
    }
    None
}
