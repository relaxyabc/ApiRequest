use crate::io;
use crate::model::*;
use crate::net::{self, http::HttpResult};
use crate::store::Store;
use crate::vars;
use crate::{FolderRow, FormRow, HeaderRow, KvRow, SelectItem, StreamMsg, Tab, TreeNode};
use slint::{Model, ModelRc, SharedString, VecModel};
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{mpsc, Arc, Mutex};

enum UiEvent {
    Http { id: Id, result: HttpResult },
    Stream { id: Id, direction: &'static str, label: String, text: String },
    StreamConnected { id: Id, status: String },
    StreamClosed { id: Id },
}

#[derive(Default, Clone)]
struct ResponseState {
    status: String,
    error: bool,
    time: String,
    size: String,
    headers: Vec<(String, String)>,
    body: String,
    msgs: Vec<StreamMsg>,
}

struct StreamHandle {
    cancel: Arc<AtomicBool>,
    ws_outbox: net::ws::Outbox,
    sio_outbox: net::sio::Outbox,
}

enum PromptAction {
    NewFolder(Option<Id>),
    Rename(Id),
    NewEnv,
    RenameEnv(usize),
}

pub struct App {
    app: crate::MainWindow,
    store: Store,
    project: Project,
    expanded: HashSet<Id>,
    tabs: Vec<Id>,
    active: Option<Id>,
    responses: HashMap<Id, ResponseState>,
    streams: HashMap<Id, StreamHandle>,
    tx: mpsc::Sender<UiEvent>,
    rx: mpsc::Receiver<UiEvent>,
    dirty: bool,
    prompt: Option<PromptAction>,
    pending_delete: Option<Id>,
    filter: String,

    tree: Rc<VecModel<TreeNode>>,
    tabs_model: Rc<VecModel<Tab>>,
    params: Rc<VecModel<KvRow>>,
    headers: Rc<VecModel<KvRow>>,
    form: Rc<VecModel<FormRow>>,
    urlencoded: Rc<VecModel<KvRow>>,
    resp_headers: Rc<VecModel<HeaderRow>>,
    stream_msgs: Rc<VecModel<StreamMsg>>,
    export_list: Rc<VecModel<SelectItem>>,
    folders: Rc<VecModel<FolderRow>>,
    env_vars: Rc<VecModel<KvRow>>,
    env_names: Rc<VecModel<SharedString>>,
}

fn time_hms() -> String {
    chrono::Local::now().format("%H:%M:%S").to_string()
}

impl App {
    pub fn new(app: slint::Weak<crate::MainWindow>, store: Store, project: Project) -> Rc<RefCell<App>> {
        let app = app.upgrade().unwrap();
        let (tx, rx) = mpsc::channel();
        let state = Rc::new(RefCell::new(App {
            app,
            store,
            project,
            expanded: HashSet::new(),
            tabs: Vec::new(),
            active: None,
            responses: HashMap::new(),
            streams: HashMap::new(),
            tx,
            rx,
            dirty: false,
            prompt: None,
            pending_delete: None,
            filter: String::new(),
            tree: Rc::new(VecModel::default()),
            tabs_model: Rc::new(VecModel::default()),
            params: Rc::new(VecModel::default()),
            headers: Rc::new(VecModel::default()),
            form: Rc::new(VecModel::default()),
            urlencoded: Rc::new(VecModel::default()),
            resp_headers: Rc::new(VecModel::default()),
            stream_msgs: Rc::new(VecModel::default()),
            export_list: Rc::new(VecModel::default()),
            folders: Rc::new(VecModel::default()),
            env_vars: Rc::new(VecModel::default()),
            env_names: Rc::new(VecModel::default()),
        }));
        {
            let s = state.borrow();
            let a = &s.app;
            a.set_tree(ModelRc::from(s.tree.clone()));
            a.set_tabs(ModelRc::from(s.tabs_model.clone()));
            a.set_params(ModelRc::from(s.params.clone()));
            a.set_headers(ModelRc::from(s.headers.clone()));
            a.set_form(ModelRc::from(s.form.clone()));
            a.set_urlencoded(ModelRc::from(s.urlencoded.clone()));
            a.set_resp_headers(ModelRc::from(s.resp_headers.clone()));
            a.set_stream_msgs(ModelRc::from(s.stream_msgs.clone()));
            a.set_export_list(ModelRc::from(s.export_list.clone()));
            a.set_folders(ModelRc::from(s.folders.clone()));
            a.set_env_vars(ModelRc::from(s.env_vars.clone()));
            a.set_env_names(ModelRc::from(s.env_names.clone()));
        }
        bind(&state);
        state.borrow_mut().refresh_all();
        state
    }

    // ---------------- helpers ----------------

    fn mark_dirty(&mut self) {
        self.dirty = true;
    }

    pub fn save_if_dirty(&mut self) {
        if !self.dirty {
            return;
        }
        match self.store.save(&self.project) {
            Ok(()) => self.dirty = false,
            Err(e) => self.set_status(&format!("保存失败: {}", e)),
        }
    }

    fn set_status(&self, text: &str) {
        self.app.set_status_text(text.into());
    }

    fn vars(&self) -> std::collections::BTreeMap<String, String> {
        self.project.envs.get(self.project.active_env).map(|e| vars::build_vars(&e.vars)).unwrap_or_default()
    }

    fn base_var_name(&self) -> Option<String> {
        let env = self.project.envs.get(self.project.active_env)?;
        env.vars.iter().find(|k| k.enabled && matches!(k.key.trim().to_lowercase().as_str(), "baseurl" | "base_url" | "host")).map(|k| k.key.trim().to_string())
    }

    fn active_request(&self) -> Option<&Request> {
        let id = self.active.as_ref()?;
        find_node(&self.project.root, id)?.request.as_ref()
    }

    fn with_active(&mut self, f: impl FnOnce(&mut Request)) {
        let id = self.active.clone();
        if let Some(id) = id {
            if let Some(r) = find_request_mut(&mut self.project.root, &id) {
                f(r);
                self.mark_dirty();
            }
        }
    }

    fn refresh_all(&mut self) {
        self.app.set_project_name(self.project.name.clone().into());
        self.app.set_project_path(self.store.path().display().to_string().into());
        self.refresh_env();
        self.refresh_tree();
        self.refresh_tabs();
        self.refresh_request();
        self.refresh_response();
    }

    fn refresh_tree(&mut self) {
        let active = self.active.clone();
        let expanded = self.expanded.clone();
        let filter = self.filter.clone();
        let mut flat = Vec::new();
        flatten(&self.project.root, &|id| expanded.contains(id), &filter, 0, &mut flat);
        self.tree.set_vec(
            flat.into_iter()
                .map(|n| TreeNode {
                    id: n.id.clone().into(),
                    name: n.name.clone().into(),
                    depth: n.depth as i32,
                    is_folder: n.is_folder,
                    open: n.open,
                    method: match n.kind {
                        Some(Kind::Http) => n.method.clone().into(),
                        Some(k) => k.label().into(),
                        None => SharedString::new(),
                    },
                    selected: active.as_deref() == Some(n.id.as_str()),
                })
                .collect::<Vec<_>>(),
        );
    }

    fn refresh_tabs(&mut self) {
        let tabs: Vec<Tab> = self
            .tabs
            .iter()
            .filter_map(|id| {
                let n = find_node(&self.project.root, id)?;
                let r = n.request.as_ref()?;
                Some(Tab {
                    id: id.clone().into(),
                    title: n.name.clone().into(),
                    method: if r.kind == Kind::Http { r.method.clone().into() } else { r.kind.label().into() },
                })
            })
            .collect();
        self.tabs_model.set_vec(tabs);
        let idx = self.active.as_ref().and_then(|a| self.tabs.iter().position(|t| t == a)).map(|i| i as i32).unwrap_or(-1);
        self.app.set_active_tab(idx);
    }

    fn refresh_env(&mut self) {
        let names: Vec<SharedString> = self.project.envs.iter().map(|e| e.name.clone().into()).collect();
        self.env_names.set_vec(names);
        self.app.set_env_index(self.project.active_env as i32);
        let vars: Vec<KvRow> = self
            .project
            .envs
            .get(self.project.active_env)
            .map(|e| e.vars.iter().map(kv_row).collect())
            .unwrap_or_default();
        self.env_vars.set_vec(vars);
    }

    pub fn refresh_request(&mut self) {
        let Some(req) = self.active_request().cloned() else {
            self.app.set_has_request(false);
            return;
        };
        self.app.set_has_request(true);
        self.app.set_req_name(req.name.clone().into());
        self.app.set_req_kind(match req.kind {
            Kind::Http => "http",
            Kind::Sse => "sse",
            Kind::WebSocket => "websocket",
            Kind::SocketIo => "socketio",
        }
        .into());
        self.app.set_req_method(req.method.clone().into());
        self.app.set_req_url(req.url.clone().into());
        self.app.set_can_send_messages(req.kind != Kind::Sse);
        let is_busy = self.streams.contains_key(&req.id);
        self.app.set_busy(is_busy);
        self.app.set_send_label(if is_busy { "停止" } else { "发送" }.into());
        self.params.set_vec(req.params.iter().map(kv_row).collect::<Vec<_>>());
        self.headers.set_vec(req.headers.iter().map(kv_row).collect::<Vec<_>>());
        self.form.set_vec(
            req.body.form.iter()
                .map(|f| FormRow { enabled: f.enabled, key: f.key.clone().into(), value: f.value.clone().into(), is_file: f.is_file })
                .collect::<Vec<_>>(),
        );
        self.urlencoded.set_vec(req.body.urlencoded.iter().map(kv_row).collect::<Vec<_>>());
        self.app.set_body_type(req.body.body_type.clone().into());
        self.app.set_raw_type(req.body.raw_type.clone().into());
        self.app.set_raw_body(req.body.raw.clone().into());
        self.app.set_binary_path(req.body.binary_path.clone().into());
        self.app.set_auth_type(req.auth.auth_type.clone().into());
        self.app.set_auth_user(req.auth.username.clone().into());
        self.app.set_auth_pass(req.auth.password.clone().into());
        self.app.set_auth_token(req.auth.token.clone().into());
        self.app.set_auth_key(req.auth.key.clone().into());
        self.app.set_auth_value(req.auth.value.clone().into());
        self.app.set_auth_in_query(req.auth.placement == "query");
        self.app.set_req_desc(req.desc.clone().into());
    }

    fn refresh_response(&mut self) {
        let id = self.active.clone();
        let empty = ResponseState::default();
        let resp = id.as_ref().and_then(|id| self.responses.get(id)).unwrap_or(&empty);
        self.app.set_has_response(!resp.status.is_empty() || !resp.body.is_empty());
        self.app.set_resp_status(resp.status.clone().into());
        self.app.set_resp_error(resp.error);
        self.app.set_resp_time(resp.time.clone().into());
        self.app.set_resp_size(resp.size.clone().into());
        self.app.set_resp_body(resp.body.clone().into());
        self.resp_headers.set_vec(resp.headers.iter().map(|(k, v)| HeaderRow { key: k.clone().into(), value: v.clone().into() }).collect::<Vec<_>>());
        self.stream_msgs.set_vec(resp.msgs.clone());
    }

    fn open_tab(&mut self, id: &str) {
        if !self.tabs.iter().any(|t| t == id) {
            self.tabs.push(id.to_string());
        }
        self.active = Some(id.to_string());
        self.refresh_tabs();
        self.refresh_tree();
        self.refresh_request();
        self.refresh_response();
    }

    fn close_tab(&mut self, index: usize) {
        if index >= self.tabs.len() {
            return;
        }
        let removed = self.tabs.remove(index);
        if let Some(h) = self.streams.remove(&removed) {
            h.cancel.store(true, Ordering::Relaxed);
        }
        if self.active.as_deref() == Some(removed.as_str()) {
            self.active = self.tabs.get(index.saturating_sub(1)).cloned().or_else(|| self.tabs.last().cloned());
        }
        self.refresh_tabs();
        self.refresh_tree();
        self.refresh_request();
        self.refresh_response();
    }

    fn insert_node(&mut self, node: Node) -> Id {
        let id = node.id.clone();
        let parent = self.active.as_ref().and_then(|a| parent_of(&self.project.root, a)).flatten();
        // Insert next to the active node (or into the active folder), otherwise at root.
        let target_parent = match &self.active {
            Some(a) => match find_node(&self.project.root, a) {
                Some(n) if n.is_folder() => Some(a.clone()),
                _ => parent,
            },
            None => None,
        };
        let _ = parent;
        if let Some(children) = get_children_mut(&mut self.project.root, target_parent.as_deref()) {
            let pos = self.active.as_ref().and_then(|a| children.iter().position(|n| n.id == *a)).map(|p| p + 1).unwrap_or(children.len());
            children.insert(pos, node);
        } else {
            self.project.root.push(node);
        }
        self.mark_dirty();
        id
    }

    fn default_export_path(&self) -> String {
        let name: String = self.project.name.chars().filter(|c| c.is_alphanumeric() || *c == '-' || *c == '_').collect();
        let name = if name.is_empty() { "api".to_string() } else { name };
        let file = format!("{}-swagger.json", name);
        match self.store.path().parent().filter(|p| !p.as_os_str().is_empty()) {
            Some(dir) => dir.join(&file).display().to_string(),
            None => file,
        }
    }

    fn refresh_export_list(&mut self) {
        let mut reqs = Vec::new();
        walk_requests(&self.project.root, &mut Vec::new(), &mut reqs);
        let items: Vec<SelectItem> = reqs
            .iter()
            .filter(|(_, r)| r.kind == Kind::Http)
            .map(|(_, r)| SelectItem { id: r.id.clone().into(), title: r.name.clone().into(), method: r.method.clone().into(), selected: true })
            .collect();
        let count = items.len();
        self.export_list.set_vec(items);
        self.app.set_export_selected_count(count as i32);
        self.app.set_export_file(self.default_export_path().into());
    }

    fn selected_export_ids(&self) -> HashSet<String> {
        self.export_list.iter().filter(|i| i.selected).map(|i| i.id.to_string()).collect()
    }

    fn refresh_folders(&mut self, exclude: &str) {
        let mut list = Vec::new();
        collect_folders(&self.project.root, 0, &mut list);
        let excluded: HashSet<Id> = find_node(&self.project.root, exclude).map(|n| descendant_ids(n)).unwrap_or_default();
        list.push(("".into(), "（根目录）".into(), 0));
        self.folders.set_vec(
            list.iter()
                .filter(|(id, _, _)| !excluded.contains(id) && id != exclude)
                .map(|(id, name, depth)| FolderRow { id: id.clone().into(), name: name.clone().into(), depth: *depth as i32 })
                .collect::<Vec<_>>(),
        );
    }

    fn ctx_actions_for(&self, id: &str) -> Vec<SharedString> {
        match find_node(&self.project.root, id) {
            Some(n) if n.is_folder() => vec!["新建 HTTP 接口", "新建目录", "重命名", "移动到…", "删除"],
            Some(_) => vec!["重命名", "复制", "移动到…", "删除"],
            None => vec![],
        }
        .into_iter()
        .map(Into::into)
        .collect()
    }

    fn send(&mut self) {
        let Some(req) = self.active_request().cloned() else { return };
        if req.url.trim().is_empty() {
            self.set_status("请先填写请求 URL");
            return;
        }
        let vars = self.vars();
        let prep = match net::build_prepared(&req, &vars) {
            Ok(p) => p,
            Err(e) => {
                self.set_status(&format!("请求构建失败: {}", e));
                return;
            }
        };
        let id = req.id.clone();
        let tx = self.tx.clone();
        self.app.set_busy(true);
        self.app.set_send_label("停止".into());
        match req.kind {
            Kind::Http => {
                self.set_status("请求中…");
                std::thread::spawn(move || {
                    let result = net::http::send(prep);
                    let _ = tx.send(UiEvent::Http { id, result });
                });
            }
            Kind::Sse => {
                let cancel = Arc::new(AtomicBool::new(false));
                let c2 = cancel.clone();
                let mut resp = ResponseState::default();
                resp.msgs.clear();
                resp.msgs.push(StreamMsg { time: time_hms().into(), direction: "info".into(), label: "连接".into(), text: "正在连接…".into() });
                self.responses.insert(id.clone(), resp);
                self.streams.insert(
                    id.clone(),
                    StreamHandle { cancel, ws_outbox: Arc::new(Mutex::new(Vec::new())), sio_outbox: Arc::new(Mutex::new(Vec::new())) },
                );
                std::thread::spawn(move || {
                    net::sse::run(prep, c2, move |ev| {
                        let msg = match ev {
                            net::sse::StreamEvent::Connected(status, _) => UiEvent::StreamConnected { id: id.clone(), status: status.to_string() },
                            net::sse::StreamEvent::Sse { event, data, .. } => UiEvent::Stream { id: id.clone(), direction: "in", label: event, text: data },
                            net::sse::StreamEvent::Text(t) => UiEvent::Stream { id: id.clone(), direction: "in", label: String::new(), text: t },
                            net::sse::StreamEvent::Error(e) => UiEvent::Stream { id: id.clone(), direction: "error", label: "错误".into(), text: e },
                            net::sse::StreamEvent::Closed => UiEvent::StreamClosed { id: id.clone() },
                        };
                        let _ = tx.send(msg);
                    });
                });
            }
            Kind::WebSocket => {
                let cancel = Arc::new(AtomicBool::new(false));
                let c2 = cancel.clone();
                let outbox: net::ws::Outbox = Arc::new(Mutex::new(Vec::new()));
                let ob2 = outbox.clone();
                let mut resp = ResponseState::default();
                resp.msgs.clear();
                resp.msgs.push(StreamMsg { time: time_hms().into(), direction: "info".into(), label: "连接".into(), text: "正在连接…".into() });
                self.responses.insert(id.clone(), resp);
                self.streams.insert(id.clone(), StreamHandle { cancel, ws_outbox: outbox, sio_outbox: Arc::new(Mutex::new(Vec::new())) });
                std::thread::spawn(move || {
                    net::ws::run(prep, c2, ob2, move |ev| {
                        let msg = match ev {
                            net::ws::WsEvent::Connected(status, _) => UiEvent::StreamConnected { id: id.clone(), status: status.to_string() },
                            net::ws::WsEvent::In(t) => UiEvent::Stream { id: id.clone(), direction: "in", label: String::new(), text: t },
                            net::ws::WsEvent::Out(t) => UiEvent::Stream { id: id.clone(), direction: "out", label: "发送".into(), text: t },
                            net::ws::WsEvent::Error(e) => UiEvent::Stream { id: id.clone(), direction: "error", label: "错误".into(), text: e },
                            net::ws::WsEvent::Closed => UiEvent::StreamClosed { id: id.clone() },
                        };
                        let _ = tx.send(msg);
                    });
                });
            }
            Kind::SocketIo => {
                let cancel = Arc::new(AtomicBool::new(false));
                let c2 = cancel.clone();
                let outbox: net::sio::Outbox = Arc::new(Mutex::new(Vec::new()));
                let ob2 = outbox.clone();
                let mut resp = ResponseState::default();
                resp.msgs.clear();
                resp.msgs.push(StreamMsg { time: time_hms().into(), direction: "info".into(), label: "连接".into(), text: "正在连接…".into() });
                self.responses.insert(id.clone(), resp);
                self.streams.insert(id.clone(), StreamHandle { cancel, ws_outbox: Arc::new(Mutex::new(Vec::new())), sio_outbox: outbox });
                let (stx, srx) = mpsc::channel();
                std::thread::spawn(move || {
                    net::sio::run(prep, c2, ob2, stx);
                });
                let id2 = id.clone();
                let tx2 = self.tx.clone();
                std::thread::spawn(move || {
                    for ev in srx {
                        let msg = match ev {
                            net::sio::SioEvent::Connected => UiEvent::StreamConnected { id: id2.clone(), status: "connected".into() },
                            net::sio::SioEvent::Event { name, data } => UiEvent::Stream { id: id2.clone(), direction: "in", label: name, text: data },
                            net::sio::SioEvent::Error(e) => UiEvent::Stream { id: id2.clone(), direction: "error", label: "错误".into(), text: e },
                            net::sio::SioEvent::Closed => UiEvent::StreamClosed { id: id2.clone() },
                        };
                        let _ = tx2.send(msg);
                    }
                });
            }
        }
        self.refresh_response();
    }

    fn stop(&mut self) {
        if let Some(h) = self.active.as_ref().and_then(|id| self.streams.remove(id)) {
            h.cancel.store(true, Ordering::Relaxed);
        }
        self.app.set_busy(false);
        self.app.set_send_label("发送".into());
    }

    fn drain_events(&mut self) {
        while let Ok(ev) = self.rx.try_recv() {
            match ev {
                UiEvent::Http { id, result } => {
                    let error = result.status == 0;
                    let body_text = if error { String::from_utf8_lossy(&result.body).to_string() } else { net::pretty_body(&result.body, result.content_type.as_deref()) };
                    let headers = result.headers.clone();
                    let state = ResponseState {
                        status: if error { "请求失败".into() } else { format!("{} {}", result.status, status_text(result.status)) },
                        error,
                        time: format!("{} ms", result.time_ms),
                        size: net::format_size(result.body.len()),
                        headers,
                        body: body_text,
                        msgs: Vec::new(),
                    };
                    let is_active = self.active.as_deref() == Some(id.as_str());
                    self.responses.insert(id, state);
                    if is_active {
                        self.app.set_busy(false);
                        self.app.set_send_label("发送".into());
                        self.refresh_response();
                    }
                    self.set_status(if error { "请求失败" } else { "请求完成" });
                }
                UiEvent::StreamConnected { id, status } => {
                    if let Some(r) = self.responses.get_mut(&id) {
                        r.status = if status.chars().all(|c| c.is_ascii_digit()) { format!("{} {}", status, status_text(status.parse().unwrap_or(0))) } else { status };
                        r.error = false;
                        r.msgs.push(StreamMsg { time: time_hms().into(), direction: "info".into(), label: "连接".into(), text: "已连接".into() });
                    }
                    if self.active.as_deref() == Some(id.as_str()) {
                        self.refresh_response();
                    }
                }
                UiEvent::Stream { id, direction, label, text } => {
                    if let Some(r) = self.responses.get_mut(&id) {
                        r.msgs.push(StreamMsg { time: time_hms().into(), direction: direction.into(), label: label.into(), text: text.into() });
                        if r.msgs.len() > 2000 {
                            let drop = r.msgs.len() - 2000;
                            r.msgs.drain(0..drop);
                        }
                    }
                    if self.active.as_deref() == Some(id.as_str()) {
                        self.refresh_response();
                    }
                }
                UiEvent::StreamClosed { id } => {
                    self.streams.remove(&id);
                    if let Some(r) = self.responses.get_mut(&id) {
                        r.msgs.push(StreamMsg { time: time_hms().into(), direction: "info".into(), label: "断开".into(), text: "连接已关闭".into() });
                    }
                    if self.active.as_deref() == Some(id.as_str()) {
                        self.app.set_busy(false);
                        self.app.set_send_label("发送".into());
                        self.refresh_response();
                    }
                }
            }
        }
    }

    fn do_import(&mut self) {
        let format_idx = self.app.get_import_format();
        let format = match format_idx {
            0 | 1 => io::Format::Swagger,
            2 => io::Format::Postman,
            3 => io::Format::Apifox,
            4 => io::Format::YApi,
            _ => io::Format::Curl,
        };
        let pasted = self.app.get_import_text().trim().to_string();
        let mut from_paste = false;
        let text = if format == io::Format::Curl {
            if pasted.is_empty() {
                self.app.set_import_status("请粘贴 cURL 命令".into());
                return;
            }
            from_paste = true;
            pasted
        } else if format_idx == 1 && !self.app.get_import_url().trim().is_empty() {
            let url = self.app.get_import_url().to_string();
            self.set_status("正在下载 Swagger 文档…");
            let client = match net::http::client() {
                Ok(c) => c,
                Err(e) => {
                    self.app.set_import_status(format!("网络初始化失败: {}", e).into());
                    return;
                }
            };
            match client.get(url.trim()).send() {
                Ok(resp) => match resp.text() {
                    Ok(t) => t,
                    Err(e) => {
                        self.app.set_import_status(format!("读取失败: {}", e).into());
                        return;
                    }
                },
                Err(e) => {
                    self.app.set_import_status(format!("下载失败: {}", e).into());
                    return;
                }
            }
        } else if !pasted.is_empty() {
            from_paste = true;
            pasted
        } else if format_idx == 1 {
            self.app.set_import_status("请填写 Swagger URL，或直接粘贴文档内容".into());
            return;
        } else {
            let path = self.app.get_import_file().to_string();
            if path.trim().is_empty() {
                self.app.set_import_status("请选择文件，或直接粘贴文档内容".into());
                return;
            }
            match std::fs::read_to_string(path.trim()) {
                Ok(t) => t,
                Err(e) => {
                    self.app.set_import_status(format!("读取文件失败: {}", e).into());
                    return;
                }
            }
        };
        let format = if from_paste || format_idx == 0 { io::detect(&text).unwrap_or(format) } else { format };
        let base_var = self.base_var_name();
        match io::import_text(format, &text, base_var.as_deref()) {
            Ok(nodes) => {
                let count = count_leaves(&nodes);
                if self.app.get_import_as_new() {
                    self.project = Project { name: format!("导入的项目 {}", time_hms()), envs: self.project.envs.clone(), active_env: self.project.active_env, root: nodes, ..Default::default() };
                    self.tabs.clear();
                    self.active = None;
                } else {
                    self.project.root.extend(nodes);
                }
                self.mark_dirty();
                self.save_if_dirty();
                self.app.set_show_import(false);
                self.app.set_import_status("".into());
                self.refresh_all();
                self.set_status(&format!("已导入 {} 个接口", count));
            }
            Err(e) => self.app.set_import_status(format!("{}", e).into()),
        }
    }

    fn do_export(&mut self) {
        let path = self.app.get_export_file().to_string();
        if path.trim().is_empty() {
            self.app.set_export_status("请填写导出文件路径".into());
            return;
        }
        let ids = self.selected_export_ids();
        if ids.is_empty() {
            self.app.set_export_status("请至少选择一个接口".into());
            return;
        }
        let doc = io::export::export(&self.project, &ids);
        let text = serde_json::to_string_pretty(&doc).unwrap_or_default();
        match std::fs::write(path.trim(), text) {
            Ok(()) => {
                self.app.set_show_export(false);
                self.set_status(&format!("已导出到 {}", path));
            }
            Err(e) => self.app.set_export_status(format!("写入失败: {}", e).into()),
        }
    }

    fn run_prompt(&mut self, value: &str) {
        let action = self.prompt.take();
        self.app.set_show_prompt(false);
        let value = value.trim().to_string();
        if value.is_empty() {
            return;
        }
        match action {
            Some(PromptAction::NewFolder(parent)) => {
                let id = new_id();
                let node = Node::folder(&value);
                if let Some(children) = get_children_mut(&mut self.project.root, parent.as_deref()) {
                    children.push(node);
                } else {
                    self.project.root.push(node);
                }
                self.expanded.insert(id);
                self.mark_dirty();
                self.refresh_tree();
            }
            Some(PromptAction::Rename(id)) => {
                if let Some(n) = find_node_mut(&mut self.project.root, &id) {
                    n.name = value.clone();
                    if let Some(r) = n.request.as_mut() {
                        r.name = value;
                    }
                }
                self.mark_dirty();
                self.refresh_tree();
                self.refresh_tabs();
                self.refresh_request();
            }
            Some(PromptAction::NewEnv) => {
                self.project.envs.push(Env { name: value, vars: vec![] });
                self.project.active_env = self.project.envs.len() - 1;
                self.mark_dirty();
                self.refresh_env();
            }
            Some(PromptAction::RenameEnv(idx)) => {
                if let Some(e) = self.project.envs.get_mut(idx) {
                    e.name = value;
                }
                self.mark_dirty();
                self.refresh_env();
            }
            None => {}
        }
    }
}

fn kv_row(k: &Kv) -> KvRow {
    KvRow { enabled: k.enabled, key: k.key.clone().into(), value: k.value.clone().into(), desc: k.desc.clone().into() }
}

fn descendant_ids(n: &Node) -> HashSet<Id> {
    let mut set = HashSet::new();
    set.insert(n.id.clone());
    for c in &n.children {
        set.extend(descendant_ids(c));
    }
    set
}

fn count_leaves(nodes: &[Node]) -> usize {
    nodes.iter().map(|n| if n.is_folder() { count_leaves(&n.children) } else { 1 }).sum()
}

fn status_text(code: u16) -> &'static str {
    match code {
        200 => "OK",
        201 => "Created",
        202 => "Accepted",
        204 => "No Content",
        301 => "Moved Permanently",
        302 => "Found",
        304 => "Not Modified",
        400 => "Bad Request",
        401 => "Unauthorized",
        403 => "Forbidden",
        404 => "Not Found",
        405 => "Method Not Allowed",
        409 => "Conflict",
        422 => "Unprocessable Entity",
        429 => "Too Many Requests",
        500 => "Internal Server Error",
        502 => "Bad Gateway",
        503 => "Service Unavailable",
        504 => "Gateway Timeout",
        _ => "",
    }
}

fn bind(state: &Rc<RefCell<App>>) {
    let w = state.clone();
    macro_rules! cb {
        ($name:ident, $($arg:ident : $ty:ty),*) => {{
            let s = w.clone();
            state.borrow().app.$name(move |$($arg: $ty),*| {
                if let Ok(mut st) = s.try_borrow_mut() {
                    st.$name($($arg),*);
                }
            });
        }};
    }
    cb!(on_filter_changed, text: SharedString);
    cb!(on_select_node, id: SharedString);
    cb!(on_toggle_folder, id: SharedString);
    cb!(on_menu_new, index: i32);
    cb!(on_menu_import, index: i32);
    cb!(on_open_export_dialog,);
    cb!(on_tree_action, id: SharedString, index: i32);
    cb!(on_open_env_dialog,);
    cb!(on_env_selected, index: i32);
    cb!(on_select_tab, index: i32);
    cb!(on_close_tab, index: i32);
    cb!(on_set_name, v: SharedString);
    cb!(on_set_method, v: SharedString);
    cb!(on_set_url, v: SharedString);
    cb!(on_set_editor_tab, i: i32);
    cb!(on_param_enabled, i: i32, v: bool);
    cb!(on_param_key, i: i32, v: SharedString);
    cb!(on_param_value, i: i32, v: SharedString);
    cb!(on_param_remove, i: i32);
    cb!(on_param_add,);
    cb!(on_header_enabled, i: i32, v: bool);
    cb!(on_header_key, i: i32, v: SharedString);
    cb!(on_header_value, i: i32, v: SharedString);
    cb!(on_header_remove, i: i32);
    cb!(on_header_add,);
    cb!(on_form_enabled, i: i32, v: bool);
    cb!(on_form_key, i: i32, v: SharedString);
    cb!(on_form_value, i: i32, v: SharedString);
    cb!(on_form_toggle_file, i: i32);
    cb!(on_form_remove, i: i32);
    cb!(on_form_add,);
    cb!(on_urlencoded_enabled, i: i32, v: bool);
    cb!(on_urlencoded_key, i: i32, v: SharedString);
    cb!(on_urlencoded_value, i: i32, v: SharedString);
    cb!(on_urlencoded_remove, i: i32);
    cb!(on_urlencoded_add,);
    cb!(on_set_body_type, v: SharedString);
    cb!(on_set_raw_type, v: SharedString);
    cb!(on_set_raw_body, v: SharedString);
    cb!(on_set_binary_path, v: SharedString);
    cb!(on_browse_binary,);
    cb!(on_set_auth_type, v: SharedString);
    cb!(on_set_auth, field: SharedString, v: SharedString);
    cb!(on_set_auth_in_query, v: bool);
    cb!(on_set_desc, v: SharedString);
    cb!(on_send,);
    cb!(on_stop,);
    cb!(on_set_resp_tab, i: i32);
    cb!(on_send_message, event: SharedString, text: SharedString);
    cb!(on_clear_stream,);
    cb!(on_save_response,);
    cb!(on_copy_header, i: i32);
    cb!(on_copy_headers_all,);
    cb!(on_set_import_format, i: i32);
    cb!(on_browse_import,);
    cb!(on_do_import,);
    cb!(on_set_import_url, v: SharedString);
    cb!(on_set_import_file, v: SharedString);
    cb!(on_set_import_text, v: SharedString);
    cb!(on_toggle_export_item, i: i32);
    cb!(on_toggle_export_all, v: bool);
    cb!(on_browse_export,);
    cb!(on_do_export,);
    cb!(on_move_to, target: SharedString);
    cb!(on_prompt_ok, v: SharedString);
    cb!(on_confirm_ok,);
    cb!(on_confirm_cancel,);
    cb!(on_delete_current,);
    cb!(on_env_add,);
    cb!(on_env_delete,);
    cb!(on_env_rename, current: SharedString);
    cb!(on_env_var_enabled, i: i32, v: bool);
    cb!(on_env_var_name, i: i32, v: SharedString);
    cb!(on_env_var_value, i: i32, v: SharedString);
    cb!(on_env_var_remove, i: i32);
    cb!(on_env_var_add,);

    // event pump + autosave
    let s1 = state.clone();
    let timer = slint::Timer::default();
    timer.start(slint::TimerMode::Repeated, std::time::Duration::from_millis(60), move || { if let Ok(mut s) = s1.try_borrow_mut() { s.drain_events(); } });
    std::mem::forget(timer);
    let s2 = state.clone();
    let saver = slint::Timer::default();
    saver.start(slint::TimerMode::Repeated, std::time::Duration::from_secs(2), move || { if let Ok(mut s) = s2.try_borrow_mut() { s.save_if_dirty(); } });
    std::mem::forget(saver);
}

impl App {
    fn on_filter_changed(&mut self, text: SharedString) {
        self.filter = text.to_string();
        self.refresh_tree();
    }
    fn on_select_node(&mut self, id: SharedString) {
        let id = id.to_string();
        self.app.set_ctx_actions(ModelRc::from(Rc::new(VecModel::from(self.ctx_actions_for(&id)))));
        match find_node(&self.project.root, &id) {
            Some(n) if n.is_folder() => {
                if self.expanded.contains(&id) {
                    self.expanded.remove(&id);
                } else {
                    self.expanded.insert(id.clone());
                }
                self.active = Some(id.clone());
                self.refresh_tree();
            }
            Some(_) => self.open_tab(&id),
            None => {}
        }
    }
    fn on_toggle_folder(&mut self, id: SharedString) {
        let id = id.to_string();
        if self.expanded.contains(&id) {
            self.expanded.remove(&id);
        } else {
            self.expanded.insert(id);
        }
        self.refresh_tree();
    }
    fn on_menu_new(&mut self, index: i32) {
        match index {
            0..=3 => {
                let kind = match index {
                    0 => Kind::Http,
                    1 => Kind::Sse,
                    2 => Kind::WebSocket,
                    _ => Kind::SocketIo,
                };
                let req = Request::new(kind);
                let name = req.name.clone();
                let node = Node::leaf(req);
                if let Some(parent) = self.active.as_ref().and_then(|a| find_node(&self.project.root, a)).filter(|n| n.is_folder()).map(|n| n.id.clone()) {
                    self.expanded.insert(parent);
                }
                let id = self.insert_node(node);
                let _ = name;
                self.open_tab(&id);
                self.save_if_dirty();
            }
            4 => {
                self.app.set_import_format(5);
                self.app.set_import_text("".into());
                self.app.set_import_status("".into());
                self.app.set_show_import(true);
            }
            _ => {
                let parent = self.active.as_ref().and_then(|a| find_node(&self.project.root, a)).filter(|n| n.is_folder()).map(|n| n.id.clone());
                self.prompt = Some(PromptAction::NewFolder(parent));
                self.app.set_prompt_title("新建目录".into());
                self.app.set_prompt_text("".into());
                self.app.set_show_prompt(true);
            }
        }
    }
    fn on_menu_import(&mut self, index: i32) {
        self.app.set_import_format(index.clamp(0, 5));
        self.app.set_import_status("".into());
        self.app.set_show_import(true);
    }
    fn on_open_export_dialog(&mut self) {
        self.refresh_export_list();
        self.app.set_export_status("".into());
        self.app.set_show_export(true);
    }
    fn on_tree_action(&mut self, id: SharedString, index: i32) {
        let id = id.to_string();
        let is_folder = find_node(&self.project.root, &id).map(|n| n.is_folder()).unwrap_or(false);
        match (is_folder, index) {
            (true, 0) => {
                let req = Request::new(Kind::Http);
                let node = Node::leaf(req);
                if let Some(children) = get_children_mut(&mut self.project.root, Some(&id)) {
                    children.push(node);
                }
                self.expanded.insert(id.clone());
                self.mark_dirty();
                self.refresh_tree();
            }
            (false, 0) => self.start_rename(&id),
            (true, 1) => {
                self.prompt = Some(PromptAction::NewFolder(Some(id)));
                self.app.set_prompt_title("新建目录".into());
                self.app.set_prompt_text("".into());
                self.app.set_show_prompt(true);
            }
            (false, 1) => {
                if let Some(n) = find_node(&self.project.root, &id).cloned() {
                    let mut copy = n.clone();
                    copy.id = new_id();
                    if let Some(r) = copy.request.as_mut() {
                        r.id = copy.id.clone();
                        r.name = format!("{} 副本", r.name);
                        copy.name = r.name.clone();
                    }
                    self.insert_node(copy);
                    self.refresh_tree();
                    self.save_if_dirty();
                }
            }
            (true, 2) => self.start_rename(&id),
            (true, 3) | (false, 2) => {
                self.refresh_folders(&id);
                self.app.set_show_move(true);
            }
            (true, 4) | (false, 3) => self.ask_delete(&id),
            _ => {}
        }
    }
    fn ask_delete(&mut self, id: &str) {
        let Some(n) = find_node(&self.project.root, id) else { return };
        let name = n.name.clone();
        let text = if n.is_folder() {
            format!("确定要删除目录「{}」及其下所有接口吗？此操作不可恢复。", name)
        } else {
            format!("确定要删除接口「{}」吗？此操作不可恢复。", name)
        };
        self.pending_delete = Some(id.to_string());
        self.app.set_confirm_title("删除确认".into());
        self.app.set_confirm_text(text.into());
        self.app.set_show_confirm(true);
    }
    fn delete_node(&mut self, id: &str) {
        let name = find_node(&self.project.root, id).map(|n| n.name.clone()).unwrap_or_default();
        if remove_node(&mut self.project.root, id).is_some() {
            if let Some(h) = self.streams.remove(id) {
                h.cancel.store(true, Ordering::Relaxed);
            }
            self.tabs.retain(|t| find_node(&self.project.root, t).is_some());
            if self.active.as_deref() == Some(id) {
                self.active = self.tabs.last().cloned();
            }
            self.mark_dirty();
            self.save_if_dirty();
            self.refresh_all();
            self.set_status(&format!("已删除「{}」", name));
        }
    }
    fn on_confirm_ok(&mut self) {
        self.app.set_show_confirm(false);
        if let Some(id) = self.pending_delete.take() {
            self.delete_node(&id);
        }
    }
    fn on_confirm_cancel(&mut self) {
        self.pending_delete = None;
        self.app.set_show_confirm(false);
    }
    fn on_delete_current(&mut self) {
        if let Some(id) = self.active.clone() {
            self.ask_delete(&id);
        }
    }
    fn start_rename(&mut self, id: &str) {
        let name = find_node(&self.project.root, id).map(|n| n.name.clone()).unwrap_or_default();
        self.prompt = Some(PromptAction::Rename(id.to_string()));
        self.app.set_prompt_title("重命名".into());
        self.app.set_prompt_text(name.into());
        self.app.set_show_prompt(true);
    }
    fn on_env_selected(&mut self, index: i32) {
        if (index as usize) < self.project.envs.len() {
            self.project.active_env = index as usize;
            self.mark_dirty();
            self.refresh_env();
        }
    }
    fn on_open_env_dialog(&mut self) {
        self.app.set_env_status("".into());
        self.app.set_show_env(true);
        self.refresh_env();
    }
    fn on_select_tab(&mut self, index: i32) {
        if let Some(id) = self.tabs.get(index as usize).cloned() {
            self.active = Some(id);
            self.refresh_tabs();
            self.refresh_tree();
            self.refresh_request();
            self.refresh_response();
        }
    }
    fn on_close_tab(&mut self, index: i32) {
        self.close_tab(index as usize);
    }
    fn on_set_name(&mut self, v: SharedString) {
        let v = v.to_string();
        self.with_active(|r| r.name = v.clone());
        if let Some(n) = self.active.as_ref().and_then(|a| find_node_mut(&mut self.project.root, a)) {
            n.name = v;
        }
        self.refresh_tree();
        self.refresh_tabs();
    }
    fn on_set_method(&mut self, v: SharedString) {
        let v = v.to_string();
        self.with_active(|r| r.method = v);
        self.refresh_tree();
        self.refresh_tabs();
    }
    fn on_set_url(&mut self, v: SharedString) {
        self.with_active(|r| r.url = v.to_string());
    }
    fn on_set_editor_tab(&mut self, i: i32) {
        self.app.set_editor_tab(i);
    }
    fn kv_edit(model: &VecModel<KvRow>, list: &mut Vec<Kv>, i: i32, f: impl Fn(&mut Kv)) {
        if let Some(row) = list.get_mut(i as usize) {
            f(row);
            model.set_row_data(i as usize, kv_row(row));
        }
    }
    fn on_param_enabled(&mut self, i: i32, v: bool) { let m = self.params.clone(); self.with_active(|r| Self::kv_edit(&m, &mut r.params, i, |k| k.enabled = v)); }
    fn on_param_key(&mut self, i: i32, v: SharedString) { let m = self.params.clone(); let v = v.to_string(); self.with_active(|r| Self::kv_edit(&m, &mut r.params, i, |k| k.key = v.clone())); }
    fn on_param_value(&mut self, i: i32, v: SharedString) { let m = self.params.clone(); let v = v.to_string(); self.with_active(|r| Self::kv_edit(&m, &mut r.params, i, |k| k.value = v.clone())); }
    fn on_param_remove(&mut self, i: i32) { self.with_active(|r| { if (i as usize) < r.params.len() { r.params.remove(i as usize); } }); if let Some(r) = self.active_request() { self.params.set_vec(r.params.iter().map(kv_row).collect::<Vec<_>>()); } }
    fn on_param_add(&mut self) { self.with_active(|r| r.params.push(Kv::default())); self.params.push(kv_row(&Kv::default())); }
    fn on_header_enabled(&mut self, i: i32, v: bool) { let m = self.headers.clone(); self.with_active(|r| Self::kv_edit(&m, &mut r.headers, i, |k| k.enabled = v)); }
    fn on_header_key(&mut self, i: i32, v: SharedString) { let m = self.headers.clone(); let v = v.to_string(); self.with_active(|r| Self::kv_edit(&m, &mut r.headers, i, |k| k.key = v.clone())); }
    fn on_header_value(&mut self, i: i32, v: SharedString) { let m = self.headers.clone(); let v = v.to_string(); self.with_active(|r| Self::kv_edit(&m, &mut r.headers, i, |k| k.value = v.clone())); }
    fn on_header_remove(&mut self, i: i32) { self.with_active(|r| { if (i as usize) < r.headers.len() { r.headers.remove(i as usize); } }); if let Some(r) = self.active_request() { self.headers.set_vec(r.headers.iter().map(kv_row).collect::<Vec<_>>()); } }
    fn on_header_add(&mut self) { self.with_active(|r| r.headers.push(Kv::default())); self.headers.push(kv_row(&Kv::default())); }
    fn form_row(f: &FormEntry) -> FormRow { FormRow { enabled: f.enabled, key: f.key.clone().into(), value: f.value.clone().into(), is_file: f.is_file } }
    fn on_form_enabled(&mut self, i: i32, v: bool) { let m = self.form.clone(); self.with_active(|r| { if let Some(f) = r.body.form.get_mut(i as usize) { f.enabled = v; m.set_row_data(i as usize, Self::form_row(f)); } }); }
    fn on_form_key(&mut self, i: i32, v: SharedString) { let m = self.form.clone(); let v = v.to_string(); self.with_active(|r| { if let Some(f) = r.body.form.get_mut(i as usize) { f.key = v.clone(); m.set_row_data(i as usize, Self::form_row(f)); } }); }
    fn on_form_value(&mut self, i: i32, v: SharedString) { let m = self.form.clone(); let v = v.to_string(); self.with_active(|r| { if let Some(f) = r.body.form.get_mut(i as usize) { f.value = v.clone(); m.set_row_data(i as usize, Self::form_row(f)); } }); }
    fn on_form_toggle_file(&mut self, i: i32) { let m = self.form.clone(); self.with_active(|r| { if let Some(f) = r.body.form.get_mut(i as usize) { f.is_file = !f.is_file; m.set_row_data(i as usize, Self::form_row(f)); } }); }
    fn on_form_remove(&mut self, i: i32) { self.with_active(|r| { if (i as usize) < r.body.form.len() { r.body.form.remove(i as usize); } }); if let Some(r) = self.active_request() { self.form.set_vec(r.body.form.iter().map(Self::form_row).collect::<Vec<_>>()); } }
    fn on_form_add(&mut self) { self.with_active(|r| r.body.form.push(FormEntry::default())); self.form.push(Self::form_row(&FormEntry::default())); }
    fn on_urlencoded_enabled(&mut self, i: i32, v: bool) { let m = self.urlencoded.clone(); self.with_active(|r| Self::kv_edit(&m, &mut r.body.urlencoded, i, |k| k.enabled = v)); }
    fn on_urlencoded_key(&mut self, i: i32, v: SharedString) { let m = self.urlencoded.clone(); let v = v.to_string(); self.with_active(|r| Self::kv_edit(&m, &mut r.body.urlencoded, i, |k| k.key = v.clone())); }
    fn on_urlencoded_value(&mut self, i: i32, v: SharedString) { let m = self.urlencoded.clone(); let v = v.to_string(); self.with_active(|r| Self::kv_edit(&m, &mut r.body.urlencoded, i, |k| k.value = v.clone())); }
    fn on_urlencoded_remove(&mut self, i: i32) { self.with_active(|r| { if (i as usize) < r.body.urlencoded.len() { r.body.urlencoded.remove(i as usize); } }); if let Some(r) = self.active_request() { self.urlencoded.set_vec(r.body.urlencoded.iter().map(kv_row).collect::<Vec<_>>()); } }
    fn on_urlencoded_add(&mut self) { self.with_active(|r| r.body.urlencoded.push(Kv::default())); self.urlencoded.push(kv_row(&Kv::default())); }
    fn on_set_body_type(&mut self, v: SharedString) { let v = v.to_string(); self.with_active(|r| r.body.body_type = v.clone()); self.app.set_body_type(v.into()); }
    fn on_set_raw_type(&mut self, v: SharedString) { let v = v.to_string(); self.with_active(|r| r.body.raw_type = v.clone()); self.app.set_raw_type(v.into()); }
    fn on_set_raw_body(&mut self, v: SharedString) { self.with_active(|r| r.body.raw = v.to_string()); }
    fn on_set_binary_path(&mut self, v: SharedString) { self.with_active(|r| r.body.binary_path = v.to_string()); }
    fn on_browse_binary(&mut self) {
        if let Some(p) = rfd::FileDialog::new().pick_file() {
            let p = p.display().to_string();
            self.app.set_binary_path(p.clone().into());
            self.with_active(|r| r.body.binary_path = p);
        }
    }
    fn on_set_auth_type(&mut self, v: SharedString) { let v = v.to_string(); self.with_active(|r| r.auth.auth_type = v.clone()); self.app.set_auth_type(v.into()); }
    fn on_set_auth(&mut self, field: SharedString, v: SharedString) {
        let v = v.to_string();
        self.with_active(|r| match field.as_str() {
            "user" => r.auth.username = v.clone(),
            "pass" => r.auth.password = v.clone(),
            "token" => r.auth.token = v.clone(),
            "key" => r.auth.key = v.clone(),
            _ => r.auth.value = v.clone(),
        });
    }
    fn on_set_auth_in_query(&mut self, v: bool) { self.with_active(|r| r.auth.placement = if v { "query".into() } else { "header".into() }); self.app.set_auth_in_query(v); }
    fn on_set_desc(&mut self, v: SharedString) { self.with_active(|r| r.desc = v.to_string()); }
    fn on_send(&mut self) { self.send(); }
    fn on_stop(&mut self) { self.stop(); }
    fn on_set_resp_tab(&mut self, i: i32) { self.app.set_resp_tab(i); }
    fn on_send_message(&mut self, event: SharedString, text: SharedString) {
        let text = text.to_string();
        if text.is_empty() { return; }
        let Some(id) = self.active.clone() else { return };
        let Some(h) = self.streams.get(&id) else {
            if let Some(r) = self.responses.get_mut(&id) {
                r.msgs.push(StreamMsg { time: time_hms().into(), direction: "error".into(), label: "错误".into(), text: "尚未连接，请先点击「发送」建立连接".into() });
            }
            if self.active.as_deref() == Some(id.as_str()) {
                self.refresh_response();
            }
            return;
        };
        let _ = h.ws_outbox.lock().map(|mut q| q.push(text.clone()));
        let _ = h.sio_outbox.lock().map(|mut q| q.push((event.to_string(), text)));
    }
    fn on_clear_stream(&mut self) {
        if let Some(id) = self.active.clone() {
            if let Some(r) = self.responses.get_mut(&id) { r.msgs.clear(); }
        }
        self.refresh_response();
    }
    fn copy_text(&mut self, text: String, ok_msg: &str) {
        match arboard::Clipboard::new().and_then(|mut c| c.set_text(text)) {
            Ok(()) => self.set_status(ok_msg),
            Err(e) => self.set_status(&format!("复制失败: {}", e)),
        }
    }
    fn on_copy_header(&mut self, i: i32) {
        let Some(row) = self.resp_headers.row_data(i as usize) else { return };
        let line = format!("{}: {}", row.key, row.value);
        self.copy_text(line, &format!("已复制响应头 {}", row.key));
    }
    fn on_copy_headers_all(&mut self) {
        let lines: Vec<String> = self.resp_headers.iter().map(|h| format!("{}: {}", h.key, h.value)).collect();
        if lines.is_empty() {
            return;
        }
        let n = lines.len();
        self.copy_text(lines.join("
"), &format!("已复制全部响应头（{} 条）", n));
    }
    fn on_save_response(&mut self) {
        if let Some(p) = rfd::FileDialog::new().set_file_name("response.txt").save_file() {
            let body = self.app.get_resp_body().to_string();
            if let Err(e) = std::fs::write(p, body) { self.set_status(&format!("保存失败: {}", e)); }
        }
    }
    fn on_set_import_format(&mut self, i: i32) { self.app.set_import_format(i); }
    fn on_browse_import(&mut self) {
        if let Some(p) = rfd::FileDialog::new().add_filter("API 文档", &["json", "yaml", "yml", "txt"]).pick_file() {
            let p = p.display().to_string();
            self.app.set_import_file(p.clone().into());
            if self.app.get_import_format() == 0 {
                if let Ok(t) = std::fs::read_to_string(&p) {
                    if let Some(f) = io::detect(&t) {
                        self.app.set_import_format(match f { io::Format::Swagger => 0, io::Format::Postman => 2, io::Format::Apifox => 3, io::Format::YApi => 4, io::Format::Curl => 5 });
                    }
                }
            }
        }
    }
    fn on_do_import(&mut self) { self.do_import(); }
    fn on_set_import_url(&mut self, v: SharedString) { self.app.set_import_url(v); }
    fn on_set_import_file(&mut self, v: SharedString) { self.app.set_import_file(v); }
    fn on_set_import_text(&mut self, v: SharedString) { self.app.set_import_text(v); }
    fn on_toggle_export_item(&mut self, i: i32) {
        if let Some(item) = self.export_list.row_data(i as usize) {
            self.export_list.set_row_data(i as usize, SelectItem { selected: !item.selected, ..item });
        }
        self.app.set_export_selected_count(self.selected_export_ids().len() as i32);
    }
    fn on_toggle_export_all(&mut self, v: bool) {
        for i in 0..self.export_list.row_count() {
            if let Some(item) = self.export_list.row_data(i) {
                self.export_list.set_row_data(i, SelectItem { selected: v, ..item });
            }
        }
        self.app.set_export_selected_count(if v { self.export_list.row_count() as i32 } else { 0 });
    }
    fn on_browse_export(&mut self) {
        if let Some(p) = rfd::FileDialog::new().add_filter("JSON", &["json"]).set_file_name("swagger.json").save_file() {
            self.app.set_export_file(p.display().to_string().into());
        }
    }
    fn on_do_export(&mut self) { self.do_export(); }
    fn on_move_to(&mut self, target: SharedString) {
        let target = target.to_string();
        let Some(id) = self.active.clone() else { return };
        if let Some(node) = remove_node(&mut self.project.root, &id) {
            let parent_id = if target.is_empty() { None } else { Some(target.clone()) };
            if let Some(children) = get_children_mut(&mut self.project.root, parent_id.as_deref()) {
                children.push(node);
            } else {
                self.project.root.push(node);
            }
            if !target.is_empty() { self.expanded.insert(target); }
            self.mark_dirty();
            self.save_if_dirty();
            self.refresh_tree();
        }
    }
    fn on_prompt_ok(&mut self, v: SharedString) { self.run_prompt(&v); }
    fn on_env_add(&mut self) {
        self.prompt = Some(PromptAction::NewEnv);
        self.app.set_prompt_title("新建环境".into());
        self.app.set_prompt_text("".into());
        self.app.set_show_prompt(true);
    }
    fn on_env_delete(&mut self) {
        if self.project.envs.len() <= 1 {
            self.app.set_env_status("至少保留一个环境".into());
            return;
        }
        let idx = self.project.active_env.min(self.project.envs.len() - 1);
        let name = self.project.envs.remove(idx).name;
        self.project.active_env = idx.min(self.project.envs.len() - 1);
        self.mark_dirty();
        self.app.set_env_status(format!("已删除环境「{}」", name).into());
        self.refresh_env();
    }
    fn on_env_rename(&mut self, _current: SharedString) {
        self.prompt = Some(PromptAction::RenameEnv(self.project.active_env));
        let name = self.project.envs.get(self.project.active_env).map(|e| e.name.clone()).unwrap_or_default();
        self.app.set_prompt_title("重命名环境".into());
        self.app.set_prompt_text(name.into());
        self.app.set_show_prompt(true);
    }
    fn on_env_var_enabled(&mut self, i: i32, v: bool) { let m = self.env_vars.clone(); if let Some(e) = self.project.envs.get_mut(self.project.active_env) { Self::kv_edit(&m, &mut e.vars, i, |k| k.enabled = v); } self.mark_dirty(); }
    fn on_env_var_name(&mut self, i: i32, v: SharedString) { let m = self.env_vars.clone(); let v = v.to_string(); if let Some(e) = self.project.envs.get_mut(self.project.active_env) { Self::kv_edit(&m, &mut e.vars, i, |k| k.key = v.clone()); } self.mark_dirty(); }
    fn on_env_var_value(&mut self, i: i32, v: SharedString) { let m = self.env_vars.clone(); let v = v.to_string(); if let Some(e) = self.project.envs.get_mut(self.project.active_env) { Self::kv_edit(&m, &mut e.vars, i, |k| k.value = v.clone()); } self.mark_dirty(); }
    fn on_env_var_remove(&mut self, i: i32) { if let Some(e) = self.project.envs.get_mut(self.project.active_env) { if (i as usize) < e.vars.len() { e.vars.remove(i as usize); } } self.mark_dirty(); self.refresh_env(); }
    fn on_env_var_add(&mut self) { if let Some(e) = self.project.envs.get_mut(self.project.active_env) { e.vars.push(Kv::default()); } self.mark_dirty(); self.refresh_env(); }
}
