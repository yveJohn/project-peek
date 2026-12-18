# Project Peek 0.1.0 预览验收记录

2026-12-18 的 Mac 本地测试已完成。Windows 11 x64 尚未实机运行。双平台 A01–A13 全部通过前，保留预览版标记。

## 本次环境与产物

- Apple Silicon，macOS 26.5，APFS。三项 arm64 程序的最低部署版本为 macOS 14.0。未在 macOS 14 真机复测。下表中的耗时仅代表本次测试环境。
- Rust / Cargo 1.100.1，Xcode 26.6，GPUI 0.3.0，GPUI Kit 1.0.0，GPUI Component 1.0.0，tray-icon 0.28.0，rmcp 3.16.0。依赖锁定在 [Cargo.lock](../Cargo.lock)。
- 测试工具为 Python 3.9.6、Node.js 24.14.1、npm 11.11.0、Codex CLI 0.164.0、Claude Code 2.1.170。AI 客户端使用独立临时配置。Claude 的 Messages 接口由本机固定响应驱动，未调用在线模型或使用日常账号。
- 本次完整运行了 `scripts/verify-macos.sh --package --clients --previous-bin <先前构建的二进制目录>`。格式检查、Clippy 和 18 项 Rust 测试通过，包含默认跳过的大样本测试。另行实测 `python3 scripts/ui_stress.py --browser`。脚本按次保存日志到 `target/acceptance-macos/`，原生窗口截图在 `target/ui-check/`。
- 中文版构建产物为 `dist/项目一览.app`、`dist/Project-Peek-0.1.0-macOS-arm64.dmg` 和同名 `.sha256`。每次构建后使用配套的校验文件验证镜像。
- 镜像已校验、只读挂载并卸载。三项程序逐一与应用目录比对一致，临时签名通过严格验证。未使用开发者证书签名、未公证、未对外发布。

### Mac 中文版安装与接入复测

- 从镜像安装到 `/Applications/项目一览.app`。Finder 显示名、运行中的应用名和窗口标题均为“项目一览”。桌面和后台进程均来自安装目录。
- 使用隔离数据目录实测从旧英文包升级和安装位置的两次冷启动。项目、备注、启动方案和 MCP 接入均保留。另复测了 Rust 测试、原生桌面操作及 Mac 和 Windows 目标的 Clippy。
- 原有 Codex 接入仅更新 `command`。新 Codex 会话从安装目录启动适配器，在原项目库核对项目、方案和运行状态。登记及越权拒绝测试使用临时库，原库没有新增项目、扫描目录或授权。

## Mac 功能验收

| 编号 | 结果 | 证据及范围 |
| --- | --- | --- |
| A01 扫描 | 通过 | 500 个项目、5 万个文件，首扫 0.182 秒，复扫 0.183 秒。计时含本机通信、入库和快照读取，不含造样。重叠根去重，验证了无权限目录、依赖目录和未执行脚本。 |
| A02 找回 | 通过 | GPUI 输入“小说”至两帧完成分别为 25.6 和 26.4 毫秒，验证只剩一个操作入口。重启后核对备注、收藏、自定义封面文件及启动方案。 |
| A03 双服务 | 通过 | 真实 Node 服务先返回 503，健康检查成功后才启动网页。独立 Chrome 实测只收到一次 HTML 文档请求，关窗、重开和强制退出桌面均未重复打开。停止后两个端口都已释放。 |
| A04 三端并发 | 通过 | 原生桌面、Codex app-server、Claude Code 同时请求启动，只有一次进程启动记录，一个运行 ID 和一个就绪地址。另用两个独立 stdio 客户端核对复用标志。 |
| A05 AI 登记 | 通过 | 登记后卡片自动出现。首次启动返回审批要求，经桌面确认后可启动，断开客户端后仍可访问和停止。 |
| A06 目录与审批 | 通过 | 越界路径、链接、无效工作目录与额外命令字段被拒绝。更改直接脚本、锁文件或配置后旧指纹失效，未提前运行。包括带空格的脚本路径。 |
| A07 异常 | 通过 | 端口冲突跳到对应服务及端口输入框，未误杀占用进程。覆盖缺失运行时、超时回滚、取消、反序停止和单次审批。 |
| A08 身份与恢复 | 通过 | 中文及空格路径、Mac 进程组、桌面断线重连均已实测。后台异常退出后，存活且可核验的监听者标为外部，拒绝托管停止。用真实新监听者和临时库模拟 PID 复用，创建时间不符时未向该端口发送探测。 |
| A09 权限 | 通过 | 默认关闭、独立日志授权、撤销和旧连接后续调用拒绝均已验证。已知测试值与认证头未出现在受测输出中，日志按服务隔离且单次最多 200 行。 |
| A10 交互 | 部分验证 | Retina 下检查 1210×802 与 880×580 逻辑窗口、卡片、列表、键盘焦点、快捷键和日志。原生驱动输入中文，GPUI 测试通过输入处理器模拟组词与提交，并核对测试剪贴板。系统中文输入法候选窗与跨应用粘贴仍需人工复核。 |
| A11 菜单栏 | 通过 | 使用 AppKit 事件命中真实菜单栏按钮 10 次，状态项窗口编号不变，每次恢复一个主窗口，服务不中断。另从第二实例恢复 10 次，搜索条件保留。 |
| A12 进程隔离 | 通过 | 每 25 毫秒注入 50 行日志，验证滚动暂停、搜索与跟随。强制结束桌面后 MCP 仍返回原运行 ID，重开后状态一致。另验证桌面在后台丢失时自动重连并恢复订阅。 |
| A13 安装与升级 | 部分验证 | 从挂载的 DMG 在临时中文路径冷启动，限制 PATH、第二实例聚焦、使用较早的 0.1.0 构建做同版本覆盖，原索引、方案和 MCP 路径可用。干净主机及真实跨版本升级未验收。 |

**只读试用**在临时项目库中导入一个已有的 Vue、TypeScript 和 Vite 项目，识别到 `npm run dev` 对应的 `vite` 脚本。在精简 PATH 下未发现已知依赖缺口。前后核对清单摘要和 Git 状态，没有审批、安装依赖或执行原项目。可用 `python3 scripts/inspect_project.py <项目目录>` 对自己的项目复测。输出会包含项目名称和启动命令，分享前请先脱敏。

**补充回归**覆盖仅登记单个文件夹、离线改名、重新定位、保留人工信息、拒绝合并有独立数据的重复项、运行期间改名或删除脚本后继续查看与停止原实例。单独登记不会把目录扩展为扫描根。开发版和打包版各自补跑了双服务停止测试。有停止命令时，命令及服务退出记录均为 web → api。无停止命令时，Mac 进程组同样反序退出并释放两个端口。

## Windows 11 x64 验收步骤

Mac 上已做 Windows GNU 目标的全工作区 Clippy 检查，并使用 LLVM MinGW 交叉编译后台及 MCP 的 x64 PE。PowerShell 语法、版本读取、非 Windows 拒绝逻辑、资源文件和 NSIS 脚本已分别检查。NSIS 检查使用临时样本。GPUI 桌面仍需原生 Windows SDK 编译 Direct3D 着色器，尚无可分发的 Windows 桌面包。

1. 按 [README](../README.md) 准备 MSVC、Windows SDK、Rust、Python、Node 和 NSIS。用普通用户登录图形桌面，执行 `.\scripts\verify-windows.ps1 -Package -Clients -Browser`。完整运行会打开一个本机测试标签页。缺少客户端时可单独验证其他项，A04 仍待补测。
2. 保存 `target\acceptance-windows\` 中的记录。分别记下 Windows 构建号、CPU、内存、磁盘、GPU、驱动、缩放、输入法、CLI 版本以及安装包 SHA-256。检查本次对照表 A01–A09 与 A12 的实际结果，不能以 Mac 数字替代。
3. A01 权限样本仅在全新临时子目录上用 [icacls](https://learn.microsoft.com/en-us/windows-server/administration/windows-commands/icacls) 限制列目录，并在清理前恢复。A06 另用目录联接验证越界。A08 需确认 `.cmd`、中文路径、父子进程与 Job Object 退出行为。强制结束 Windows 后台后应释放受管端口。检查无停止命令时输出的 `Windows native exit markers`。若缺少标记，需区分控制台退出与超时后的 Job 清理，单凭端口释放不能判定收到了退出信号。可对照 [Node 信号事件](https://nodejs.org/api/process.html#signal-events)、[AttachConsole](https://learn.microsoft.com/en-us/windows/console/attachconsole) 和 [GenerateConsoleCtrlEvent](https://learn.microsoft.com/en-us/windows/console/generateconsolectrlevent)。
4. A10 在 100%、150%、200% 缩放下各自打开卡片和列表，缩小再放大窗口，检查文字、操作区及首个可见项目。以 Ctrl+K 聚焦搜索，组词时按回车和快捷键，确认不会启动项目。滚动、暂停、选择并复制日志到文本编辑器。Mac 补测时换用 ⌘K 和系统中文输入法。
5. A11 启动一个受控项目，用系统关闭按钮关窗，再用通知区域图标恢复，重复 10 次。每次检查图标、窗口数量和原运行 ID。分别验证重复打开安装程序所创建的快捷方式、退出时取消、保留后台以及停止后退出。
6. A13 使用 ZIP 做程序级测试后，还需在无 Rust 和 Node.js 的干净系统实装。启动安装程序前记录旧版本，验证“开始”菜单入口、默认关闭 MCP、无图形初始化错误、升级后索引和接入保留。最后在测试机验证卸载保留用户数据。

### 干净系统与跨版本复测

可单独复制 [verify_install.py](../scripts/verify_install.py) 和 [e2e.py](../scripts/e2e.py) 到装有 Python 3.9+ 的测试机。下列检查使用真实安装路径、临时索引和临时授权，只登记测试项目，不启动它，也不写入原应用目录。

```powershell
python scripts/verify_install.py --installed-bin "$env:LOCALAPPDATA\Programs\Project Peek" --require-clean --wait-for-upgrade
```

```sh
python3 scripts/verify_install.py --installed-bin "/Applications/项目一览.app/Contents/MacOS" --require-clean --wait-for-upgrade
```

先安装旧版。脚本暂停后，使用安装包在同一路径升级，再按回车继续。只有检测到更高版本并核对原 ID、备注、收藏、启动方案与 MCP 接入后才会通过。仅验证当前版本冷启动与重开时去掉 `--wait-for-upgrade`。脚本检测到本机 Node.js 时会拒绝干净主机验收，不能用手工裁剪 PATH 代替新系统。安装包、实际版本和人工界面结果应随记录保存。
