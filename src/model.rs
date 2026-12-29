use serde::{Deserialize, Serialize};

pub type Id = String;

pub fn new_id() -> Id {
    use std::time::{SystemTime, UNIX_EPOCH};
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or_default();
    let salt: u32 = std::process::id();
    format!("{:x}{:x}", nanos as u64, salt)
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum Kind {
    #[default]
    Http,
    Sse,
    WebSocket,
    SocketIo,
}

impl Kind {
    pub fn from_str(s: &str) -> Kind {
        match s {
            "sse" => Kind::Sse,
            "websocket" => Kind::WebSocket,
            "socketio" => Kind::SocketIo,
            _ => Kind::Http,
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Kind::Http => "HTTP",
            Kind::Sse => "SSE",
            Kind::WebSocket => "WS",
            Kind::SocketIo => "SIO",
        }
    }
    pub fn default_name(self) -> &'static str {
        match self {
            Kind::Http => "新建接口",
            Kind::Sse => "新建 Event Stream",
            Kind::WebSocket => "新建 WebSocket",
            Kind::SocketIo => "新建 Socket.IO",
        }
    }
}

fn default_true() -> bool {
    true
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Kv {
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub key: String,
    #[serde(default)]
    pub value: String,
    #[serde(default)]
    pub desc: String,
}

impl Default for Kv {
    fn default() -> Self {
        Kv { enabled: true, key: String::new(), value: String::new(), desc: String::new() }
    }
}

impl Kv {
    pub fn new(key: &str, value: &str) -> Kv {
        Kv { key: key.into(), value: value.into(), ..Default::default() }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, Default, PartialEq)]
pub struct FormEntry {
    #[serde(default = "default_true")]
    pub enabled: bool,
    #[serde(default)]
    pub key: String,
    #[serde(default)]
    pub value: String,
    #[serde(default)]
    pub is_file: bool,
    #[serde(default)]
    pub desc: String,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "kebab-case")]
pub enum BodyType {
    #[default]
    None,
    FormData,
    Urlencoded,
    Raw,
    Binary,
}

impl BodyType {
    pub fn as_str(self) -> &'static str {
        match self {
            BodyType::None => "none",
            BodyType::FormData => "form-data",
            BodyType::Urlencoded => "urlencoded",
            BodyType::Raw => "raw",
            BodyType::Binary => "binary",
        }
    }
    pub fn from_str(s: &str) -> BodyType {
        match s {
            "form-data" => BodyType::FormData,
            "urlencoded" => BodyType::Urlencoded,
            "raw" => BodyType::Raw,
            "binary" => BodyType::Binary,
            _ => BodyType::None,
        }
    }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum RawType {
    Json,
    Text,
    Xml,
    Html,
    #[default]
    Auto,
}

impl RawType {
    pub fn as_str(self) -> &'static str {
        match self {
            RawType::Json => "json",
            RawType::Text => "text",
            RawType::Xml => "xml",
            RawType::Html => "html",
            RawType::Auto => "auto",
        }
    }
    pub fn from_str(s: &str) -> RawType {
        match s {
            "json" => RawType::Json,
            "text" => RawType::Text,
            "xml" => RawType::Xml,
            "html" => RawType::Html,
            _ => RawType::Auto,
        }
    }
    pub fn content_type(self) -> Option<&'static str> {
        match self {
            RawType::Json => Some("application/json"),
            RawType::Text => Some("text/plain"),
            RawType::Xml => Some("application/xml"),
            RawType::Html => Some("text/html"),
            RawType::Auto => None,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, Default, PartialEq)]
pub struct Body {
    #[serde(rename = "type", default)]
    pub body_type: String,
    #[serde(default)]
    pub form: Vec<FormEntry>,
    #[serde(default)]
    pub urlencoded: Vec<Kv>,
    #[serde(default)]
    pub raw_type: String,
    #[serde(default)]
    pub raw: String,
    #[serde(default)]
    pub binary_path: String,
}

impl Body {
    pub fn get_type(&self) -> BodyType {
        BodyType::from_str(&self.body_type)
    }
    pub fn get_raw_type(&self) -> RawType {
        RawType::from_str(&self.raw_type)
    }
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
pub enum AuthType {
    #[default]
    None,
    Basic,
    Bearer,
    Apikey,
}

impl AuthType {
    pub fn as_str(self) -> &'static str {
        match self {
            AuthType::None => "none",
            AuthType::Basic => "basic",
            AuthType::Bearer => "bearer",
            AuthType::Apikey => "apikey",
        }
    }
    pub fn from_str(s: &str) -> AuthType {
        match s {
            "basic" => AuthType::Basic,
            "bearer" => AuthType::Bearer,
            "apikey" => AuthType::Apikey,
            _ => AuthType::None,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, Default, PartialEq)]
pub struct Auth {
    #[serde(rename = "type", default)]
    pub auth_type: String,
    #[serde(default)]
    pub username: String,
    #[serde(default)]
    pub password: String,
    #[serde(default)]
    pub token: String,
    #[serde(default)]
    pub key: String,
    #[serde(default)]
    pub value: String,
    /// "header" | "query"
    #[serde(default)]
    pub placement: String,
}

impl Auth {
    pub fn get_type(&self) -> AuthType {
        AuthType::from_str(&self.auth_type)
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, Default, PartialEq)]
pub struct Request {
    #[serde(default)]
    pub id: Id,
    #[serde(default = "default_kind")]
    pub kind: Kind,
    #[serde(default)]
    pub name: String,
    #[serde(default = "default_method")]
    pub method: String,
    #[serde(default)]
    pub url: String,
    #[serde(default)]
    pub params: Vec<Kv>,
    #[serde(default)]
    pub headers: Vec<Kv>,
    #[serde(default)]
    pub body: Body,
    #[serde(default)]
    pub auth: Auth,
    #[serde(default)]
    pub desc: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pre_script: Option<Script>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub post_script: Option<Script>,
}

#[derive(Clone, Debug, Serialize, Deserialize, Default, PartialEq)]
pub struct Script {
    /// "js" or "python"
    #[serde(default = "default_script_lang")]
    pub lang: String,
    #[serde(default)]
    pub code: String,
}

fn default_script_lang() -> String {
    "js".into()
}

impl Script {
    pub fn is_empty(&self) -> bool {
        self.code.trim().is_empty()
    }
    pub fn is_python(&self) -> bool {
        self.lang == "python"
    }
}

fn default_kind() -> Kind {
    Kind::Http
}
fn default_method() -> String {
    "GET".into()
}

impl Request {
    pub fn new(kind: Kind) -> Request {
        Request {
            id: new_id(),
            kind,
            name: kind.default_name().into(),
            method: if kind == Kind::Http { "GET".into() } else { "GET".into() },
            url: String::new(),
            params: Vec::new(),
            headers: Vec::new(),
            body: Body::default(),
            auth: Auth::default(),
            desc: String::new(),
            pre_script: None,
            post_script: None,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, Default, PartialEq)]
pub struct Node {
    #[serde(default)]
    pub id: Id,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub children: Vec<Node>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request: Option<Request>,
    /// Folder-only: name of the environment bound to this directory.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub env: Option<String>,
}

impl Node {
    pub fn is_folder(&self) -> bool {
        self.request.is_none()
    }
    pub fn folder(name: &str) -> Node {
        Node { id: new_id(), name: name.into(), children: Vec::new(), request: None, env: None }
    }
    pub fn leaf(req: Request) -> Node {
        let name = req.name.clone();
        Node { id: req.id.clone(), name, children: Vec::new(), request: Some(req), env: None }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, Default, PartialEq)]
pub struct Env {
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub vars: Vec<Kv>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Project {
    #[serde(default = "default_version")]
    pub version: u32,
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub envs: Vec<Env>,
    #[serde(default)]
    pub active_env: usize,
    #[serde(default)]
    pub root: Vec<Node>,
}

fn default_version() -> u32 {
    2
}

impl Default for Project {
    fn default() -> Self {
        Project {
            version: 2,
            name: "我的项目".into(),
            envs: vec![Env { name: "默认环境".into(), vars: vec![] }],
            active_env: 0,
            root: Vec::new(),
        }
    }
}

// ---- tree helpers ----

pub fn find_node<'a>(nodes: &'a [Node], id: &str) -> Option<&'a Node> {
    for n in nodes {
        if n.id == id {
            return Some(n);
        }
        if let Some(found) = find_node(&n.children, id) {
            return Some(found);
        }
    }
    None
}

pub fn find_node_mut<'a>(nodes: &'a mut Vec<Node>, id: &str) -> Option<&'a mut Node> {
    for n in nodes.iter_mut() {
        if n.id == id {
            return Some(n);
        }
        if let Some(found) = find_node_mut(&mut n.children, id) {
            return Some(found);
        }
    }
    None
}

pub fn find_request_mut<'a>(nodes: &'a mut Vec<Node>, id: &str) -> Option<&'a mut Request> {
    find_node_mut(nodes, id)?.request.as_mut()
}

pub fn remove_node(nodes: &mut Vec<Node>, id: &str) -> Option<Node> {
    if let Some(pos) = nodes.iter().position(|n| n.id == id) {
        return Some(nodes.remove(pos));
    }
    for n in nodes.iter_mut() {
        if let Some(removed) = remove_node(&mut n.children, id) {
            return Some(removed);
        }
    }
    None
}

/// Find the parent folder id of a node. None means it is in root.
pub fn parent_of(nodes: &[Node], id: &str) -> Option<Option<Id>> {
    if nodes.iter().any(|n| n.id == id) {
        return Some(None);
    }
    for n in nodes {
        if let Some(p) = parent_of(&n.children, id) {
            return Some(if p.is_some() { p } else { Some(n.id.clone()) });
        }
    }
    None
}

pub fn get_children_mut<'a>(nodes: &'a mut Vec<Node>, folder_id: Option<&str>) -> Option<&'a mut Vec<Node>> {
    match folder_id {
        None => Some(nodes),
        Some(fid) => find_node_mut(nodes, fid).map(|n| &mut n.children),
    }
}

pub fn get_children<'a>(nodes: &'a [Node], folder_id: Option<&str>) -> Option<&'a [Node]> {
    match folder_id {
        None => Some(nodes),
        Some(fid) => find_node(nodes, fid).map(|n| n.children.as_slice()),
    }
}

pub fn collect_folders(nodes: &[Node], depth: usize, out: &mut Vec<(Id, String, usize)>) {
    for n in nodes {
        if n.is_folder() {
            out.push((n.id.clone(), n.name.clone(), depth));
            collect_folders(&n.children, depth + 1, out);
        }
    }
}

/// Flatten visible tree for the UI.
pub struct FlatNode {
    pub id: Id,
    pub name: String,
    pub depth: usize,
    pub is_folder: bool,
    pub open: bool,
    pub kind: Option<Kind>,
    pub method: String,
    pub env: Option<String>,
}

pub fn flatten(nodes: &[Node], expanded: &dyn Fn(&str) -> bool, filter: &str, depth: usize, out: &mut Vec<FlatNode>) -> bool {
    let f = filter.trim().to_lowercase();
    let mut any = false;
    for n in nodes {
        if n.is_folder() {
            let mut children = Vec::new();
            let has_children = flatten(&n.children, expanded, filter, depth + 1, &mut children);
            let self_match = f.is_empty() || n.name.to_lowercase().contains(&f);
            if self_match || has_children {
                if self_match && !f.is_empty() {
                    // folder matches: include all children
                    let mut all = Vec::new();
                    flatten_all(&n.children, depth + 1, &mut all);
                    out.push(FlatNode {
                        id: n.id.clone(),
                        name: n.name.clone(),
                        depth,
                        is_folder: true,
                        open: true,
                        kind: None,
                        method: String::new(),
                        env: n.env.clone(),
                    });
                    out.extend(all);
                    any = true;
                } else {
                    out.push(FlatNode {
                        id: n.id.clone(),
                        name: n.name.clone(),
                        depth,
                        is_folder: true,
                        open: expanded(&n.id),
                        kind: None,
                        method: String::new(),
                        env: n.env.clone(),
                    });
                    if expanded(&n.id) {
                        out.extend(children);
                    }
                    any = true;
                }
            }
        } else if let Some(r) = &n.request {
            let req_text = format!("{} {} {}", n.name, r.method, r.url).to_lowercase();
            let matched = f.is_empty() || req_text.contains(&f);
            if matched {
                out.push(FlatNode {
                    id: n.id.clone(),
                    name: n.name.clone(),
                    depth,
                    is_folder: false,
                    open: false,
                    kind: Some(r.kind),
                    method: r.method.clone(),
                    env: None,
                });
                any = true;
            }
        }
    }
    any
}

fn flatten_all(nodes: &[Node], depth: usize, out: &mut Vec<FlatNode>) {
    for n in nodes {
        if let Some(r) = &n.request {
            out.push(FlatNode {
                id: n.id.clone(),
                name: n.name.clone(),
                depth,
                is_folder: false,
                open: false,
                kind: Some(r.kind),
                method: r.method.clone(),
                env: None,
            });
        } else {
            out.push(FlatNode {
                id: n.id.clone(),
                name: n.name.clone(),
                depth,
                is_folder: true,
                open: true,
                kind: None,
                method: String::new(),
                env: n.env.clone(),
            });
            flatten_all(&n.children, depth + 1, out);
        }
    }
}

/// Walk all requests with their folder path (folder names from root).
pub fn walk_requests(nodes: &[Node], path: &mut Vec<String>, out: &mut Vec<(Vec<String>, Request)>) {
    for n in nodes {
        if let Some(r) = &n.request {
            out.push((path.clone(), r.clone()));
        } else {
            path.push(n.name.clone());
            walk_requests(&n.children, path, out);
            path.pop();
        }
    }
}
