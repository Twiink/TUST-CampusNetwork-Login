# NetMate

[![CI](https://github.com/Twiink/TUST-CampusNetwork-Login/actions/workflows/ci.yml/badge.svg)](https://github.com/Twiink/TUST-CampusNetwork-Login/actions/workflows/ci.yml)
[![Release](https://img.shields.io/github/v/release/Twiink/TUST-CampusNetwork-Login?display_name=tag)](https://github.com/Twiink/TUST-CampusNetwork-Login/releases/latest)

NetMate 是 TUST 校园网自动认证与 WiFi 连接管理器。2.0 使用系统原生界面和独立后台，默认构建不包含 Electron、React Native、Hermes 或 JavaScript 运行时。

界面沿用原来的侧栏/底部导航、卡片和白天/黑夜主题；Windows、macOS、Linux 共享同一套 Rust 认证核心，Android 使用 Kotlin 原生实现。构建、原生 UI 自动化和性能验收在 [GitHub Actions](https://github.com/Twiink/TUST-CampusNetwork-Login/actions) 执行。

## 平台

| 平台                               | 界面                            | 后台                                           |
| ---------------------------------- | ------------------------------- | ---------------------------------------------- |
| Windows 10 (19041+) / 11 x64/ARM64 | Win32 原生控件                  | Rust、WLAN 事件、系统托盘                      |
| macOS 12+ ARM64 / Intel            | Swift AppKit                    | Rust、CoreWLAN 菜单栏宿主                      |
| Linux x64/ARM64 (GTK4 >= 4.10)     | GTK4，默认 Cairo 渲染           | Rust、NetworkManager D-Bus、StatusNotifierItem |
| Android 17 / API 37                | Kotlin、XML Views、RecyclerView | 独立 `:network` 服务、Binder/AIDL              |

桌面端关闭窗口只退出界面进程；后台继续认证、心跳和恢复，自启也直接启动后台。完整退出通过托盘、菜单栏或界面执行。Android 界面退到后台时解除订阅并释放页面数据，`:network` 服务继续运行；系统可能保留界面缓存进程，资源测量会计入该进程。

## 功能

- 多账号顺序认证，支持校园网、中国移动、中国联通和中国电信。
- WiFi 规则按优先级排序，支持 SSID、安全类型和 BSSID 匹配，也支持附近 WiFi 扫描和手动连接。
- 启动自动连接与运行时自动恢复是两个独立开关；主动注销会暂停自动认证，手动登录会恢复。
- 认证成功后继续探测互联网；认证成功但外网不可达时会明确报告，而不是误判为在线。
- 心跳默认 30 秒，可配置失败阈值、重连次数和冷却时间。
- 日志支持分类/级别/关键词/时间筛选、稳定游标分页和文件导出，密码字段会脱敏。
- 桌面 CLI 提供 AI 可发现的 JSON 命令说明，可管理配置、日志、状态、后台和签名更新；密码只在本机终端无回显录入。
- 系统通知、开机自启、托盘/菜单栏、日志清理和签名更新。

## 下载与安装

正式安装包发布在 [GitHub Releases](https://github.com/Twiink/TUST-CampusNetwork-Login/releases/latest)。2.1.5 提供各平台产物及 `SHA256SUMS` 校验文件：

| 平台              | 安装包                                                                       |
| ----------------- | ---------------------------------------------------------------------------- |
| Windows x64/ARM64 | `NetMate-2.1.5-windows-x64.exe`、`NetMate-2.1.5-windows-arm64.exe`           |
| macOS ARM64       | `NetMate-2.1.5-macos-arm64.dmg`、`NetMate-2.1.5-macos-arm64.zip`             |
| Linux x64/ARM64   | `NetMate-2.1.5-linux-{x64,arm64}.deb`、`NetMate-2.1.5-linux-{x64,arm64}.rpm` |
| Android           | `NetMate-2.1.5-android.apk`                                                  |

安装前建议对照 `SHA256SUMS` 校验下载文件。macOS 为 ad-hoc 签名且未公证，Windows 未作 Authenticode 签名，首次运行可能遇到系统信任提示。桌面端内置流式签名更新，更新元数据和校验和使用发布公钥验证；私钥只用于发布流程，不进入程序。

> Android 需要使用 Android 17（API 37）或更高版本。未配置发布签名环境变量的 Release 构建会得到**未签名 APK**，不能直接覆盖安装正式包。

| 平台    | 安装方式                                                                                              |
| ------- | ----------------------------------------------------------------------------------------------------- |
| Linux   | `sudo apt install ./NetMate-2.1.5-linux-x64.deb`，或 `sudo dnf install ./NetMate-2.1.5-linux-x64.rpm` |
| Windows | 运行对应架构的 `.exe`，按 NSIS 向导完成当前用户安装                                                   |
| macOS   | 打开 `.dmg` 将 NetMate 拖入“应用程序”，或解压 `.zip` 后运行                                           |
| Android | 允许安装未知来源应用后打开 `.apk`；正式发行版需使用发布签名                                           |

## 源码构建

版本源是根目录 `Cargo.toml` 的 `workspace.package.version`。桌面端按架构构建，Android 输出一个 APK；新产品不需要安装 Node 或 pnpm。编译产物位于 Cargo/Swift 的构建目录，安装包统一输出到 `dist-native/`。

### Linux

需要 Rust stable、Python 3.11+、C 编译器、pkg-config、GTK4 >= 4.10、D-Bus 开发包。运行环境还需要 NetworkManager 和 Secret Service。

```bash
# 1. 安装编译期与运行期依赖
sudo apt-get update
sudo apt-get install -y build-essential pkg-config libgtk-4-dev libdbus-1-dev \
  network-manager gnome-keyring python3

# 2. 编译 Rust 后台和 GTK4 界面，并直接启动界面
python3 tools/native/build.py --run

# 3. 生成 deb 安装包；package.py 会重新构建 release，CI 可用 --skip-build 复用产物
python3 tools/native/package.py --format deb

# 4. 已安装 rpmbuild 时也可以生成 RPM
python3 tools/native/package.py --format rpm
```

### Windows

需要 Rust MSVC 工具链、Visual Studio C++ Build Tools、Python 3、NSIS 和 Windows 10/11 SDK。

```powershell
# 编译 netmate-agent.exe 与 netmate-ui.exe，并启动界面
python tools/native/build.py --run

# 使用 NSIS 生成当前架构的安装程序
python tools/native/package.py --format exe
```

### macOS

需要 Xcode 16+（支持 Swift 6 工具链）、Rust 和 Python 3，最低部署目标为 macOS 12.0。AppKit 工程由 `apps/macos/Package.swift` 与 `project.yml` 描述。

```bash
# 编译 Rust 后台、Swift AppKit 界面和菜单栏宿主
python3 tools/native/build.py --run

# 生成 NetMate.app 的 zip、dmg，并按 APPLE_SIGNING_IDENTITY 签名
python3 tools/native/package.py --format mac
```

默认使用 ad-hoc 签名。受限的 WiFi 事件 entitlement 只会附加到使用正式身份签名的 `netmate-host`；ad-hoc 发行会显示监听权限受限，并沿用前台 2 秒、后台 15 秒的检测兜底，心跳间隔不变。

### Android

需要 JDK 17、Android SDK Platform 37.0、Build Tools 37.0.0 和仓库内的 Gradle wrapper。

```bash
# 1. 先跑 JVM 单元测试，再构建 Release APK
bash apps/android/gradlew -p apps/android \
  :app:testDebugUnitTest :app:assembleRelease

# 2. 校验 APK 结构，并把 release APK 复制到 dist-native/
python3 tools/native/copy_apk.py
```

没有 `ANDROID_KEYSTORE_FILE`、`ANDROID_KEYSTORE_PASSWORD`、`ANDROID_KEY_ALIAS`、`ANDROID_KEY_PASSWORD` 时，Release 产物为未签名 APK。`assembleBenchmark` 使用调试证书签名并启用 R8，仅用于性能验证，不能作为正式发行包。

## 项目结构

```text
.
├── apps/
│   ├── agent/                    # 桌面后台：IPC 服务、事件循环、托盘、更新安装
│   ├── native-ui/                # Windows Win32 与 Linux GTK4 界面
│   ├── macos/                    # Swift AppKit 界面、CoreWLAN 菜单栏宿主
│   └── android/                  # Android Kotlin 界面、:network 服务、AIDL
├── packages/
│   ├── netmate-ipc/              # 轻量 IPC 协议、共享 DTO、传输层与脱敏工具
│   ├── netmate-core/             # 配置、认证、恢复状态机、SQLite 日志、签名更新
│   └── netmate-platform/         # Linux/Windows/macOS 的 WiFi 与网络信息适配
├── fixtures/                     # 跨端共享的门户协议测试夹具
├── tools/native/                 # 构建、打包、冒烟、测量、发布元数据脚本
├── shell/                        # Git hooks 校验与安装脚本
├── .github/workflows/            # CI、四平台原生构建、稳定性与发布流程
├── Cargo.toml                    # Rust workspace 与唯一版本源
└── Makefile                      # 零依赖的常用构建、打包与测试入口
```

## 架构

桌面端把“界面”和“后台”拆成两个进程，双方只通过版本化本地 IPC 通信：

```text
┌──────────────────────────┐        ┌──────────────────────────────┐
│ GTK4 / Win32 / AppKit UI │        │ netmate-agent（Rust）        │
│                          │        │                              │
│ 页面、主题、输入、日志列表 │◀──────▶│ 配置、认证、恢复、心跳、更新  │
└─────────────┬────────────┘   IPC  └──────────────┬───────────────┘
              │                                      │
              │ 连接失败时拉起 agent                  │ 调用系统网络 API
              ▼                                      ▼
     netmate-agent --background          NetworkManager / WLAN / CoreWLAN
```

```text
UI 启动
  ├─ 尝试连接 $DATA_DIR/agent.sock（Windows 为命名管道）
  ├─ 已存在后台：订阅 snapshot，不再创建新进程
  └─ 不存在后台：启动 netmate-agent --background
       └─ agent 获取单实例锁 → 加载配置和系统凭据 → 开始监听 IPC
```

后台主循环由四类事件驱动：

1. 平台 WiFi 事件：接口、SSID、BSSID、电源或链路变化。
2. 心跳定时器：默认 30 秒，检查互联网是否仍然可达。
3. UI 命令：登录、注销、扫描、保存配置、导出日志、安装更新。
4. 更新和日志任务：在独立任务或阻塞线程中执行，避免阻塞主循环。

## 认证与恢复

认证核心是 `packages/netmate-core/src/recovery/mod.rs` 中的状态机。一次恢复会先读取系统网络快照，再按 WiFi 规则选出候选网络：

```text
读取网络快照
  ├─ WiFi 关闭 ─────────────────────────────▶ cancelled
  ├─ 已连接但 IPv4 未就绪 ──────────────────▶ awaiting-address（最多等 15 秒）
  └─ 已连接
       ├─ 探测到互联网 ─────────────────────▶ online
       └─ 需要认证
            ├─ 自动认证已暂停 ──────────────▶ paused
            ├─ 按关联账号顺序登录 ──────────▶ authenticating
            ├─ 登录后确认外网 ──────────────▶ verifying
            ├─ 确认成功 ────────────────────▶ online
            └─ 全部候选失败 ────────────────▶ failed / cooldown
```

关键行为：

- 互联网探测并发请求三个 `generate_204` 地址，任意一个返回 204 即视为在线。
- 桌面端使用当前网络的 IPv4 进行探测。如果系统为某个内置探测域名返回的 IPv4 全部落在常见的 TUN Fake-IP 网段 `198.18.0.0/15`，NetMate 会通过 HTTPS 向阿里公共 DNS（`223.5.5.5`）查询该域名的真实 IPv4。查询和探测共用 3 秒超时。门户登录和注销仍使用系统解析，公共 DNS 查询不包含门户地址或账号信息。
- 已配置的 WiFi 以规则中的 `requiresAuth` 为准；未配置的 TUST/CU_TUST 且 IPv4 为 `10.x` 的网络按校园网处理。
- 同一 SSID 存在多条规则时，BSSID/安全类型更具体的规则优先；规则中的关联账号保持用户排列顺序，关联账号为空时才回退到当前账号。
- 认证接口为门户的 `/eportal/portal/login`，按运营商追加 `@cmcc`、`@unicom`、`@telecom`，返回 JSON/JSONP 的 `status == 1` 或“已经在线”都算成功。
- 每次登录后都重新检查网络身份；如果 SSID/BSSID/IPv4 变化，本轮会话会被取消，避免把旧门户的认证结果套到新网络上。
- 冷却时间至少 5 秒；`cooldown` 期间的心跳只更新状态，不会重复启动恢复轮次。

## IPC 协议

桌面 IPC 是一层最小化的 JSON 帧协议，不是 HTTP：

```text
┌──────────────────┬──────────────────────────────┐
│ 4 字节大端长度 N  │ N 字节 UTF-8 JSON            │
└──────────────────┴──────────────────────────────┘
```

- 单帧上限 2 MiB；`version` 不匹配时后台返回错误，避免新旧协议静默互通。
- Unix 使用数据目录下的 `agent.sock`，权限为 `0600`；Windows 使用按数据目录哈希命名的命名管道，只允许当前用户和 SYSTEM 访问。
- 普通命令是一问一答；`subscribe` 建立一条长连接，后台在状态变化时持续推送快照。

请求示例（`jsonc` 仅用于说明，实际传输必须是严格 JSON）：

```jsonc
{
  "version": 1, // 当前协议版本
  "id": 1, // 客户端请求编号，响应会带回同一个 id
  "command": {
    "op": "snapshot", // 读取当前状态，不触发认证
  },
}
```

成功响应：

```jsonc
{
  "version": 1,
  "id": 1,
  "result": {
    // 失败时不存在 result，而是 error
    "phase": "online",
    "internetReachable": true,
    "authenticated": true,
  },
}
```

失败响应：

```jsonc
{
  "version": 1,
  "id": 1,
  "error": "认证请求失败，请检查 WiFi", // 已脱敏，可直接展示
}
```

常用命令：

| 命令                                                      | 作用                                   |
| --------------------------------------------------------- | -------------------------------------- |
| `snapshot` / `subscribe`                                  | 读取快照 / 订阅状态推送                |
| `config` / `save_config`                                  | 读取公开配置 / 保存配置                |
| `scan` / `connect`                                        | 扫描附近 WiFi / 连接指定规则           |
| `login` / `logout` / `retry` / `stop_recovery`            | 手动认证、注销暂停、立即恢复、停止恢复 |
| `logs` / `clear_logs` / `export_logs`                     | 分页查询、清空和导出日志               |
| `update_check` / `update_download` / `update_install`     | 检查、下载、安装签名更新               |
| `open_ui` / `quit`                                        | 拉起界面 / 完整退出后台                |
| `network_changed` / `system_suspend` / `monitor_degraded` | 平台事件通知                           |

## 桌面 CLI

安装包包含独立的 `netmate-cli`，与正在运行的桌面后台通过现有本地 IPC 通信。Linux 可直接调用 `netmate-cli`；Windows 运行 `%LOCALAPPDATA%\Programs\NetMate\netmate-cli.exe`；macOS 运行 `/Applications/NetMate.app/Contents/MacOS/netmate-cli`。CLI 不会为状态查询自动启动后台。Linux 可执行文件位于 `/usr/lib/netmate-native/netmate-cli`。

```bash
# 为 AI 或脚本发现当前安装版本的完整命令参数
netmate-cli schema --json

# 查询状态、诊断和公开配置
netmate-cli status --json
netmate-cli doctor --json
netmate-cli config show --json

# 查询最近一天的各级日志。下一页可用返回的 nextCursor
netmate-cli logs list --since 24h --json

# 读取/修改经过校验的公开设置
netmate-cli settings get heartbeatIntervalSeconds --json
netmate-cli settings set heartbeatIntervalSeconds 45 --json

# 添加账号时，密码仅在当前交互终端无回显输入
netmate-cli account add --username student --isp campus

# 高影响操作须由用户确认后添加 --yes 执行
netmate-cli agent start --yes
```

非交互自动化须在得到用户确认后再附加 `--yes`；示例中的 `agent start --yes` 仅用于确认过后台启动副作用的任务。

更改账号的认证服务器前，确认新地址以及后续认证会使用的凭据。`login`、`retry` 和 `wifi connect` 返回 `accepted: true` 后，请用 `status` 核实执行结果。`logout` 返回 `LOGOUT_INCOMPLETE` 时，自动认证已暂停，门户注销仍待确认。收到 `BACKEND_TIMEOUT` 后，先查当前状态再决定是否重试有副作用的操作。

高影响操作在交互终端要求确认；无交互模式须显式传 `--yes`，返回错误也提供稳定的 `error.code` 与说明。AI 应先向用户说明日志清理、账号/规则删除、WiFi 连接、认证、开机自启与后台启停、安装更新的影响，再执行已获确认的命令。CLI 不接受命令行明文密码，`account add`、`account update --set-password`、`wifi add --set-password` 和 `wifi update --set-password` 仅从用户本机终端无回显读取。AI 不读取或转发密码。可选的 AI 使用指引随包安装位置为：Linux `/usr/share/doc/netmate-native/skills/netmate-cli/SKILL.md`，Windows `%LOCALAPPDATA%\Programs\NetMate\skills\netmate-cli\SKILL.md`，macOS `/Applications/NetMate.app/Contents/Resources/skills/netmate-cli/SKILL.md`；源码仓库版本见 `skills/netmate-cli/SKILL.md`。

## 配置、凭据与日志

桌面数据目录：

| 平台    | 默认目录                                                                |
| ------- | ----------------------------------------------------------------------- |
| Windows | `%LOCALAPPDATA%/NetMateNative`                                          |
| macOS   | `~/Library/Application Support/NetMateNative`                           |
| Linux   | `$XDG_DATA_HOME/netmate-native`（默认 `~/.local/share/netmate-native`） |

开发、冒烟和性能测量可用 `NETMATE_DATA_DIR` 指向独立目录，避免污染日常配置。

- `config-v1.json` 只保存账号/WiFi 的公开字段和 `keyring:<key>` 引用，密码不落盘；读取时从系统凭据存储解析，公开 IPC 永不返回密码。
- 密码编辑使用 `passwordEdit.action` 明确区分 `keep`、`replace`、`clear`，不会把“保持原密码”误当成空密码。
- 日志写入 `logs-v1.db`，保留 7 天，内容预算 20 MiB，单页最多 200 条；导出逐页流式写入，详情和导出都会脱敏。
- `appearance-v1` 保存主题选择。NetMate 将新日志导出写入 `exports/` 后，只清理自身命名的旧导出文件。
- Android 的自动认证配置和 WiFi 建议使用 Android Keystore 中不可导出的 AES-256-GCM 密钥加密，保存在 `netmate_native_v1` SharedPreferences；只有 `:network` 服务持有配置写入权。

## 更新与发布

更新元数据由发布私钥签名，客户端在下载前后都会校验：

```text
版本 / 平台 / 架构 / URL / 文件长度 / SHA-256
        │
        └─ Ed25519 签名 ──▶ 客户端用编译期公钥验签
                                  │
                                  └─ 下载后再次核对长度和 SHA-256
```

- 更新源必须使用 HTTPS；`NETMATE_UPDATE_ENDPOINT` 和 `NETMATE_UPDATE_PUBLIC_KEY` 在编译时写入程序。
- 发布私钥只存在于 CI secret，`tools/native/manifest.py` 用它对索引签名，不进入安装包。
- macOS 更新还会校验代码签名和 `com.netmate.native` bundle id；Linux 通过 `pkexec` 调用包管理器；Windows 启动安装程序。
- `.github/workflows/release.yml` 手动触发全平台构建、两小时稳定性检测，先生成待复核的 draft，人工确认后才正式发布。

发布产物应包含：

```text
NetMate-<version>-linux-{x64,arm64}.{deb,rpm}
NetMate-<version>-windows-{x64,arm64}.exe
NetMate-<version>-macos-arm64.{zip,dmg}
NetMate-<version>-android.apk
native-updates.json
SHA256SUMS
```

## 测试与质量门禁

```bash
# 核心状态机、IPC、配置、认证、日志和平台适配器单元测试
cargo test --locked --workspace

# Rust 静态检查；警告视为错误
cargo clippy --locked --workspace --all-targets -- -D warnings

# 检查格式
cargo fmt --all -- --check

# Android JVM 单元测试
bash apps/android/gradlew -p apps/android :app:testDebugUnitTest
```

CI 还覆盖 AT-SPI/Xvfb、Windows UI Automation、macOS XCTest、Android instrumentation、日夜主题截图、主题切换输入保留和 100 次窗口生命周期。后台上限、启动分布和两小时空闲内存回归由 `tools/native/` 下的测量脚本生成，结果见对应 [Actions 运行](https://github.com/Twiink/TUST-CampusNetwork-Login/actions)。

## 开发约定

- Rust 使用 2024 edition；新产品代码不得重新引入 Node、Electron、Hermes 或 WebView 运行时。
- 修改 `Command`、`Snapshot` 或字段语义时，必须同步更新四个客户端，并在必要时提升 `packages/netmate-ipc/src/protocol.rs` 的 `VERSION`。
- 密码、令牌、Cookie 和含凭据连接串只能进入系统凭据存储；日志、错误、导出和提交内容都必须脱敏。
- 认证和恢复逻辑优先写纯函数或可注入的 `Wifi` trait 测试，不依赖真实校园门户。
- 原生 UI 的页面结构和视觉行为以 `apps/native-ui/src/linux/` 为基准，Windows/AppKit/Android 保持同一信息架构。

## 常见问题

**界面提示“后台连接已断开”**

先确认 `netmate-agent` 是否在运行，再检查数据目录权限和 `agent.sock`/命名管道是否存在。可以直接运行：

```bash
# 读取后台状态；成功说明 agent 和 IPC 都正常
netmate-agent --status

# 未安装、直接使用源码构建时：
target/debug/netmate-agent --status
```

**Linux 启动时报 GTK/EGL 错误**

确认已安装 `libgtk-4-dev`、`libdbus-1-dev` 和 `network-manager`。程序在 Linux 上默认使用 `GSK_RENDERER=cairo`，并关闭 GDK 的 GL/Vulkan 初始化；如手动设置过 `GSK_RENDERER`，请先恢复默认。

**macOS 收不到 WiFi 事件**

ad-hoc 签名无法携带受限的 CoreWLAN entitlement，程序会退回到前台 2 秒、后台 15 秒的检测。使用正式身份签名并重新打包后，事件监听才会完整启用。

**Android 后台拿不到 SSID**

Android 10+ 在后台读取 SSID 需要定位/附近设备权限；未授权时只能根据 `10.x` 地址和系统强制门户标记做保守判断。部分厂商系统还会要求用户在 WiFi 设置中确认连接目标。

**日志为什么少了**

日志按 7 天和 20 MiB 双上限滚动清理；队列满时会写入一条“省略 N 条记录”的告警，而不是无限占用内存。导出前会先清理旧的 `exports/` 文件。

## 许可证

ISC，许可证标识见根目录 `Cargo.toml`。
