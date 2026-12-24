# api-request

轻量级桌面 API 调试工具（Rust + Slint，原生 GUI，无 WebView / Electron）。

![screenshot](docs/screenshot.png)

## 功能

- **请求类型**：HTTP、Event Stream Request (SSE)、WebSocket、Socket.IO，以及 cURL 导入
- **请求编辑**：Method / URL / Params / Headers / Body（none、form-data、x-www-form-urlencoded、raw、binary）/ 认证（Basic、Bearer、API Key）/ 备注
- **响应查看**：状态码、耗时、大小、Body（JSON 自动格式化）、响应头、保存响应
- **实时连接**：SSE 事件流、WebSocket 收发消息、Socket.IO 事件收发
- **环境变量**：多环境切换，`{{变量名}}` 替换，内置 `$timestamp` `$uuid` `$datetime` `$randomInt`
- **导入**：Swagger / OpenAPI（文件或 URL）、Postman、Apifox、YApi、cURL
- **导出**：Swagger / OpenAPI 3.0（可勾选导出的接口）
- **项目管理**：树形目录、多标签页、搜索过滤、右键菜单（重命名 / 复制 / 移动 / 删除）
- 项目自动保存为单个 JSON 文件（默认 `project.apireq.json`，2 秒防抖 + 退出时保存）

## 构建

需要 Rust 稳定版工具链（GNU 或 MSVC 均可）。当前环境使用 `x86_64-pc-windows-gnu`，依赖 MSYS2 MinGW 的 `dlltool`：

```bash
export PATH="/c/msys64/mingw64/bin:$HOME/.cargo/bin:$PATH"
cargo build --release
```

产物：`target/release/api-request.exe`（约 24 MB）。

## 运行

```bash
api-request.exe --project path/to/project.apireq.json
```

也可通过环境变量 `API_REQUEST_PROJECT` 指定项目文件；不指定时使用当前目录下的 `project.apireq.json`（不存在则新建）。

## 目录结构

- `ui/` — Slint 界面（`app.slint` 主窗口、`widgets.slint` 组件库、`theme.slint` 主题、`icons/` 图标）
- `src/model.rs` — 项目 / 节点 / 请求 / 环境数据模型
- `src/store.rs` — 项目 JSON 读写（原子写入）
- `src/vars.rs` — 变量渲染
- `src/net/` — HTTP、SSE、WebSocket、Socket.IO 客户端
- `src/io/` — Swagger / Postman / Apifox / YApi / cURL 导入，Swagger 导出
- `src/app.rs` — Slint 界面与模型的桥接、事件泵、后台请求线程
