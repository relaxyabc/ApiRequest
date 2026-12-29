# 构建与跨平台说明

二进制由 `Cargo.toml` 中的 `[[bin]] name = "ApiRequest"` 定义：

- Windows：`ApiRequest.exe`
- Linux / macOS：`ApiRequest`

## 当前构建状态

目前仅在以下环境实际编译并验证过，其他平台与架构尚未构建验证：

| 平台 | Rust 目标三元组 | 状态 |
| --- | --- | --- |
| Windows x64（GNU 工具链） | `x86_64-pc-windows-gnu` | 已验证，产物 `target/release/ApiRequest.exe` |
| Windows x64（MSVC 工具链） | `x86_64-pc-windows-msvc` | 未验证，预计可直接构建 |
| Windows ARM64 | `aarch64-pc-windows-msvc` | 未验证 |
| Linux x64 | `x86_64-unknown-linux-gnu` | 未验证 |
| Linux ARM64 | `aarch64-unknown-linux-gnu` | 未验证 |
| macOS Intel | `x86_64-apple-darwin` | 未验证 |
| macOS Apple Silicon | `aarch64-apple-darwin` | 未验证 |

## 通用要求

- Rust 稳定版工具链（`rustup` 安装）
- 平台对应的 C 链接器与系统图形库（Slint 默认使用 winit + OpenGL/软件渲染）
- 网络与 TLS 依赖使用 `rustls`，不需要系统 OpenSSL
- 界面、图标在编译期嵌入可执行文件，运行时不需要附带资源文件
- 前置/后置脚本：JavaScript 使用内置 QuickJS，无额外依赖；Python 脚本通过外部 `python` 命令执行，需要 PATH 中存在可调用的 Python 3（Windows 安装 Python 时勾选 Add to PATH；Linux/macOS 若只有 `python3`，可安装 `python-is-python3` 或创建 `python -> python3` 软链接）

## Windows

### MSVC 工具链（推荐用于 Windows 原生发布）

1. 安装 Visual Studio Build Tools，勾选“使用 C++ 的桌面开发”
2. 安装 Rust MSVC 工具链（`rustup default stable-msvc` 或 `rustup target add x86_64-pc-windows-msvc`）
3. 构建：

```powershell
cargo build --release
```

产物：`target\release\ApiRequest.exe`。

### GNU 工具链（当前已验证的方式）

需要 MSYS2 MinGW64 提供 `gcc`、`dlltool`，以及用于嵌入 exe 图标的 `windres`：

```bash
rustup target add x86_64-pc-windows-gnu
export PATH="/c/msys64/mingw64/bin:$HOME/.cargo/bin:$PATH"
cargo build --release --target x86_64-pc-windows-gnu
```

如果默认工具链就是 `x86_64-pc-windows-gnu`，可直接执行 `cargo build --release`，产物位于 `target/release/ApiRequest.exe`；指定 `--target` 时位于 `target/x86_64-pc-windows-gnu/release/ApiRequest.exe`。

`build.rs` 仅在 Windows 目标上调用 `windres` 嵌入 `ui/icons/app.ico`；若 PATH 中没有 `windres`，会输出警告并跳过图标嵌入，不影响编译。

### 从 Linux 交叉编译 Windows 版本

- GNU 目标：安装 `mingw-w64`（例如 Debian/Ubuntu 的 `gcc-mingw-w64-x86-64`），添加目标 `rustup target add x86_64-pc-windows-gnu`，并在 `.cargo/config.toml` 中配置链接器：

```toml
[target.x86_64-pc-windows-gnu]
linker = "x86_64-w64-mingw32-gcc"
ar = "x86_64-w64-mingw32-ar"
```

  如果 Linux 上的 `windres` 命令名为 `x86_64-w64-mingw32-windres`，可为它创建名为 `windres` 的软链接（或直接忽略，仅不嵌入 exe 图标）。构建：

```bash
cargo build --release --target x86_64-pc-windows-gnu
```

- MSVC 目标：可在任意平台安装 `cargo-xwin` 后构建：

```bash
cargo install cargo-xwin
rustup target add x86_64-pc-windows-msvc
cargo xwin build --release --target x86_64-pc-windows-msvc
```

## Linux

以下以 Debian/Ubuntu 为例，其他发行版请安装对应的开发包：

```bash
sudo apt-get update
sudo apt-get install -y \
  build-essential pkg-config \
  libx11-dev libxcb1-dev libxkbcommon-dev libxkbcommon-x11-dev \
  libwayland-dev libegl1-mesa-dev libgl1-mesa-dev \
  xdg-desktop-portal xdg-desktop-portal-gtk \
  python3 python-is-python3
```

构建：

```bash
cargo build --release
```

产物：`target/release/ApiRequest`。

运行要求：

- 需要 X11 或 Wayland 桌面会话；默认使用 OpenGL 渲染（femtovg），也内置软件渲染器
- 文件选择对话框由 `rfd` 通过 `xdg-desktop-portal`（D-Bus）提供，请确保桌面环境已安装并运行 portal 服务
- Python 脚本依赖 PATH 中的 `python` 命令

### Linux ARM64 交叉编译

- 使用 `cargo-zigbuild`（需要 Zig）：

```bash
cargo install cargo-zigbuild
rustup target add aarch64-unknown-linux-gnu
cargo zigbuild --release --target aarch64-unknown-linux-gnu
```

- 或使用 `cross`（基于 Docker）：

```bash
cargo install cross
rustup target add aarch64-unknown-linux-gnu
cross build --release --target aarch64-unknown-linux-gnu
```

交叉编译产物仍需在目标架构的 Linux 桌面上具备上述 X11/Wayland/OpenGL 与 portal 运行环境。若目标设备运行的是较老发行版，可考虑用 `cargo-zigbuild` 指定 glibc 版本（例如 `--target aarch64-unknown-linux-gnu.2.28`）。

## macOS

需要在 macOS 主机上构建（Apple 平台不支持从 Linux/Windows 交叉编译）：

```bash
xcode-select --install
rustup target add x86_64-apple-darwin aarch64-apple-darwin
cargo build --release
```

产物：`target/release/ApiRequest`。默认构建当前主机架构；在 Apple Silicon 上得到 arm64 版本，在 Intel Mac 上得到 x86_64 版本。

生成通用二进制（同时支持 Intel 与 Apple Silicon）：

```bash
cargo build --release --target x86_64-apple-darwin
cargo build --release --target aarch64-apple-darwin
lipo -create -output ApiRequest \
  target/x86_64-apple-darwin/release/ApiRequest \
  target/aarch64-apple-darwin/release/ApiRequest
```

说明：

- `build.rs` 在非 Windows 目标上跳过 exe 图标嵌入，窗口图标仍来自 `ui/icons/app-icon.png`
- 文件对话框使用 macOS 原生对话框；Python 脚本同样要求 PATH 中存在 `python`
- 对外分发时需要自行进行 `codesign` 签名与 `notarytool` 公证

## 其他目标与排查

- 指定任意目标架构：`rustup target add <triple>` 后执行 `cargo build --release --target <triple>`，产物为 `target/<triple>/release/ApiRequest`（Windows 为 `ApiRequest.exe`）
- 当前依赖中 `rustls`、`rquickjs` 等为纯 Rust/自带 C 源码，基本支持交叉编译；但 Slint 的窗口后端与 `rfd` 依赖目标平台的图形/桌面库，通常需要目标平台的 sysroot、链接器或运行时环境
- 运行测试：`cargo test`（涉及 Python 脚本的测试需要 PATH 中存在 `python`）
- 如果 Windows 下 `windres` 不可用：属非致命警告，仅缺少可执行文件图标
- 如果 Linux 下找不到显示/GL 库：确认已安装对应开发包，并在目标桌面会话中运行，而不是纯 SSH 无显示环境
