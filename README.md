# 项目一览 · Project Peek

一个用 Rust 和 GPUI 编写的本地开发项目管理器。按用途找回项目，查看启动命令，等服务就绪后打开网页。桌面、Codex 和 Claude Code 共用同一个后台，同一项目的同一方案只需启动一次。

[快速体验](#快速体验) · [管理项目](#管理项目) · [接入 MCP](#接入-mcp) · [构建与测试](#构建与测试) · [验收记录](docs/acceptance.md)

![项目一览的卡片视图，展示示例项目、技术栈、运行状态和访问入口](docs/images/project-library.png)

*演示模式的原生窗口截图。项目名称、描述和运行状态均为模拟数据。*

## 快速体验

**0.1.0 预览版**提供源码和本地打包脚本。Apple Silicon Mac 已实测，Windows 11 x64 的桌面构建和安装仍待真机验收。仓库不包含预编译安装包。

在 macOS 14 或更高版本的 Apple Silicon Mac 上，准备好 Xcode、Metal 工具链和 Rust stable（1.95 或更高版本），运行以下命令。

```sh
git clone https://github.com/yveJohn/project-peek.git
cd project-peek
export MACOSX_DEPLOYMENT_TARGET=14.0
cargo build --locked --workspace
PROJECT_PEEK_HOME="$(mktemp -d)" target/debug/project-peek-desktop --demo
```

演示模式提供 500 个模拟项目，使用临时目录，不扫描磁盘或启动项目。按 ⌘K 搜索“小说”，试试卡片与列表切换。准备好后退出演示，运行 `target/debug/project-peek-desktop` 打开自己的项目库。

如需安装到“应用程序”，运行 `./scripts/package-macos.sh`，打开 `dist` 下的 DMG，把“项目一览”拖入“应用程序”。本地构建使用临时签名，未经 Apple 公证。

## 管理项目

1. **添加项目。** 首次使用时项目库为空，MCP 关闭。点“添加项目”登记一个文件夹，或在“扫描目录”中选择开发目录。扫描读取清单和 README 等元数据，不安装依赖或执行项目脚本。
2. **找回项目。** 用 ⌘K 或 Ctrl+K 搜索名称、用途、路径、标签或技术栈。可添加备注、收藏或上传 PNG、JPEG、WebP 封面。归档和移出列表都会保留源码。
3. **启动并访问。** 首次运行先核对工作目录、命令、脚本和服务依赖。可以仅运行一次，也可以信任方案。服务就绪后会打开浏览器。端口已被占用时，不会终止占用端口的其他进程。
4. **查看与停止。** 在详情中切换服务、搜索日志或停止运行。关闭窗口后可用菜单栏或通知区域图标恢复。退出时可选择是否保留托管服务。

支持识别 Node.js、Go、Rust、Python、PHP、Compose 和 Git 项目。能确定入口时会给出候选启动方案。缺少运行时可到“设置 → 运行环境”检查，入口不明确时可在“启动方案”中自行配置。移动项目后，使用“重新定位”保留项目 ID、封面和备注，再重新审批。

### 多服务启动

在“启动方案 → 编辑配置 → 完整配置”里可粘贴[双服务方案](docs/example-profiles.json)。示例要求项目内有 `backend` 和 `frontend`。后端运行 `go run ./cmd/api`，等本机 8080 的 `/health` 返回 200 后启动 `pnpm run dev`。前端端口取自受管进程的实际监听结果。保存完整配置会替换本项目的方案列表，已有方案应合并保留。

- `cwd` 相对项目根目录。程序与参数分开填写，`args` 每个元素对应一个参数。`macos`、`windows` 和可选的 `stop` 都采用 `{"program":"程序","args":[]}` 的结构。Compose 项目请用前台命令，并按需配置显式停止命令。
- `depends_on` 使用同方案服务名。无依赖的服务可以并行启动。HTTP 就绪需要本机路径，可指定端口、状态码和 `https`。配置端口只决定探测目标，服务自身的监听参数也需同步修改。纯后台任务可用 `{"type":"alive"}` 并省略方案的 `entry`。默认超时 60 秒。
- 环境变量只接受引用，例如 `"env":{"API_TOKEN":"env:LOCAL_API_TOKEN","DB_PASS":"keychain:dev-db"}`。前者读取后台启动时可见的环境，后者读取系统凭据存储中服务为 `Project Peek`、账号为 `dev-db` 的条目。请勿把密钥写入命令行、说明或备注。

## 接入 MCP

如果只想让 AI 在开发完成后把新项目加入项目库，给它**查看和登记**权限即可。启停服务、读取日志可以分别授权。

1. 从固定安装位置打开应用，进入“设置 → 本地 MCP 服务”并开启开关。
2. 为每个客户端创建独立接入，选择允许访问的目录，按需勾选“登记项目”“启动和停止”“读取日志”，再点“创建接入”。
3. 点“测试连接”。使用“复制 Codex 配置”将 TOML 合并到 `~/.codex/config.toml`，或使用“复制 Claude Code 配置”将 JSON 合并到对应的 MCP 配置中。保留其他接入，重新连接客户端。
4. 在授权目录内打开一个项目，在客户端试试下面的请求。

> 请用 project-peek 按当前项目的绝对路径查询。如果还没登记，就用一句中文说明用途并登记。返回项目名、启动方案和缺失的依赖，不启动任何服务。

在 Mac 上，安装后的适配器位于 `/Applications/项目一览.app/Contents/MacOS/project-peek-mcp`。从开发版迁移时，更新 `[mcp_servers.project-peek]` 的 `command`，保留原有 `args` 和工具权限。这样清理 `dist` 后仍能连接。接入 ID 和本机凭据分开保存，请勿提交个人客户端配置。

| 工具 | 行为 |
| --- | --- |
| `list_projects` | 按查询和游标列出授权内项目，每页最多 50 个 |
| `register_project` | 按真实路径登记已有目录。可提交用途供用户确认，不创建代码或添加扫描根 |
| `get_project` | 查看方案、服务顺序、依赖缺口与审批状态 |
| `start_project` | 只接受项目 ID 和已批准的方案名，返回运行 ID、操作 ID 和当前状态 |
| `get_status` | 按项目 ID 查询，可指定运行 ID。返回状态及经核验的地址 |
| `get_logs` | 需额外授权，默认最近 50 行，每次最多 200 行 |
| `stop_project` | 按运行 ID 停止托管服务，可重复调用。重启时先停止再启动 |

遇到 `APPROVAL_REQUIRED` 先在桌面确认。AI 无法通过这些工具批准方案、修改命令、指定可执行文件或注入环境变量。MCP 只返回就绪地址。断开客户端、撤销接入或关闭 MCP 不会自动结束已有运行。设置中可查看最近操作并单独撤销接入。扫描目录与 MCP 授权各自独立。

## 本机数据与权限

| 平台 | 默认数据目录 | 本机通信 |
| --- | --- | --- |
| macOS | `~/Library/Application Support/app.ProjectPeek.Project-Peek/` | Unix socket |
| Windows | `%LOCALAPPDATA%\ProjectPeek\Project Peek\data\` | 当前用户的命名管道 |

仅后台写入 `peek.sqlite3`，项目索引、方案和审批都留在本机。封面和日志单独存放，每个项目的每项服务约 10 MiB 轮转。桌面最多显示最近 1000 行。不要分享数据目录、`desktop.key` 或 `access/`。本工具无需云账号或模型密钥，不开放 TCP 管理端口。项目本身的对外监听地址由其程序决定。

信任启动方案就允许项目代码以当前用户身份执行。审批会核对目录和文件身份、命令、关联清单、锁文件及能识别的直接脚本。动态生成的命令、间接依赖及其他源码变更无法全部静态覆盖。日志会隐藏已知密钥值与认证头，复制前仍需复核。README 和日志属于不可信项目内容。接入权限无法约束客户端自有的终端权限。

## 构建与测试

工作区使用 Rust 2024 和已提交的 `Cargo.lock`。普通桌面构建无需 Node.js。请构建整个工作区，桌面和 MCP 适配器都需要同目录下的 `project-peek-daemon`。

```sh
cargo fmt --all -- --check
cargo clippy --locked --workspace --all-targets --features project-peek-desktop/ui-driver -- -D warnings
cargo test --locked --workspace -- --include-ignored
```

最后一条命令包含大样本扫描测试。下面的端到端脚本还需要图形登录会话、Python 3.9+、Node.js 和 npm。加上客户端测试选项时，需要 Codex CLI 和 Claude Code。

### macOS

按[快速体验](#快速体验)配置开发环境。在仓库根目录运行 `./scripts/verify-macos.sh --package --clients`，脚本会构建并只读挂载 DMG，在临时目录验证覆盖安装和客户端接入。可加 `--browser` 实测打开本机测试页，或加 `--previous-bin "/path/Old.app/Contents/MacOS"` 指定另存的旧版程序目录。升级日常使用的应用前，请先停止托管服务、退出应用并断开 MCP 客户端。

### Windows 11 · x64

在 Windows x64 图形桌面安装 Rust stable MSVC、Visual Studio C++ 桌面工具、带 `fxc.exe` 和 `rc.exe` 的 Windows SDK。生成安装程序还需 NSIS 3.10+。从仓库根目录运行 PowerShell。

```powershell
.\scripts\package-windows.ps1
.\scripts\verify-windows.ps1 -Package -Clients
```

构建脚本输出 ZIP 和当前用户安装程序到 `dist`，默认安装目录为 `%LOCALAPPDATA%\Programs\Project Peek`。仅需便携版时加 `-PortableOnly`。验收脚本可加 `-Browser` 和 `-PreviousBin 'D:\previous\Project Peek'`。工具链未自动识别时可指定 `GPUI_FXC_PATH` 和 `PROJECT_PEEK_RC`。安装与卸载保留本机项目库。

## 源码结构

- [desktop](crates/desktop/src) 使用 GPUI、GPUI Component 和系统托盘。测试驱动只在构建时显式启用。
- [core](crates/core/src) 实现发现规则、工作区分组、方案校验、审批指纹与日志脱敏。
- [daemon](crates/daemon/src) 负责数据库、目录监听、调度、进程归属核验与恢复。
- [protocol](crates/protocol/src) 定义版本握手、请求、状态、事件序号及本机通信。
- [mcp](crates/mcp/src) 提供基于 rmcp 的 stdio 适配器。协议独占 stdout，诊断输出到 stderr。

## 开源许可证

项目一览采用 [MIT 许可证](LICENSE)。第三方依赖遵循各自的许可证。
