# ApiRequest

轻量级原生桌面 API 调试工具，使用 Rust + Slint 构建（原生 GUI，无 WebView / Electron）。支持 HTTP、SSE、WebSocket、Socket.IO，以及环境变量、前置/后置脚本、多格式导入导出。

![主界面](docs/screenshot.png)

## 功能特性

### 请求调试

- **请求类型**：HTTP（GET / POST / PUT / DELETE / PATCH / HEAD / OPTIONS）、Event Stream Request（SSE）、WebSocket（`ws://` / `wss://`）、Socket.IO（支持 `url#/namespace` 指定命名空间）
- **请求配置**：名称、Method、URL、Params、Headers、Body、认证、备注
  - Body：`none`、`form-data`（支持文件字段）、`x-www-form-urlencoded`、`raw`（JSON / Text / XML / HTML / 自动）、`binary`
  - 认证：Basic Auth、Bearer Token、Apikey（可添加到 Header 或 Query）
- **响应查看**：状态码、耗时、大小、Body（JSON 自动格式化）、响应头（单条复制 / 复制全部）、Cookies 说明、保存响应
- **实时连接**：SSE 事件流展示（事件名 + 数据）、WebSocket 文本收发、Socket.IO 事件收发（可指定事件名）、停止连接与清空消息
- **变量渲染**：URL、Params、Headers、Body、认证等位置支持 `{{变量名}}`，输入 `{{` 时弹出变量补全候选

### 前置 / 后置脚本

- **双语言**：JavaScript（内置 QuickJS 引擎，无需安装 Node.js）或 Python（调用本机 `python` 命令）
- **前置脚本**：请求发送前执行，可读写 `env`，修改结果参与 URL / Header / Body 的变量渲染（对所有请求类型生效）
- **后置脚本**：HTTP 响应返回后执行，可读取 `response`（`status` / `headers` / `body`），对 `env` 的修改会写回请求绑定的环境
- **脚本日志**：`log()` / `console.log()` / `print()` 输出显示在响应区「脚本日志」页签，按前置脚本 / 后置脚本区分
- **超时保护**：单次脚本执行限时 15 秒

### 环境变量

- **多环境管理**：在顶部下拉框切换当前环境；右上角 `…` 打开环境管理（新建 / 重命名 / 删除环境，增删变量）
- **内置变量**：`{{$timestamp}}`、`{{$uuid}}`、`{{$datetime}}`、`{{$randomInt}}`
- **目录绑定环境**：右键目录选择「绑定环境」，该目录下接口优先使用最近祖先目录绑定的环境；未绑定时使用顶部当前环境
- **自动回写**：后置脚本对 `env` 的修改会更新或新增到对应环境，并随项目自动保存

### 项目与目录

- 树形目录 + 多标签页
- 搜索过滤（按名称、Method、URL）
- 右键菜单：新建 HTTP / SSE / WebSocket / Socket.IO、cURL 导入、新建目录、重命名、复制、移动到…、删除、绑定环境
- Ctrl / Shift 多选，支持批量移动、批量删除
- 目录全部展开 / 折叠；删除前确认
- 项目保存为单个 JSON 文件（默认 `project.apireq.json`），2 秒防抖自动保存，退出时保存；采用临时文件 + 原子重命名写入

### 导入导出

- **导入**：Swagger 2.0 / OpenAPI 3.x（JSON、YAML；支持选择文件、从 URL 下载、直接粘贴）、Postman（v2.0 / v2.1 / v1）、Apifox、YApi、cURL（支持一次粘贴多条命令）
- **自动识别**：粘贴内容时自动识别文档格式；可导入到当前项目或作为新项目
- **基础地址变量**：导入 OpenAPI / Apifox 时，若当前环境存在 `baseUrl` / `base_url` / `host` 变量，接口 URL 自动使用 `{{baseUrl}}` 等形式
- **导出**：勾选 HTTP 接口导出为 OpenAPI 3.0 (Swagger) JSON，可再次导入到 ApiPost / Apifox / Postman 等工具

### 桌面体验

- 原生窗口、应用图标、亮色主题，Windows 下不显示控制台窗口
- HTTP 请求与流式连接在后台线程执行，界面保持响应

## 脚本示例

JavaScript（默认）：

```js
// 前置脚本：生成请求 ID 并写入 env，发送前生效
env.requestId = 'req-' + Date.now();
log('生成请求 ID:', env.requestId);

// 后置脚本：解析响应并把结果写回环境
const data = JSON.parse(response.body);
env.lastUserId = String(data.data.id);
env.lastUserName = data.data.name;
log('状态码:', response.status, '用户:', data.data.name);
```

Python：

```python
# 前置脚本
env['token'] = 'abc123'
log('token =', env['token'])

# 后置脚本
env['savedStatus'] = str(response['status'])
log('状态码:', response['status'])
```

- JavaScript：`env` 为对象，`response` 为 `{ status, headers, body }`（`body` 为字符串）；另有 `console.log/info/warn/error/debug`
- Python：`env`、`response` 均为字典（`response` 含 `status` / `headers` / `body`），使用 `env[...]` 读写；`print()` 与 `log()` 等价
- 两个引擎均提供 `log(...)`，执行失败或超时会显示在脚本日志中

## 界面截图

后置脚本与脚本日志：

![后置脚本与脚本日志](docs/screenshot-scripts.png)

SSE 实时事件流：

![SSE 实时事件流](docs/screenshot-stream.png)

环境管理：

![环境管理](docs/screenshot-env.png)

## 构建

二进制名由 `Cargo.toml` 的 `[[bin]] name = "ApiRequest"` 定义：Windows 产物为 `ApiRequest.exe`，Linux / macOS 为 `ApiRequest`。

目前仅在 Windows x64（`x86_64-pc-windows-gnu` 工具链）上实际编译验证，需要 MSYS2 MinGW 的 `dlltool`、`windres` 在 PATH 中：

```bash
export PATH="/c/msys64/mingw64/bin:$HOME/.cargo/bin:$PATH"
cargo build --release
```

产物：`target/release/ApiRequest.exe`（已嵌入应用图标）。

其他操作系统与架构（Windows MSVC、Linux x64/ARM64、macOS Intel/Apple Silicon）的构建及交叉编译说明见 [docs/BUILDING.md](docs/BUILDING.md)。

运行测试：

```bash
cargo test
```

> JavaScript 脚本由内置 QuickJS 引擎执行，无需额外依赖；Python 脚本需要系统中可通过 `python` 命令调用 Python 3。

## 运行

Windows：

```bash
ApiRequest.exe --project path/to/project.apireq.json
```

Linux / macOS：

```bash
./ApiRequest --project path/to/project.apireq.json
```

也可通过环境变量 `API_REQUEST_PROJECT` 指定项目文件；都未指定时使用当前目录下的 `project.apireq.json`（不存在则新建）。接口、目录、环境、脚本均保存在该 JSON 文件中。

## 目录结构

- `ui/` — Slint 界面（`app.slint` 主窗口、`widgets.slint` 组件库、`theme.slint` 主题、`icons/` 图标）
- `src/model.rs` — 项目 / 节点 / 请求 / 环境 / 脚本数据模型
- `src/store.rs` — 项目 JSON 读写（临时文件 + 原子重命名）
- `src/vars.rs` — 环境变量与内置变量渲染
- `src/script.rs` — 前置 / 后置脚本执行（QuickJS 与外部 Python）
- `src/net/` — 请求构建与变量渲染（`mod.rs`）、HTTP（`http.rs`）、SSE（`sse.rs`）、WebSocket（`ws.rs`）、Socket.IO（`sio.rs`）
- `src/io/` — 导入（OpenAPI / Postman / Apifox / YApi / cURL）与 OpenAPI 3.0 导出（`export.rs`）
- `src/app.rs` — Slint 界面与模型的桥接、事件泵、后台请求与脚本线程
- `assets/` — 应用图标源文件
- `docs/` — README 截图与跨平台构建文档（`BUILDING.md`）

## 许可证

GPL-3.0（见 `Cargo.toml`）。

仓库地址：<https://github.com/relaxyabc/ApiRequest>
