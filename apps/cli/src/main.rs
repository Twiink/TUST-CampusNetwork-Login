use anyhow::Context;
use clap::{Args, CommandFactory, Parser, Subcommand, ValueEnum};
use netmate_ipc::{Command as IpcCommand, LogQuery, ipc};
use serde_json::{Value, json};
use std::{
    io::{self, IsTerminal, Write},
    process::ExitCode,
    time::Duration,
};

#[cfg(unix)]
use std::io::BufRead;

#[cfg(unix)]
static PASSWORD_TTY: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(-1);
#[cfg(unix)]
static PASSWORD_SETTINGS: std::sync::atomic::AtomicPtr<libc::termios> =
    std::sync::atomic::AtomicPtr::new(std::ptr::null_mut());

#[cfg(windows)]
static PASSWORD_CONSOLE: std::sync::atomic::AtomicPtr<std::ffi::c_void> =
    std::sync::atomic::AtomicPtr::new(std::ptr::null_mut());
#[cfg(windows)]
static PASSWORD_CONSOLE_MODE: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);

#[cfg(windows)]
#[link(name = "Kernel32")]
unsafe extern "system" {
    fn GetStdHandle(kind: i32) -> *mut std::ffi::c_void;
    fn GetConsoleMode(handle: *mut std::ffi::c_void, mode: *mut u32) -> i32;
    fn SetConsoleMode(handle: *mut std::ffi::c_void, mode: u32) -> i32;
    fn SetConsoleCtrlHandler(
        handler: Option<unsafe extern "system" fn(u32) -> i32>,
        add: i32,
    ) -> i32;
    fn ExitProcess(status: u32) -> !;
}

#[cfg(windows)]
unsafe extern "system" fn restore_password_console_on_signal(_event: u32) -> i32 {
    let console = PASSWORD_CONSOLE.load(std::sync::atomic::Ordering::Relaxed);
    let mode = PASSWORD_CONSOLE_MODE.load(std::sync::atomic::Ordering::Relaxed);
    if !console.is_null() {
        unsafe {
            SetConsoleMode(console, mode);
        }
    }
    unsafe { ExitProcess(130) }
}

#[cfg(windows)]
fn install_password_console_signal_handler(
    console: *mut std::ffi::c_void,
    mode: u32,
) -> Result<(), CliError> {
    PASSWORD_CONSOLE_MODE.store(mode, std::sync::atomic::Ordering::SeqCst);
    PASSWORD_CONSOLE.store(console, std::sync::atomic::Ordering::SeqCst);
    if unsafe { SetConsoleCtrlHandler(Some(restore_password_console_on_signal), 1) } == 0 {
        PASSWORD_CONSOLE.store(std::ptr::null_mut(), std::sync::atomic::Ordering::SeqCst);
        return Err(CliError::new(
            "TERMINAL_ERROR",
            "无法安装密码输入的终端恢复处理器",
            1,
        ));
    }
    Ok(())
}

#[cfg(unix)]
unsafe extern "C" fn restore_password_terminal_on_signal(signal: libc::c_int) {
    let descriptor = PASSWORD_TTY.load(std::sync::atomic::Ordering::Relaxed);
    let settings = PASSWORD_SETTINGS.load(std::sync::atomic::Ordering::Relaxed);
    if descriptor >= 0 && !settings.is_null() {
        unsafe {
            libc::tcsetattr(descriptor, libc::TCSAFLUSH, &*settings);
        }
    }
    unsafe { libc::_exit(128 + signal) }
}

#[cfg(unix)]
fn install_password_terminal_signal_handlers() -> Result<(), CliError> {
    unsafe {
        let mut action = std::mem::zeroed::<libc::sigaction>();
        action.sa_sigaction = restore_password_terminal_on_signal as *const () as usize;
        action.sa_flags = 0;
        libc::sigemptyset(&mut action.sa_mask);
        for signal in [libc::SIGINT, libc::SIGTERM, libc::SIGHUP] {
            if libc::sigaction(signal, &action, std::ptr::null_mut()) != 0 {
                return Err(CliError::new(
                    "TERMINAL_ERROR",
                    "无法安装密码输入的终端恢复处理器",
                    1,
                ));
            }
        }
    }
    Ok(())
}

#[derive(Parser)]
#[command(name = "netmate-cli", version, about = "NetMate 桌面管理 CLI")]
struct Cli {
    #[arg(long, global = true, help = "输出机器可读 JSON")]
    json: bool,
    #[arg(short = 'y', long, global = true, help = "确认当前命令的高影响操作")]
    yes: bool,
    #[command(subcommand)]
    command: Option<Commands>,
}

#[derive(Subcommand)]
enum Commands {
    #[command(about = "输出供自动化工具使用的 JSON 命令说明")]
    Schema,
    #[command(about = "查询后台和当前网络状态")]
    Status,
    #[command(about = "检查后台、网络与认证状态")]
    Doctor,
    #[command(about = "读取公开配置")]
    Config {
        #[command(subcommand)]
        command: ConfigCommands,
    },
    #[command(about = "管理校园网账号")]
    Account {
        #[command(subcommand)]
        command: AccountCommands,
    },
    #[command(about = "管理 WiFi 规则")]
    Wifi {
        #[command(subcommand)]
        command: WifiCommands,
    },
    #[command(about = "读取、筛选、导出或清理日志")]
    Logs {
        #[command(subcommand)]
        command: LogsCommands,
    },
    #[command(about = "管理 NetMate 后台")]
    Agent {
        #[command(subcommand)]
        command: AgentCommands,
    },
    #[command(about = "打开 NetMate 图形界面")]
    Ui {
        #[command(subcommand)]
        command: UiCommands,
    },
    #[command(about = "对当前 WiFi 执行手动认证")]
    Login,
    #[command(about = "注销当前门户会话并暂停自动认证")]
    Logout,
    #[command(about = "手动启动一轮网络恢复")]
    Retry,
    #[command(about = "停止进行中的网络恢复")]
    StopRecovery,
    #[command(about = "检查、下载或安装签名更新")]
    Update {
        #[command(subcommand)]
        command: UpdateCommands,
    },
    #[command(about = "读取或修改运行设置")]
    Settings {
        #[command(subcommand)]
        command: SettingsCommands,
    },
}

#[derive(Subcommand)]
enum ConfigCommands {
    #[command(about = "显示完整公开配置，不包含密码")]
    Show,
    #[command(about = "读取配置中的一个 JSON 路径")]
    Get { path: String },
}

#[derive(Clone, Copy, ValueEnum)]
enum Isp {
    Campus,
    Cmcc,
    Cucc,
    Ctcc,
}

impl Isp {
    fn as_str(self) -> &'static str {
        match self {
            Self::Campus => "campus",
            Self::Cmcc => "cmcc",
            Self::Cucc => "cucc",
            Self::Ctcc => "ctcc",
        }
    }
}

#[derive(Subcommand)]
enum AccountCommands {
    #[command(about = "列出账号及密码配置状态")]
    List,
    #[command(about = "添加账号；密码只在本机交互终端中无回显读取")]
    Add {
        #[arg(long)]
        username: String,
        #[arg(long)]
        name: Option<String>,
        #[arg(long, value_enum, default_value_t = Isp::Campus)]
        isp: Isp,
        #[arg(long, default_value = "http://10.10.102.50:801")]
        server_url: String,
    },
    #[command(about = "更新账号公开信息")]
    Update(AccountUpdate),
    #[command(about = "设为当前账号")]
    Use { id: String },
    #[command(about = "移除账号和对应系统凭据")]
    Remove { id: String },
}

#[derive(Args)]
#[command(group(clap::ArgGroup::new("password_change").args(["set_password", "clear_password"]).multiple(false)))]
struct AccountUpdate {
    id: String,
    #[arg(long)]
    username: Option<String>,
    #[arg(long)]
    name: Option<String>,
    #[arg(long, value_enum)]
    isp: Option<Isp>,
    #[arg(long)]
    server_url: Option<String>,
    #[arg(long, help = "交互输入新密码，替换已保存的密码")]
    set_password: bool,
    #[arg(long, help = "删除此账号已保存的密码")]
    clear_password: bool,
}

#[derive(Subcommand)]
enum WifiCommands {
    #[command(about = "列出已保存的 WiFi 规则")]
    List,
    #[command(about = "查询附近 WiFi")]
    Scan,
    #[command(about = "添加 WiFi 规则")]
    Add {
        ssid: String,
        #[arg(long, default_value_t = 10)]
        priority: u8,
        #[arg(long, default_value_t = true, action = clap::ArgAction::Set)]
        auto_connect: bool,
        #[arg(long, default_value_t = true, action = clap::ArgAction::Set)]
        requires_auth: bool,
        #[arg(long)]
        security: Option<String>,
        #[arg(long)]
        bssid: Option<String>,
        #[arg(long = "account-id", num_args = 1..)]
        account_ids: Vec<String>,
        #[arg(long, help = "交互输入 WiFi 密码")]
        set_password: bool,
    },
    #[command(about = "更新 WiFi 规则")]
    Update(WifiUpdate),
    #[command(about = "连接到指定 WiFi 规则")]
    Connect { id: String },
    #[command(about = "移除 WiFi 规则")]
    Remove { id: String },
}

#[derive(Args)]
#[command(group(clap::ArgGroup::new("password_change").args(["set_password", "clear_password"]).multiple(false)))]
#[command(group(clap::ArgGroup::new("security_change").args(["security", "clear_security"]).multiple(false)))]
#[command(group(clap::ArgGroup::new("bssid_change").args(["bssid", "clear_bssid"]).multiple(false)))]
struct WifiUpdate {
    id: String,
    #[arg(long)]
    ssid: Option<String>,
    #[arg(long)]
    priority: Option<u8>,
    #[arg(long, action = clap::ArgAction::Set)]
    auto_connect: Option<bool>,
    #[arg(long, action = clap::ArgAction::Set)]
    requires_auth: Option<bool>,
    #[arg(long)]
    security: Option<String>,
    #[arg(long)]
    clear_security: bool,
    #[arg(long)]
    bssid: Option<String>,
    #[arg(long)]
    clear_bssid: bool,
    #[arg(long = "account-id", num_args = 1..)]
    account_ids: Option<Vec<String>>,
    #[arg(long, help = "交互输入新 WiFi 密码，替换已保存的密码")]
    set_password: bool,
    #[arg(long, help = "删除此规则已保存的 WiFi 密码")]
    clear_password: bool,
}

#[derive(Subcommand)]
enum LogsCommands {
    #[command(about = "查询一页筛选后的日志")]
    List(LogFilters),
    #[command(about = "导出筛选后的日志；会替换上次导出文件")]
    Export(LogFilters),
    #[command(about = "清空日志历史")]
    Clear,
}

#[derive(Args, Clone)]
struct LogFilters {
    #[arg(long)]
    level: Option<LogLevel>,
    #[arg(long)]
    source: Option<String>,
    #[arg(long)]
    keyword: Option<String>,
    #[arg(long, value_parser = parse_duration)]
    since: Option<Duration>,
    #[arg(long)]
    cursor: Option<String>,
    #[arg(long, default_value_t = 200, value_parser = clap::value_parser!(u32).range(1..=200))]
    limit: u32,
    #[arg(long, value_enum, default_value_t = LogFormat::Json)]
    format: LogFormat,
}

#[derive(Clone, Copy, ValueEnum)]
enum LogFormat {
    Json,
    Text,
}

#[derive(Clone, Copy, ValueEnum)]
enum LogLevel {
    Debug,
    Info,
    Success,
    Warn,
    Error,
    All,
}

impl LogLevel {
    fn as_str(self) -> &'static str {
        match self {
            Self::Debug => "debug",
            Self::Info => "info",
            Self::Success => "success",
            Self::Warn => "warn",
            Self::Error => "error",
            Self::All => "all",
        }
    }
}

impl LogFormat {
    fn as_str(self) -> &'static str {
        match self {
            Self::Json => "json",
            Self::Text => "txt",
        }
    }
}

#[derive(Subcommand)]
enum AgentCommands {
    #[command(about = "查询后台是否正在运行")]
    Status,
    #[command(about = "在后台启动服务；启动时可能自动连接网络")]
    Start,
    #[command(about = "完整退出后台")]
    Stop,
}

#[derive(Subcommand)]
enum UiCommands {
    #[command(about = "打开图形界面")]
    Open,
}

#[derive(Subcommand)]
enum UpdateCommands {
    #[command(about = "查询是否存在签名更新")]
    Check,
    #[command(about = "读取更新下载状态")]
    Status,
    #[command(about = "下载已验证的更新包")]
    Download,
    #[command(about = "取消更新下载")]
    Cancel,
    #[command(about = "启动平台安装器并替换当前版本")]
    Install,
}

#[derive(Subcommand)]
enum SettingsCommands {
    #[command(about = "列出运行设置")]
    List,
    #[command(about = "读取一个设置值")]
    Get { key: String },
    #[command(about = "修改一个公开运行设置；value 接受 JSON 值或普通文本")]
    Set { key: String, value: String },
}

struct CliError {
    code: &'static str,
    message: String,
    hint: Option<String>,
    exit: u8,
}

impl CliError {
    fn new(code: &'static str, message: impl Into<String>, exit: u8) -> Self {
        Self {
            code,
            message: message.into(),
            hint: None,
            exit,
        }
    }

    fn hint(mut self, hint: impl Into<String>) -> Self {
        self.hint = Some(hint.into());
        self
    }

    fn backend(error: &anyhow::Error) -> Self {
        if error.chain().any(|cause| {
            cause.downcast_ref::<io::Error>().is_some_and(|error| {
                matches!(
                    error.kind(),
                    io::ErrorKind::NotFound
                        | io::ErrorKind::ConnectionRefused
                        | io::ErrorKind::TimedOut
                )
            })
        }) {
            Self::new("BACKEND_UNAVAILABLE", "NetMate 后台未运行", 3)
                .hint("运行 `netmate-cli agent start` 后重试；启动可能触发自动连接")
        } else {
            let text = error.to_string();
            let (code, hint) = if text.contains("配置已变化") {
                ("CONFIG_CONFLICT", "重新读取配置并重试修改")
            } else if text.contains("系统凭据") || text.contains("钥匙串") {
                ("CREDENTIAL_STORE_ERROR", "检查系统凭据存储是否已解锁")
            } else if text.contains("日志已清空") {
                ("LOG_CURSOR_EXPIRED", "移除 --cursor 并重新查询")
            } else if text.contains("配置") {
                ("CONFIG_INVALID", "检查公开配置字段和值")
            } else {
                ("BACKEND_ERROR", "读取诊断信息后重试")
            };
            Self::new(code, text, 6).hint(hint)
        }
    }
}

impl From<anyhow::Error> for CliError {
    fn from(error: anyhow::Error) -> Self {
        Self::new("CLI_ERROR", error.to_string(), 1)
    }
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().collect();
    let json_output = args.iter().any(|arg| arg == "--json");
    let cli = match Cli::try_parse_from(args) {
        Ok(cli) => cli,
        Err(error) => {
            let exit = error.exit_code();
            if json_output && error.use_stderr() {
                let data = json!({"ok": false, "error": {"code": "INVALID_ARGUMENT", "message": error.to_string(), "hint": "运行 `netmate-cli schema --json` 查看命令说明"}});
                eprintln!("{data}");
            } else {
                let _ = error.print();
            }
            return ExitCode::from(exit as u8);
        }
    };
    let json_output = cli.json;
    let runtime = match tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()
    {
        Ok(runtime) => runtime,
        Err(error) => {
            print_error(
                json_output,
                CliError::new("CLI_ERROR", error.to_string(), 1),
            );
            return ExitCode::from(1);
        }
    };
    match runtime.block_on(dispatch(&cli)) {
        Ok(value) => {
            print_success(json_output, &cli, &value);
            ExitCode::SUCCESS
        }
        Err(error) => {
            let exit = error.exit;
            print_error(json_output, error);
            ExitCode::from(exit)
        }
    }
}

async fn dispatch(cli: &Cli) -> Result<Value, CliError> {
    use Commands::*;
    let Some(command) = cli.command.as_ref() else {
        return Err(CliError::new("INVALID_ARGUMENT", "缺少子命令", 2)
            .hint("运行 `netmate-cli --help` 查看可用命令"));
    };
    match command {
        Schema => {
            let root = Cli::command();
            Ok(
                json!({"schemaVersion": 1, "program": "netmate-cli", "version": env!("CARGO_PKG_VERSION"), "commands": command_schema(&root)}),
            )
        }
        Status => status().await,
        Doctor => doctor().await,
        Config { command } => match command {
            ConfigCommands::Show => request(IpcCommand::Config).await,
            ConfigCommands::Get { path } => {
                let config = request(IpcCommand::Config).await?;
                lookup_path(&config, path)
                    .cloned()
                    .ok_or_else(|| invalid_path(path))
            }
        },
        Account { command } => account_command(command, cli).await,
        Wifi { command } => wifi_command(command, cli).await,
        Logs { command } => logs_command(command, cli).await,
        Agent { command } => match command {
            AgentCommands::Status => status().await,
            AgentCommands::Start => {
                let already_running = ipc::connect().await.is_ok();
                if !already_running {
                    confirm(cli, "启动 NetMate 后台；启动时可能自动连接 WiFi")?;
                    start_agent().await?;
                }
                Ok(
                    json!({"running": true, "action": if already_running {"already_running"} else {"started"}, "startupMayConnect": !already_running}),
                )
            }
            AgentCommands::Stop => {
                confirm(cli, "退出 NetMate 后台，停止自动认证和网络恢复")?;
                request(IpcCommand::Quit).await?;
                Ok(json!({"running": false, "action": "stopped"}))
            }
        },
        Ui { command } => match command {
            UiCommands::Open => {
                if ipc::connect().await.is_ok() {
                    request(IpcCommand::OpenUi).await?;
                } else {
                    confirm(cli, "启动 NetMate 界面和后台；后台启动时可能自动连接 WiFi")?;
                    start_agent_process(false).await?;
                }
                Ok(json!({"opened": true}))
            }
        },
        Login => {
            confirm(cli, "在当前 WiFi 上执行校园网认证")?;
            request(IpcCommand::Login).await
        }
        Logout => {
            confirm(cli, "注销当前门户会话并暂停自动认证")?;
            request(IpcCommand::Logout).await
        }
        Retry => {
            confirm(cli, "立即启动网络恢复，可能切换 WiFi 或重新认证")?;
            request(IpcCommand::Retry).await
        }
        StopRecovery => request(IpcCommand::StopRecovery).await,
        Update { command } => update_command(command, cli).await,
        Settings { command } => settings_command(command, cli).await,
    }
}

async fn status() -> Result<Value, CliError> {
    match ipc::request(IpcCommand::Snapshot).await {
        Ok(snapshot) => Ok(json!({"running": true, "snapshot": snapshot})),
        Err(_) if ipc::connect().await.is_err() => Ok(json!({
            "running": false,
            "hint": "运行 `netmate-cli agent start` 后重试；启动可能触发自动连接"
        })),
        Err(error) => Err(CliError::backend(&error)),
    }
}

async fn doctor() -> Result<Value, CliError> {
    let status = status().await?;
    if !status["running"].as_bool().unwrap_or(false) {
        return Ok(json!({
            "healthy": false,
            "checks": [{"name": "backend", "status": "error", "detail": "后台未运行"}],
            "hint": status["hint"]
        }));
    }
    let snapshot = status["snapshot"].clone();
    let config = request(IpcCommand::Config).await?;
    let current_id = config["currentAccountId"].as_str();
    let has_current = current_id.is_some_and(|id| {
        config["accounts"]
            .as_array()
            .is_some_and(|accounts| accounts.iter().any(|account| account["id"] == id))
    });
    let rules = config["wifiRules"]
        .as_array()
        .map(Vec::len)
        .unwrap_or_default();
    let accounts = config["accounts"]
        .as_array()
        .map(Vec::len)
        .unwrap_or_default();
    let mut checks = vec![json!({"name": "backend", "status": "ok", "detail": "后台正在运行"})];
    if snapshot["network"]["ipv4"].is_string() {
        checks.push(json!({"name": "network", "status": "ok", "detail": snapshot["network"]}));
    } else {
        checks.push(
            json!({"name": "network", "status": "warning", "detail": "当前没有可用 IPv4 地址"}),
        );
    }
    if snapshot["internetReachable"].as_bool() == Some(true) {
        checks.push(json!({"name": "internet", "status": "ok", "detail": "互联网可达"}));
    } else {
        checks.push(
            json!({"name": "internet", "status": "warning", "detail": "后台未确认互联网可达"}),
        );
    }
    let active_rule_has_account = config["wifiRules"]
        .as_array()
        .into_iter()
        .flatten()
        .find(|rule| rule["ssid"] == snapshot["network"]["ssid"])
        .and_then(|rule| rule["linkedAccountIds"].as_array())
        .is_some_and(|linked| {
            linked.iter().any(|id| {
                config["accounts"]
                    .as_array()
                    .is_some_and(|accounts| accounts.iter().any(|account| account["id"] == *id))
            })
        });
    if snapshot["requiresAuth"].as_bool() == Some(true) && !has_current && !active_rule_has_account
    {
        checks.push(json!({"name": "account", "status": "error", "detail": "当前网络需要认证，但未配置账号或 WiFi 规则"}));
    } else {
        checks.push(json!({"name": "configuration", "status": "ok", "detail": {"accountCount": accounts, "wifiRuleCount": rules, "currentAccountConfigured": has_current}}));
    }
    if snapshot["paused"].as_bool() == Some(true) {
        checks.push(
            json!({"name": "automatic_auth", "status": "warning", "detail": "自动认证已暂停"}),
        );
    }
    if matches!(snapshot["phase"].as_str(), Some("failed" | "cooldown")) {
        checks
            .push(json!({"name": "recovery", "status": "warning", "detail": snapshot["message"]}));
    }
    if snapshot["monitorDegraded"].as_bool() == Some(true) {
        checks.push(json!({"name": "network_monitor", "status": "warning", "detail": "系统网络事件监听降级，后台正在使用兜底检查"}));
    }
    let healthy = checks.iter().all(|check| check["status"] != "error");
    Ok(json!({"healthy": healthy, "checks": checks, "snapshot": snapshot}))
}

async fn account_command(command: &AccountCommands, cli: &Cli) -> Result<Value, CliError> {
    match command {
        AccountCommands::List => {
            let config = request(IpcCommand::Config).await?;
            Ok(
                json!({"currentAccountId": config["currentAccountId"], "accounts": config["accounts"]}),
            )
        }
        AccountCommands::Add {
            username,
            name,
            isp,
            server_url,
        } => {
            let mut config = request(IpcCommand::Config).await?;
            let password = read_password("新校园网账号密码")?;
            let id = new_id("account");
            let account = json!({
                "id": id,
                "name": name.as_deref().unwrap_or(username),
                "username": username,
                "isp": isp.as_str(),
                "serverUrl": server_url,
                "passwordEdit": {"action": "replace", "value": password}
            });
            config["accounts"]
                .as_array_mut()
                .ok_or_else(|| invalid_config("accounts"))?
                .push(account);
            if config["currentAccountId"].is_null() {
                config["currentAccountId"] = json!(id);
            }
            save_config(config).await
        }
        AccountCommands::Update(update) => {
            if update.clear_password {
                confirm(cli, "删除此账号的系统凭据")?;
            }
            let mut config = request(IpcCommand::Config).await?;
            find_by_id(&config, "accounts", &update.id)?;
            let password = if update.set_password {
                Some(read_password("新校园网账号密码")?)
            } else {
                None
            };
            let account = find_by_id_mut(&mut config, "accounts", &update.id)?;
            if let Some(value) = &update.username {
                account["username"] = json!(value);
            }
            if let Some(value) = &update.name {
                account["name"] = json!(value);
            }
            if let Some(value) = update.isp {
                account["isp"] = json!(value.as_str());
            }
            if let Some(value) = &update.server_url {
                account["serverUrl"] = json!(value);
            }
            if update.set_password {
                account["passwordEdit"] = json!({"action": "replace", "value": password});
            }
            if update.clear_password {
                account["passwordEdit"] = json!({"action": "clear"});
            }
            save_config(config).await
        }
        AccountCommands::Use { id } => {
            confirm(cli, "切换当前账号；后续门户认证将使用此账号")?;
            let mut config = request(IpcCommand::Config).await?;
            find_by_id_mut(&mut config, "accounts", id)?;
            config["currentAccountId"] = json!(id);
            save_config(config).await
        }
        AccountCommands::Remove { id } => {
            confirm(cli, "移除账号并删除对应的系统凭据")?;
            let mut config = request(IpcCommand::Config).await?;
            let accounts = config["accounts"]
                .as_array_mut()
                .ok_or_else(|| invalid_config("accounts"))?;
            let previous = accounts.len();
            accounts.retain(|account| account["id"].as_str() != Some(id.as_str()));
            if accounts.len() == previous {
                return Err(not_found("账号", id));
            }
            if config["currentAccountId"].as_str() == Some(id.as_str()) {
                config["currentAccountId"] = Value::Null;
            }
            if let Some(rules) = config["wifiRules"].as_array_mut() {
                for rule in rules {
                    if let Some(ids) = rule["linkedAccountIds"].as_array_mut() {
                        ids.retain(|linked_id| linked_id.as_str() != Some(id));
                    }
                }
            }
            save_config(config).await
        }
    }
}

async fn wifi_command(command: &WifiCommands, cli: &Cli) -> Result<Value, CliError> {
    match command {
        WifiCommands::List => {
            let config = request(IpcCommand::Config).await?;
            Ok(json!({"rules": config["wifiRules"]}))
        }
        WifiCommands::Scan => request(IpcCommand::Scan).await,
        WifiCommands::Add {
            ssid,
            priority,
            auto_connect,
            requires_auth,
            security,
            bssid,
            account_ids,
            set_password,
        } => {
            if *auto_connect || *requires_auth {
                confirm(cli, "添加可能影响自动 WiFi 连接或当前网络认证的规则")?;
            }
            let mut config = request(IpcCommand::Config).await?;
            let password = if *set_password {
                Some(read_password("WiFi 密码")?)
            } else {
                None
            };
            let resolved_security = match security.as_deref() {
                Some(value) => Some(value),
                None if password.is_some() => Some("WPA2"),
                None => None,
            };
            let id = new_id("wifi");
            let mut rule = json!({
                "id": id,
                "ssid": ssid,
                "priority": priority,
                "autoConnect": auto_connect,
                "requiresAuth": requires_auth,
                "linkedAccountIds": account_ids
            });
            if let Some(value) = resolved_security {
                rule["security"] = json!(value);
            } else {
                rule["security"] = Value::Null;
            }
            if let Some(value) = bssid {
                rule["bssid"] = json!(value);
            } else {
                rule["bssid"] = Value::Null;
            }
            if let Some(value) = password {
                rule["passwordEdit"] = json!({"action": "replace", "value": value});
            }
            config["wifiRules"]
                .as_array_mut()
                .ok_or_else(|| invalid_config("wifiRules"))?
                .push(rule);
            save_config(config).await
        }
        WifiCommands::Update(update) => {
            confirm(
                cli,
                if update.clear_password || update.clear_security || update.clear_bssid {
                    "修改 WiFi 规则并清除已保存的凭据或匹配条件"
                } else {
                    "修改可能影响自动连接、认证或网络选择的 WiFi 规则"
                },
            )?;
            let mut config = request(IpcCommand::Config).await?;
            find_by_id(&config, "wifiRules", &update.id)?;
            let password = if update.set_password {
                Some(read_password("新 WiFi 密码")?)
            } else {
                None
            };
            let rule = find_by_id_mut(&mut config, "wifiRules", &update.id)?;
            if let Some(value) = &update.ssid {
                rule["ssid"] = json!(value);
            }
            if let Some(value) = update.priority {
                rule["priority"] = json!(value);
            }
            if let Some(value) = update.auto_connect {
                rule["autoConnect"] = json!(value);
            }
            if let Some(value) = update.requires_auth {
                rule["requiresAuth"] = json!(value);
            }
            if let Some(value) = &update.security {
                rule["security"] = json!(value);
            }
            if update.clear_security {
                rule["security"] = Value::Null;
            }
            if let Some(value) = &update.bssid {
                rule["bssid"] = json!(value);
            }
            if update.clear_bssid {
                rule["bssid"] = Value::Null;
            }
            if let Some(value) = &update.account_ids {
                rule["linkedAccountIds"] = json!(value);
            }
            if let Some(value) = password {
                rule["passwordEdit"] = json!({"action": "replace", "value": value});
            }
            if update.clear_password {
                rule["passwordEdit"] = json!({"action": "clear"});
            }
            save_config(config).await
        }
        WifiCommands::Connect { id } => {
            confirm(cli, "连接到此 WiFi 规则指定的网络")?;
            let config = request(IpcCommand::Config).await?;
            let rule = find_by_id(&config, "wifiRules", id)?;
            let ssid = rule["ssid"].as_str().unwrap_or(id);
            request(IpcCommand::Connect { id: id.clone() }).await?;
            Ok(json!({"connected": true, "ruleId": id, "ssid": ssid}))
        }
        WifiCommands::Remove { id } => {
            confirm(cli, "移除此 WiFi 规则及其保存的系统凭据")?;
            let mut config = request(IpcCommand::Config).await?;
            let rules = config["wifiRules"]
                .as_array_mut()
                .ok_or_else(|| invalid_config("wifiRules"))?;
            let previous = rules.len();
            rules.retain(|rule| rule["id"].as_str() != Some(id.as_str()));
            if rules.len() == previous {
                return Err(not_found("WiFi 规则", id));
            }
            save_config(config).await
        }
    }
}

async fn logs_command(command: &LogsCommands, cli: &Cli) -> Result<Value, CliError> {
    match command {
        LogsCommands::List(filters) => request(IpcCommand::Logs(log_query(filters))).await,
        LogsCommands::Export(filters) => {
            confirm(cli, "导出日志并替换旧日志导出文件")?;
            request(IpcCommand::ExportLogs {
                query: log_query(filters),
                format: filters.format.as_str().into(),
            })
            .await
        }
        LogsCommands::Clear => {
            confirm(cli, "永久清空 NetMate 日志历史")?;
            request(IpcCommand::ClearLogs).await
        }
    }
}

async fn update_command(command: &UpdateCommands, cli: &Cli) -> Result<Value, CliError> {
    match command {
        UpdateCommands::Check => {
            let result = request(IpcCommand::UpdateCheck).await?;
            if result.is_null() {
                Ok(json!({"available": false, "currentVersion": env!("CARGO_PKG_VERSION")}))
            } else {
                Ok(json!({"available": true, "release": result}))
            }
        }
        UpdateCommands::Status => request(IpcCommand::UpdateStatus).await,
        UpdateCommands::Download => request(IpcCommand::UpdateDownload).await,
        UpdateCommands::Cancel => request(IpcCommand::UpdateCancel).await,
        UpdateCommands::Install => {
            confirm(cli, "安装已经下载并验证签名的更新，应用可能关闭或重启")?;
            request(IpcCommand::UpdateInstall).await
        }
    }
}

async fn settings_command(command: &SettingsCommands, cli: &Cli) -> Result<Value, CliError> {
    match command {
        SettingsCommands::List => {
            let config = request(IpcCommand::Config).await?;
            Ok(config["settings"].clone())
        }
        SettingsCommands::Get { key } => {
            let config = request(IpcCommand::Config).await?;
            lookup_path(&config["settings"], key)
                .cloned()
                .ok_or_else(|| invalid_path(key))
        }
        SettingsCommands::Set { key, value } => {
            let mut path = key.split('.').map(str::to_owned).collect::<Vec<_>>();
            if path.first().is_some_and(|root| root == "settings") {
                path.remove(0);
            }
            if path.is_empty()
                || path.iter().any(|part| part.is_empty())
                || path.iter().any(|part| {
                    ["password", "passwordEdit", "hasPassword", "autoAuthPaused"]
                        .contains(&part.as_str())
                })
            {
                return Err(CliError::new("INVALID_SETTING", "该设置路径不可修改", 2));
            }
            if path.iter().any(|part| {
                [
                    "enableHeartbeat",
                    "autoReconnect",
                    "startupAutoConnect",
                    "keepCurrentConnection",
                ]
                .contains(&part.as_str())
            }) {
                confirm(cli, &format!("修改可能影响联网或自动恢复的设置 `{key}`"))?;
            }
            let value = serde_json::from_str(value).unwrap_or(Value::String(value.clone()));
            let mut config = request(IpcCommand::Config).await?;
            let target =
                get_mut_path(&mut config["settings"], &path).ok_or_else(|| invalid_path(key))?;
            *target = value;
            save_config(config).await
        }
    }
}

async fn save_config(config: Value) -> Result<Value, CliError> {
    request(IpcCommand::SaveConfig(config)).await
}

async fn request(command: IpcCommand) -> Result<Value, CliError> {
    ipc::request(command)
        .await
        .map_err(|error| CliError::backend(&error))
}

async fn start_agent() -> Result<(), CliError> {
    if ipc::connect().await.is_ok() {
        return Ok(());
    }
    start_agent_process(true).await
}

async fn start_agent_process(background: bool) -> Result<(), CliError> {
    let executable = std::env::current_exe()
        .map_err(anyhow::Error::from)
        .map_err(CliError::from)?;
    let agent = executable.with_file_name(if cfg!(windows) {
        "netmate-agent.exe"
    } else {
        "netmate-agent"
    });
    let mut command = tokio::process::Command::new(&agent);
    if background {
        command.arg("--background");
    }
    command
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .with_context(|| format!("无法启动 NetMate 后台：{}", agent.display()))
        .map_err(CliError::from)?;
    for _ in 0..60 {
        if ipc::connect().await.is_ok() {
            return Ok(());
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    Err(
        CliError::new("BACKEND_START_FAILED", "等待 NetMate 后台启动超时", 3)
            .hint("检查系统凭据存储和 NetMate 日志；后台启动可能触发自动连接"),
    )
}

fn confirm(cli: &Cli, action: &str) -> Result<(), CliError> {
    if cli.yes {
        return Ok(());
    }
    if !io::stdin().is_terminal() {
        return Err(
            CliError::new("CONFIRMATION_REQUIRED", format!("需要确认：{action}"), 4)
                .hint("先向用户说明影响并取得确认，再添加 `--yes` 执行"),
        );
    }
    eprint!("{}。继续？[y/N] ", sanitize_terminal(action));
    io::stderr()
        .flush()
        .map_err(anyhow::Error::from)
        .map_err(CliError::from)?;
    let mut answer = String::new();
    io::stdin()
        .read_line(&mut answer)
        .map_err(anyhow::Error::from)
        .map_err(CliError::from)?;
    if matches!(answer.trim().to_ascii_lowercase().as_str(), "y" | "yes") {
        Ok(())
    } else {
        Err(CliError::new("CANCELLED", "操作已取消", 7))
    }
}

fn read_password(label: &str) -> Result<String, CliError> {
    #[cfg(unix)]
    {
        use std::{fs::OpenOptions, os::fd::AsRawFd};
        let mut terminal = OpenOptions::new()
            .read(true)
            .write(true)
            .open("/dev/tty")
            .map_err(|_| {
                CliError::new("INTERACTIVE_TTY_REQUIRED", "密码必须在本机交互终端输入", 4)
            })?;
        let descriptor = terminal.as_raw_fd();
        let mut original = unsafe { std::mem::zeroed::<libc::termios>() };
        if unsafe { libc::tcgetattr(descriptor, &mut original) } != 0 {
            return Err(CliError::new(
                "INTERACTIVE_TTY_REQUIRED",
                "无法读取终端设置",
                4,
            ));
        }
        let settings = Box::into_raw(Box::new(original));
        PASSWORD_SETTINGS.store(settings, std::sync::atomic::Ordering::SeqCst);
        PASSWORD_TTY.store(descriptor, std::sync::atomic::Ordering::SeqCst);
        install_password_terminal_signal_handlers()?;
        let mut hidden = original;
        hidden.c_lflag &= !libc::ECHO;
        if unsafe { libc::tcsetattr(descriptor, libc::TCSAFLUSH, &hidden) } != 0 {
            return Err(CliError::new(
                "INTERACTIVE_TTY_REQUIRED",
                "无法关闭密码回显",
                4,
            ));
        }
        struct RestoreTerminal {
            descriptor: std::os::fd::RawFd,
            settings: libc::termios,
        }
        impl Drop for RestoreTerminal {
            fn drop(&mut self) {
                unsafe {
                    libc::tcsetattr(self.descriptor, libc::TCSAFLUSH, &self.settings);
                }
                PASSWORD_TTY.store(-1, std::sync::atomic::Ordering::SeqCst);
                let settings = PASSWORD_SETTINGS
                    .swap(std::ptr::null_mut(), std::sync::atomic::Ordering::SeqCst);
                if !settings.is_null() {
                    unsafe {
                        drop(Box::from_raw(settings));
                    }
                }
            }
        }
        let restore = RestoreTerminal {
            descriptor,
            settings: original,
        };
        write!(terminal, "{label}: ")
            .and_then(|_| terminal.flush())
            .map_err(anyhow::Error::from)
            .map_err(CliError::from)?;
        let mut password = String::new();
        let read_result = io::BufReader::new(&mut terminal).read_line(&mut password);
        drop(restore);
        writeln!(terminal)
            .map_err(anyhow::Error::from)
            .map_err(CliError::from)?;
        read_result
            .map_err(anyhow::Error::from)
            .map_err(CliError::from)?;
        if password.ends_with('\n') {
            password.pop();
        }
        if password.ends_with('\r') {
            password.pop();
        }
        if password.is_empty() {
            return Err(CliError::new("EMPTY_PASSWORD", "密码不能为空", 2));
        }
        Ok(password)
    }
    #[cfg(windows)]
    {
        let handle = unsafe { GetStdHandle(-10) };
        let mut original = 0;
        if handle.is_null() || unsafe { GetConsoleMode(handle, &mut original) } == 0 {
            return Err(CliError::new(
                "INTERACTIVE_TTY_REQUIRED",
                "密码必须在本机交互终端输入",
                4,
            ));
        }
        install_password_console_signal_handler(handle, original)?;
        if unsafe { SetConsoleMode(handle, original & !0x0004) } == 0 {
            unsafe {
                SetConsoleCtrlHandler(Some(restore_password_console_on_signal), 0);
            }
            PASSWORD_CONSOLE.store(std::ptr::null_mut(), std::sync::atomic::Ordering::SeqCst);
            return Err(CliError::new(
                "INTERACTIVE_TTY_REQUIRED",
                "无法关闭控制台密码回显",
                4,
            ));
        }
        struct RestoreConsole(*mut std::ffi::c_void, u32);
        impl Drop for RestoreConsole {
            fn drop(&mut self) {
                unsafe {
                    SetConsoleMode(self.0, self.1);
                    SetConsoleCtrlHandler(Some(restore_password_console_on_signal), 0);
                }
                PASSWORD_CONSOLE.store(std::ptr::null_mut(), std::sync::atomic::Ordering::SeqCst);
            }
        }
        let restore = RestoreConsole(handle, original);
        eprint!("{label}: ");
        io::stderr()
            .flush()
            .map_err(anyhow::Error::from)
            .map_err(CliError::from)?;
        let mut password = String::new();
        let result = io::stdin().read_line(&mut password);
        drop(restore);
        eprintln!();
        result
            .map_err(anyhow::Error::from)
            .map_err(CliError::from)?;
        while password.ends_with(['\r', '\n']) {
            password.pop();
        }
        if password.is_empty() {
            return Err(CliError::new("EMPTY_PASSWORD", "密码不能为空", 2));
        }
        Ok(password)
    }
}

fn log_query(filters: &LogFilters) -> LogQuery {
    let now = netmate_ipc::now();
    LogQuery {
        cursor: filters.cursor.clone(),
        limit: filters.limit,
        level: filters
            .level
            .map(LogLevel::as_str)
            .unwrap_or_default()
            .into(),
        source: filters.source.clone().unwrap_or_default(),
        keyword: filters.keyword.clone().unwrap_or_default(),
        start_time: filters
            .since
            .map(|since| now.saturating_sub(since.as_millis().min(u64::MAX as u128) as u64)),
        end_time: None,
    }
}

fn parse_duration(value: &str) -> Result<Duration, String> {
    let (number, unit) = value.split_at(
        value
            .find(|character: char| !character.is_ascii_digit())
            .unwrap_or(value.len()),
    );
    let number = number
        .parse::<u64>()
        .map_err(|_| "使用如 30m、24h 或 7d 的时间格式".to_owned())?;
    let seconds = match unit {
        "s" => number,
        "m" => number.saturating_mul(60),
        "h" => number.saturating_mul(3600),
        "d" => number.saturating_mul(86_400),
        _ => return Err("使用如 30m、24h 或 7d 的时间格式".into()),
    };
    Ok(Duration::from_secs(seconds))
}

fn new_id(prefix: &str) -> String {
    static SEQUENCE: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    format!(
        "{prefix}-{}-{}",
        netmate_ipc::now(),
        SEQUENCE.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    )
}

fn find_by_id<'a>(config: &'a Value, field: &str, id: &str) -> Result<&'a Value, CliError> {
    config[field]
        .as_array()
        .and_then(|items| items.iter().find(|item| item["id"] == id))
        .ok_or_else(|| {
            not_found(
                if field == "accounts" {
                    "账号"
                } else {
                    "WiFi 规则"
                },
                id,
            )
        })
}

fn find_by_id_mut<'a>(
    config: &'a mut Value,
    field: &str,
    id: &str,
) -> Result<&'a mut Value, CliError> {
    if let Some(items) = config[field].as_array_mut()
        && let Some(index) = items.iter().position(|item| item["id"] == id)
    {
        return Ok(&mut items[index]);
    }
    Err(not_found(
        if field == "accounts" {
            "账号"
        } else {
            "WiFi 规则"
        },
        id,
    ))
}

fn lookup_path<'a>(value: &'a Value, path: &str) -> Option<&'a Value> {
    path.trim_start_matches('.')
        .split('.')
        .filter(|part| !part.is_empty())
        .try_fold(value, |current, part| match current {
            Value::Array(items) => part
                .parse::<usize>()
                .ok()
                .and_then(|index| items.get(index)),
            _ => current.get(part),
        })
}

fn get_mut_path<'a>(mut value: &'a mut Value, path: &[String]) -> Option<&'a mut Value> {
    for part in path {
        value = value.get_mut(part)?;
    }
    Some(value)
}

fn invalid_path(path: &str) -> CliError {
    CliError::new("UNKNOWN_FIELD", format!("配置中不存在路径 `{path}`"), 2)
}

fn invalid_config(field: &str) -> CliError {
    CliError::new("INVALID_CONFIG", format!("公开配置字段 `{field}` 无效"), 5)
}

fn not_found(kind: &str, id: &str) -> CliError {
    CliError::new("NOT_FOUND", format!("未找到{kind} `{id}`"), 2)
}

fn command_schema(command: &clap::Command) -> Value {
    let args = command.get_arguments().map(|argument| {
        let help = argument.get_help().map(ToString::to_string);
        json!({
            "name": argument.get_id().as_str(),
            "long": argument.get_long(),
            "short": argument.get_short().map(|short| short.to_string()),
            "required": argument.is_required_set(),
            "positional": argument.get_index().is_some(),
            "action": format!("{:?}", argument.get_action()),
            "possibleValues": argument.get_possible_values().iter().map(|value| value.get_name()).collect::<Vec<_>>(),
            "help": help
        })
    }).collect::<Vec<_>>();
    let subcommands = command
        .get_subcommands()
        .filter(|child| !child.is_hide_set())
        .map(command_schema)
        .collect::<Vec<_>>();
    json!({"name": command.get_name(), "about": command.get_about().map(ToString::to_string), "arguments": args, "subcommands": subcommands})
}

fn print_success(json_output: bool, cli: &Cli, value: &Value) {
    if json_output {
        println!("{}", json!({"ok": true, "data": value}));
    } else {
        println!(
            "{}",
            sanitize_terminal(&text_result(cli.command.as_ref(), value))
        );
    }
}

fn print_error(json_output: bool, error: CliError) {
    if json_output {
        let mut detail = json!({"code": error.code, "message": error.message});
        if let Some(hint) = error.hint {
            detail["hint"] = json!(hint);
        }
        eprintln!("{}", json!({"ok": false, "error": detail}));
    } else {
        eprintln!("{} [{}]", sanitize_terminal(&error.message), error.code);
        if let Some(hint) = error.hint {
            eprintln!("提示：{}", sanitize_terminal(&hint));
        }
    }
}

fn sanitize_terminal(value: &str) -> String {
    value
        .chars()
        .map(|character| {
            if character.is_control() {
                '�'
            } else {
                character
            }
        })
        .collect()
}

fn text_result(command: Option<&Commands>, value: &Value) -> String {
    match command {
        Some(Commands::Status)
        | Some(Commands::Agent {
            command: AgentCommands::Status,
        }) => {
            if value["running"] == false {
                return "NetMate 后台未运行".into();
            }
            let snapshot = &value["snapshot"];
            format!(
                "后台运行中 · {} · SSID: {} · IPv4: {} · 互联网: {}",
                snapshot["phase"].as_str().unwrap_or("unknown"),
                display_value(&snapshot["network"]["ssid"]),
                display_value(&snapshot["network"]["ipv4"]),
                if snapshot["internetReachable"] == true {
                    "可达"
                } else {
                    "未确认"
                }
            )
        }
        Some(Commands::Doctor) => format!(
            "诊断：{}",
            if value["healthy"] == true {
                "已完成"
            } else {
                "发现需检查的问题"
            }
        ),
        Some(Commands::Logs {
            command: LogsCommands::List(_),
        }) => {
            let entries = value["entries"].as_array().cloned().unwrap_or_default();
            if entries.is_empty() {
                return "没有符合条件的日志".into();
            }
            entries
                .iter()
                .map(|entry| serde_json::to_string(entry).unwrap_or_else(|_| "{}".into()))
                .collect::<Vec<_>>()
                .join("\n")
        }
        Some(Commands::Account {
            command: AccountCommands::List,
        }) => value["accounts"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|account| {
                format!(
                    "{}  {}  密码已设置：{}",
                    account["id"].as_str().unwrap_or(""),
                    account["username"].as_str().unwrap_or(""),
                    account["hasPassword"].as_bool().unwrap_or(false)
                )
            })
            .collect::<Vec<_>>()
            .join("\n"),
        Some(Commands::Wifi {
            command: WifiCommands::List,
        }) => value["rules"]
            .as_array()
            .into_iter()
            .flatten()
            .map(|rule| {
                format!(
                    "{}  {}  优先级 {}  密码已设置：{}",
                    rule["id"].as_str().unwrap_or(""),
                    rule["ssid"].as_str().unwrap_or(""),
                    rule["priority"],
                    rule["hasPassword"].as_bool().unwrap_or(false)
                )
            })
            .collect::<Vec<_>>()
            .join("\n"),
        _ if value["accounts"].is_array() && value["wifiRules"].is_array() => {
            format!("配置已保存（版本 {}）", value["revision"])
        }
        _ if value["opened"] == true => "已打开 NetMate 界面".into(),
        _ if value["action"].is_string() => format!(
            "后台{}",
            if value["running"] == true {
                "已启动"
            } else {
                "已停止"
            }
        ),
        _ if value["path"].is_string() => {
            format!("已导出到 {}", value["path"].as_str().unwrap_or(""))
        }
        _ if value.is_boolean() && value == true => "操作成功".into(),
        _ => serde_json::to_string_pretty(value).unwrap_or_else(|_| value.to_string()),
    }
}

fn display_value(value: &Value) -> &str {
    value
        .as_str()
        .filter(|value| !value.is_empty())
        .unwrap_or("无")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn schema_contains_command_descriptions_and_supported_options() {
        let schema = command_schema(&Cli::command());
        let commands = schema["subcommands"].as_array().unwrap();
        assert!(commands.iter().any(|command| command["name"] == "account"));
        assert!(commands.iter().any(|command| command["name"] == "logs"));
        assert!(serde_json::to_string(&schema).is_ok());
    }

    #[test]
    fn parser_rejects_secrets_in_arguments_and_requires_danger_confirmation() {
        assert!(
            Cli::try_parse_from([
                "netmate-cli",
                "account",
                "add",
                "--username",
                "student",
                "--password",
                "cleartext"
            ])
            .is_err()
        );
        let cli = Cli::try_parse_from(["netmate-cli", "logs", "clear"]).unwrap();
        assert!(!cli.yes);
        let confirmed = Cli::try_parse_from(["netmate-cli", "--yes", "logs", "clear"]).unwrap();
        assert!(confirmed.yes);
    }

    #[test]
    fn duration_filters_accept_supported_units_and_reject_ambiguous_values() {
        assert_eq!(parse_duration("24h").unwrap(), Duration::from_secs(86_400));
        assert_eq!(parse_duration("7d").unwrap(), Duration::from_secs(604_800));
        assert!(parse_duration("last week").is_err());
    }

    #[test]
    fn public_config_path_lookup_supports_nested_fields() {
        let config = json!({"settings": {"notificationSettings": {"wifiDisconnected": true}}});
        assert_eq!(
            lookup_path(&config, "settings.notificationSettings.wifiDisconnected"),
            Some(&Value::Bool(true))
        );
        assert!(lookup_path(&config, "settings.unknown").is_none());
        let account = json!({"accounts": [{"username": "student"}]});
        assert_eq!(
            lookup_path(&account, "accounts.0.username").and_then(Value::as_str),
            Some("student")
        );
    }
}
