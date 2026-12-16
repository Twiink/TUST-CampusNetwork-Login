use anyhow::Context;
use clap::{Args, CommandFactory, Parser, Subcommand, ValueEnum};
use netmate_ipc::{
    Command as IpcCommand, LogQuery, Network, WifiRule, ipc,
    protocol::{CommandError, LOGOUT_INCOMPLETE},
};
use serde_json::{Value, json};
use std::{
    io::{self, IsTerminal, Write},
    process::ExitCode,
    time::Duration,
};
use tokio::io::AsyncReadExt;

#[cfg(unix)]
use std::io::BufRead;

#[cfg(unix)]
const PASSWORD_SIGNALS: [libc::c_int; 3] = [libc::SIGINT, libc::SIGTERM, libc::SIGHUP];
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
    let console = PASSWORD_CONSOLE.load(std::sync::atomic::Ordering::Acquire);
    let mode = PASSWORD_CONSOLE_MODE.load(std::sync::atomic::Ordering::Acquire);
    if !console.is_null() {
        unsafe {
            SetConsoleMode(console, mode);
        }
    }
    unsafe { ExitProcess(130) }
}

#[cfg(unix)]
unsafe extern "C" fn restore_password_terminal_on_signal(signal: libc::c_int) {
    let descriptor = PASSWORD_TTY.load(std::sync::atomic::Ordering::Acquire);
    let settings = PASSWORD_SETTINGS.load(std::sync::atomic::Ordering::Acquire);
    if descriptor >= 0 && !settings.is_null() {
        unsafe {
            libc::tcsetattr(descriptor, libc::TCSAFLUSH, &*settings);
        }
    }
    unsafe { libc::_exit(128 + signal) }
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
        #[arg(long, default_value_t = 10, value_parser = clap::value_parser!(u8).range(1..=99))]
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
    #[command(about = "提交连接到指定 WiFi 规则的异步请求")]
    Connect { id: String },
    #[command(about = "移除 WiFi 规则")]
    Remove { id: String },
}

#[derive(Args)]
#[command(group(clap::ArgGroup::new("password_change").args(["set_password", "clear_password"]).multiple(false)))]
#[command(group(clap::ArgGroup::new("security_change").args(["security", "clear_security"]).multiple(false)))]
#[command(group(clap::ArgGroup::new("bssid_change").args(["bssid", "clear_bssid"]).multiple(false)))]
#[command(group(clap::ArgGroup::new("account_ids_change").args(["account_ids", "clear_account_ids"]).multiple(false)))]
struct WifiUpdate {
    id: String,
    #[arg(long)]
    ssid: Option<String>,
    #[arg(long, value_parser = clap::value_parser!(u8).range(1..=99))]
    priority: Option<u8>,
    #[arg(long, action = clap::ArgAction::Set)]
    auto_connect: Option<bool>,
    #[arg(long, action = clap::ArgAction::Set)]
    requires_auth: Option<bool>,
    #[arg(long)]
    security: Option<String>,
    #[arg(long, conflicts_with = "set_password")]
    clear_security: bool,
    #[arg(long)]
    bssid: Option<String>,
    #[arg(long)]
    clear_bssid: bool,
    #[arg(long = "account-id", num_args = 1..)]
    account_ids: Option<Vec<String>>,
    #[arg(long, help = "清空此规则关联的账号列表，回退使用当前默认账号")]
    clear_account_ids: bool,
    #[arg(long, help = "交互输入新 WiFi 密码，替换已保存的密码")]
    set_password: bool,
    #[arg(long, help = "删除此规则已保存的 WiFi 密码")]
    clear_password: bool,
}

#[derive(Subcommand)]
enum LogsCommands {
    #[command(about = "查询一页筛选后的日志")]
    List(LogsListArgs),
    #[command(about = "导出筛选后的日志；会替换上次导出文件")]
    Export(LogsExportArgs),
    #[command(about = "清空日志历史")]
    Clear,
}

#[derive(Args, Clone)]
struct LogFilterBase {
    #[arg(long)]
    level: Option<LogLevel>,
    #[arg(long)]
    source: Option<String>,
    #[arg(long)]
    keyword: Option<String>,
    #[arg(long, value_parser = parse_duration)]
    since: Option<Duration>,
}

#[derive(Args, Clone)]
struct LogsListArgs {
    #[command(flatten)]
    filter: LogFilterBase,
    #[arg(long)]
    cursor: Option<String>,
    #[arg(long, default_value_t = 200, value_parser = clap::value_parser!(u32).range(1..=200))]
    limit: u32,
}

#[derive(Args, Clone)]
struct LogsExportArgs {
    #[command(flatten)]
    filter: LogFilterBase,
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

#[derive(Debug)]
struct CliError {
    code: &'static str,
    message: String,
    hint: Option<String>,
    details: Option<Value>,
    exit: u8,
}

impl CliError {
    fn new(code: &'static str, message: impl Into<String>, exit: u8) -> Self {
        Self {
            code,
            message: message.into(),
            hint: None,
            details: None,
            exit,
        }
    }

    fn hint(mut self, hint: impl Into<String>) -> Self {
        self.hint = Some(hint.into());
        self
    }

    fn backend(error: &anyhow::Error) -> Self {
        if error
            .downcast_ref::<CommandError>()
            .is_some_and(|error| error.code == LOGOUT_INCOMPLETE)
        {
            let mut result = Self::new(LOGOUT_INCOMPLETE, error.to_string(), 6)
                .hint("自动认证已暂停。可查询当前状态，确认是否需要重试门户注销");
            result.details = Some(json!({"paused": true, "logoutConfirmed": false}));
            result
        } else if is_backend_unavailable(error) {
            Self::new("BACKEND_UNAVAILABLE", "NetMate 后台未运行", 3)
                .hint("运行 `netmate-cli agent start` 后重试；启动可能触发自动连接")
        } else if is_backend_timeout(error) {
            Self::new("BACKEND_TIMEOUT", "等待 NetMate 后台响应超时", 6)
                .hint("如果刚执行了修改，先确认实际状态再决定是否重试")
        } else {
            let text = error.to_string();
            let (code, hint) = if text.contains("配置已变化") {
                ("CONFIG_CONFLICT", "重新读取配置并重试修改")
            } else if text.contains("系统凭据") || text.contains("钥匙串") {
                ("CREDENTIAL_STORE_ERROR", "检查系统凭据存储是否已解锁")
            } else if text.contains("日志已清空") {
                ("LOG_CURSOR_EXPIRED", "移除 --cursor 并重新查询")
            } else if is_config_validation_error(&text) {
                ("CONFIG_INVALID", "检查公开配置字段和值")
            } else {
                ("BACKEND_ERROR", "读取诊断信息后重试")
            };
            Self::new(code, text, 6).hint(hint)
        }
    }
}

fn is_backend_unavailable(error: &anyhow::Error) -> bool {
    has_io_error_kind(
        error,
        &[io::ErrorKind::NotFound, io::ErrorKind::ConnectionRefused],
    )
}

fn is_backend_timeout(error: &anyhow::Error) -> bool {
    has_io_error_kind(error, &[io::ErrorKind::TimedOut])
}

fn has_io_error_kind(error: &anyhow::Error, kinds: &[io::ErrorKind]) -> bool {
    error.chain().any(|cause| {
        cause
            .downcast_ref::<io::Error>()
            .is_some_and(|error| kinds.contains(&error.kind()))
    })
}

fn is_config_validation_error(text: &str) -> bool {
    [
        "配置",
        "检测与恢复参数无效",
        "认证服务器地址无效",
        "当前账号不存在",
        "密码值无效",
        "密码操作无效",
        "invalid type:",
        "missing field",
        "unknown variant",
    ]
    .iter()
    .any(|needle| text.contains(needle))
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
        Schema => Ok(cli_schema()),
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
                let already_running = status().await?["running"] == true;
                if !already_running {
                    confirm(cli, "启动 NetMate 后台；启动时可能自动连接 WiFi")?;
                    start_agent_process(true).await?;
                }
                Ok(
                    json!({"running": true, "action": if already_running {"already_running"} else {"started"}, "startupMayConnect": !already_running}),
                )
            }
            AgentCommands::Stop => {
                confirm(cli, "退出 NetMate 后台，停止自动认证和网络恢复")?;
                request(IpcCommand::Quit).await?;
                wait_for_agent_stop(async || ipc::connect().await.map(drop)).await?;
                Ok(json!({"running": false, "action": "stopped"}))
            }
        },
        Ui { command } => match command {
            UiCommands::Open => {
                if status().await?["running"] == true {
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
            request(IpcCommand::Login).await?;
            Ok(json!({"accepted": true, "action": "login_started"}))
        }
        Logout => {
            confirm(cli, "注销当前门户会话并暂停自动认证")?;
            request(IpcCommand::Logout).await?;
            Ok(json!({"paused": true, "logoutConfirmed": true}))
        }
        Retry => {
            confirm(cli, "立即启动网络恢复，可能切换 WiFi 或重新认证")?;
            request(IpcCommand::Retry).await?;
            Ok(json!({"accepted": true, "action": "retry_started"}))
        }
        StopRecovery => request(IpcCommand::StopRecovery).await,
        Update { command } => update_command(command, cli).await,
        Settings { command } => settings_command(command, cli).await,
    }
}

async fn status() -> Result<Value, CliError> {
    match request_with_deadline(IpcCommand::Snapshot).await {
        Ok(snapshot) => Ok(json!({"running": true, "snapshot": snapshot})),
        Err(error) if is_backend_unavailable(&error) => Ok(json!({
            "running": false,
            "hint": "运行 `netmate-cli agent start` 后重试；启动可能触发自动连接"
        })),
        Err(error) => Err(CliError::backend(&error)),
    }
}

fn best_matching_rule<'a>(rules: &'a [WifiRule], network: &Network) -> Option<&'a WifiRule> {
    rules
        .iter()
        .filter(|rule| network.matches(rule))
        .max_by_key(|rule| usize::from(rule.bssid.is_some()) + usize::from(rule.security.is_some()))
}

fn evaluate_doctor(snapshot: &Value, config: &Value) -> Value {
    let current_id = config["currentAccountId"].as_str();
    let accounts_slice = config["accounts"]
        .as_array()
        .map(Vec::as_slice)
        .unwrap_or(&[]);
    let current_account = current_id.and_then(|id| {
        accounts_slice
            .iter()
            .find(|account| account["id"].as_str() == Some(id))
    });
    let has_current = current_account.is_some();
    let wifi_rules: Vec<WifiRule> =
        serde_json::from_value(config["wifiRules"].clone()).unwrap_or_default();
    let network: Network = serde_json::from_value(snapshot["network"].clone()).unwrap_or_default();
    let matched_rule = best_matching_rule(&wifi_rules, &network);
    let candidate_accounts: Vec<&Value> = matched_rule
        .map(|rule| {
            rule.linked_account_ids
                .iter()
                .filter_map(|id| {
                    accounts_slice
                        .iter()
                        .find(|account| account["id"].as_str() == Some(id.as_str()))
                })
                .collect::<Vec<_>>()
        })
        .filter(|linked| !linked.is_empty())
        .unwrap_or_else(|| current_account.into_iter().collect());
    let has_usable_account = !candidate_accounts.is_empty();
    let usable_account_has_password = candidate_accounts
        .iter()
        .any(|account| account["hasPassword"].as_bool() == Some(true));
    let rules = wifi_rules.len();
    let accounts = accounts_slice.len();

    let mut checks = vec![json!({"name": "backend", "status": "ok", "detail": "后台正在运行"})];
    if network.connected() {
        checks.push(json!({"name": "network", "status": "ok", "detail": snapshot["network"]}));
    } else {
        checks.push(
            json!({"name": "network", "status": "error", "detail": "当前没有可用 IPv4 地址"}),
        );
    }
    if snapshot["internetReachable"] == true && snapshot["phase"] != "offline" {
        checks.push(json!({"name": "internet", "status": "ok", "detail": "互联网可达"}));
    } else {
        checks
            .push(json!({"name": "internet", "status": "error", "detail": "后台未确认互联网可达"}));
    }
    if snapshot["requiresAuth"].as_bool() == Some(true) && !has_usable_account {
        checks.push(json!({"name": "account", "status": "error", "detail": "当前网络需要认证，但未配置可用账号或 WiFi 规则"}));
    } else if snapshot["requiresAuth"].as_bool() == Some(true) && !usable_account_has_password {
        checks.push(json!({"name": "account", "status": "error", "detail": "当前网络需要认证，但可用账号尚未设置密码"}));
    } else {
        checks.push(json!({
            "name": "configuration",
            "status": "ok",
            "detail": {
                "accountCount": accounts,
                "wifiRuleCount": rules,
                "currentAccountConfigured": has_current,
                "matchedRuleId": matched_rule.map(|rule| rule.id.as_str()),
                "usableAccountHasPassword": usable_account_has_password
            }
        }));
    }
    if snapshot["paused"].as_bool() == Some(true) {
        checks.push(
            json!({"name": "automatic_auth", "status": "warning", "detail": "自动认证已暂停"}),
        );
    }
    if matches!(snapshot["phase"].as_str(), Some("failed" | "cooldown")) {
        checks.push(json!({"name": "recovery", "status": "error", "detail": snapshot["message"]}));
    }
    if snapshot["monitorDegraded"].as_bool() == Some(true) {
        checks.push(json!({"name": "network_monitor", "status": "warning", "detail": "系统网络事件监听降级，后台正在使用兜底检查"}));
    }
    let healthy = checks.iter().all(|check| check["status"] != "error");
    json!({"healthy": healthy, "checks": checks, "snapshot": snapshot})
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
    Ok(evaluate_doctor(&snapshot, &config))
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
            let mut config = request(IpcCommand::Config).await?;
            let existing = find_by_id(&config, "accounts", &update.id)?;
            let server_changed = update
                .server_url
                .as_ref()
                .is_some_and(|url| existing["serverUrl"] != url.as_str());
            if server_changed && update.clear_password {
                confirm(cli, "更改认证服务器地址并删除此账号的系统凭据")?;
            } else if server_changed {
                let action = if existing["hasPassword"] == true && !update.set_password {
                    "更改认证服务器地址，后续认证将向新地址提交此账号已保存的凭据"
                } else {
                    "更改此账号后续认证使用的服务器地址"
                };
                confirm(cli, action)?;
            } else if update.clear_password {
                confirm(cli, "删除此账号的系统凭据")?;
            }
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
                if update.clear_password
                    || update.clear_security
                    || update.clear_bssid
                    || update.clear_account_ids
                {
                    "修改 WiFi 规则并清除已保存的凭据、关联账号或匹配条件"
                } else {
                    "修改可能影响自动连接、认证或网络选择的 WiFi 规则"
                },
            )?;
            let mut config = request(IpcCommand::Config).await?;
            let existing = find_by_id(&config, "wifiRules", &update.id)?;
            if update.clear_security
                && !update.clear_password
                && existing["hasPassword"].as_bool() == Some(true)
            {
                return Err(CliError::new(
                    "INVALID_ARGUMENT",
                    "此规则已保存 WiFi 密码，不能在保留密码时清除安全类型",
                    2,
                )
                .hint("如需转为开放网络，请同时添加 `--clear-password`"));
            }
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
            if update.clear_account_ids {
                rule["linkedAccountIds"] = json!([]);
            }
            if let Some(value) = password {
                if rule["security"].is_null()
                    || rule["security"].as_str().is_some_and(str::is_empty)
                {
                    rule["security"] = json!("WPA2");
                }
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
            Ok(json!({
                "accepted": true,
                "action": "connect_started",
                "ruleId": id,
                "ssid": ssid
            }))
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
        LogsCommands::List(args) => request(IpcCommand::Logs(list_log_query(args))).await,
        LogsCommands::Export(args) => {
            confirm(cli, "导出日志并替换旧日志导出文件")?;
            request(IpcCommand::ExportLogs {
                query: export_log_query(args),
                format: args.format.as_str().into(),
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

fn normalize_setting_path(key: &str) -> Vec<String> {
    let mut path = key
        .trim_start_matches('.')
        .split('.')
        .map(str::to_owned)
        .collect::<Vec<_>>();
    if path.first().is_some_and(|root| root == "settings") {
        path.remove(0);
    }
    path
}

fn apply_setting_value(target: &mut Value, value: Value, key: &str) -> Result<(), CliError> {
    if let Value::Object(existing) = target {
        let Value::Object(patch) = value else {
            return Err(CliError::new(
                "INVALID_SETTING",
                format!("设置 `{key}` 必须是 JSON 对象"),
                2,
            ));
        };
        if patch.is_empty() {
            return Err(CliError::new(
                "INVALID_SETTING",
                format!("设置 `{key}` 至少需要包含一个有效子字段"),
                2,
            ));
        }
        for field in patch.keys() {
            if !existing.contains_key(field) {
                return Err(invalid_path(&format!("{key}.{field}")));
            }
        }
        for (field, field_value) in patch {
            existing.insert(field, field_value);
        }
    } else {
        *target = value;
    }
    Ok(())
}

async fn settings_command(command: &SettingsCommands, cli: &Cli) -> Result<Value, CliError> {
    match command {
        SettingsCommands::List => {
            let config = request(IpcCommand::Config).await?;
            Ok(config["settings"].clone())
        }
        SettingsCommands::Get { key } => {
            let path = normalize_setting_path(key);
            if path.is_empty() || path.iter().any(|part| part.is_empty()) {
                return Err(invalid_path(key));
            }
            let config = request(IpcCommand::Config).await?;
            lookup_segments(&config["settings"], &path)
                .cloned()
                .ok_or_else(|| invalid_path(key))
        }
        SettingsCommands::Set { key, value } => {
            let path = normalize_setting_path(key);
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
                    "autoLaunch",
                    "enableHeartbeat",
                    "autoReconnect",
                    "startupAutoConnect",
                    "keepCurrentConnection",
                ]
                .contains(&part.as_str())
            }) {
                confirm(
                    cli,
                    &format!("修改可能影响开机自启、联网或自动恢复的设置 `{key}`"),
                )?;
            }
            let value = serde_json::from_str(value).unwrap_or(Value::String(value.clone()));
            let mut config = request(IpcCommand::Config).await?;
            let target =
                get_mut_path(&mut config["settings"], &path).ok_or_else(|| invalid_path(key))?;
            apply_setting_value(target, value, key)?;
            save_config(config).await
        }
    }
}

async fn save_config(config: Value) -> Result<Value, CliError> {
    request(IpcCommand::SaveConfig(config)).await
}

async fn request(command: IpcCommand) -> Result<Value, CliError> {
    request_with_deadline(command)
        .await
        .map_err(|error| CliError::backend(&error))
}

async fn request_with_deadline(command: IpcCommand) -> anyhow::Result<Value> {
    let seconds = match command {
        // 扫描、远程请求、磁盘写入和系统凭据交互可能需要更久。
        IpcCommand::Scan
        | IpcCommand::SaveConfig(_)
        | IpcCommand::Login
        | IpcCommand::Logout
        | IpcCommand::ClearLogs
        | IpcCommand::ExportLogs { .. }
        | IpcCommand::UpdateCheck
        | IpcCommand::UpdateInstall => 60,
        _ => 5,
    };
    tokio::time::timeout(Duration::from_secs(seconds), ipc::request(command))
        .await
        .map_err(|_| io::Error::new(io::ErrorKind::TimedOut, "等待后台响应超时"))?
}

async fn wait_for_agent_stop(
    mut probe: impl AsyncFnMut() -> anyhow::Result<()>,
) -> Result<(), CliError> {
    let wait = async {
        loop {
            match probe().await {
                Err(error) if is_backend_unavailable(&error) => return Ok(()),
                // Unix 套接字可能在 connect 期间关闭。继续探测，直到端点确实不可用。
                Err(error) if has_io_error_kind(&error, &[io::ErrorKind::ConnectionReset]) => {}
                Err(error) => return Err(CliError::backend(&error)),
                Ok(()) => {}
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    };
    tokio::time::timeout(Duration::from_secs(3), wait)
        .await
        .unwrap_or_else(|_| {
            Err(CliError::new(
                "BACKEND_STOP_TIMEOUT",
                "已发送退出请求，但 NetMate 后台尚未完全停止",
                6,
            )
            .hint("稍后运行 `netmate-cli status --json` 确认后台状态"))
        })
}

async fn start_agent_process(background: bool) -> Result<(), CliError> {
    let executable = std::env::current_exe()
        .map_err(anyhow::Error::from)
        .map_err(CliError::from)?;
    let executable = std::fs::canonicalize(&executable).unwrap_or(executable);
    let agent = executable.with_file_name(if cfg!(windows) {
        "netmate-agent.exe"
    } else {
        "netmate-agent"
    });
    let mut command = tokio::process::Command::new(&agent);
    if background {
        command.arg("--background");
    }
    #[cfg(unix)]
    unsafe {
        command.pre_exec(|| {
            let _ = libc::setsid();
            Ok(())
        });
    }
    #[cfg(windows)]
    {
        const DETACHED_PROCESS: u32 = 0x0000_0008;
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
        command.creation_flags(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP);
    }
    let mut child = command
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::piped())
        .spawn()
        .with_context(|| format!("无法启动 NetMate 后台：{}", agent.display()))
        .map_err(CliError::from)?;
    let wait = async {
        loop {
            if ipc::request(IpcCommand::Snapshot).await.is_ok() {
                return Ok(());
            }
            if let Ok(Some(exit_status)) = child.try_wait() {
                let mut detail = String::new();
                if let Some(stderr) = child.stderr.take() {
                    let mut buffer = Vec::new();
                    let _ = stderr.take(4096).read_to_end(&mut buffer).await;
                    detail = String::from_utf8_lossy(&buffer).trim().to_owned();
                }
                let message = if detail.is_empty() {
                    format!("NetMate 后台提前退出（{exit_status}）")
                } else {
                    format!("NetMate 后台启动失败：{detail}")
                };
                return Err(CliError::new("BACKEND_START_FAILED", message, 3)
                    .hint("检查系统凭据存储、配置文件和 NetMate 日志"));
            }
            tokio::time::sleep(Duration::from_millis(100)).await;
        }
    };
    tokio::time::timeout(Duration::from_secs(6), wait)
        .await
        .unwrap_or_else(|_| {
            Err(
                CliError::new("BACKEND_START_FAILED", "等待 NetMate 后台启动超时", 3)
                    .hint("检查系统凭据存储和 NetMate 日志；后台启动可能触发自动连接"),
            )
        })
}

fn confirm(cli: &Cli, action: &str) -> Result<(), CliError> {
    if cli.yes {
        return Ok(());
    }
    if !io::stdin().is_terminal() || !io::stderr().is_terminal() {
        return Err(
            CliError::new("CONFIRMATION_REQUIRED", format!("需要确认：{action}"), 4)
                .hint("先向用户说明影响并取得确认，再添加 `--yes` 执行"),
        );
    }
    eprint!("{}。继续？[y/N] ", sanitize_inline(action));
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
        if !io::stdin().is_terminal() || !io::stderr().is_terminal() {
            return Err(CliError::new(
                "INTERACTIVE_TTY_REQUIRED",
                "密码必须在本机交互终端输入",
                4,
            ));
        }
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
        struct RestoreTerminal {
            descriptor: std::os::fd::RawFd,
            settings: libc::termios,
            echo_disabled: bool,
            previous_actions: Vec<(libc::c_int, libc::sigaction)>,
        }
        impl Drop for RestoreTerminal {
            fn drop(&mut self) {
                if self.echo_disabled {
                    unsafe {
                        libc::tcsetattr(self.descriptor, libc::TCSAFLUSH, &self.settings);
                    }
                }
                for (signal, previous) in &self.previous_actions {
                    unsafe {
                        libc::sigaction(*signal, previous, std::ptr::null_mut());
                    }
                }
                PASSWORD_TTY.store(-1, std::sync::atomic::Ordering::Release);
                let settings = PASSWORD_SETTINGS
                    .swap(std::ptr::null_mut(), std::sync::atomic::Ordering::AcqRel);
                if !settings.is_null() {
                    unsafe {
                        drop(Box::from_raw(settings));
                    }
                }
            }
        }
        let settings = Box::into_raw(Box::new(original));
        PASSWORD_SETTINGS.store(settings, std::sync::atomic::Ordering::Release);
        PASSWORD_TTY.store(descriptor, std::sync::atomic::Ordering::Release);
        let mut restore = RestoreTerminal {
            descriptor,
            settings: original,
            echo_disabled: false,
            previous_actions: Vec::with_capacity(PASSWORD_SIGNALS.len()),
        };
        unsafe {
            let mut action = std::mem::zeroed::<libc::sigaction>();
            action.sa_sigaction = restore_password_terminal_on_signal as *const () as usize;
            action.sa_flags = 0;
            libc::sigemptyset(&mut action.sa_mask);
            for signal in PASSWORD_SIGNALS {
                let mut previous = std::mem::zeroed::<libc::sigaction>();
                if libc::sigaction(signal, &action, &mut previous) != 0 {
                    return Err(CliError::new(
                        "TERMINAL_ERROR",
                        "无法安装密码输入的终端恢复处理器",
                        1,
                    ));
                }
                restore.previous_actions.push((signal, previous));
            }
        }
        let mut hidden = original;
        hidden.c_lflag &= !libc::ECHO;
        if unsafe { libc::tcsetattr(descriptor, libc::TCSAFLUSH, &hidden) } != 0 {
            return Err(CliError::new(
                "INTERACTIVE_TTY_REQUIRED",
                "无法关闭密码回显",
                4,
            ));
        }
        restore.echo_disabled = true;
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
        if !io::stdin().is_terminal() || !io::stderr().is_terminal() {
            return Err(CliError::new(
                "INTERACTIVE_TTY_REQUIRED",
                "密码必须在本机交互终端输入",
                4,
            ));
        }
        let handle = unsafe { GetStdHandle(-10) };
        let invalid_handle = (-1isize) as *mut std::ffi::c_void;
        let mut original = 0;
        if handle.is_null()
            || handle == invalid_handle
            || unsafe { GetConsoleMode(handle, &mut original) } == 0
        {
            return Err(CliError::new(
                "INTERACTIVE_TTY_REQUIRED",
                "密码必须在本机交互终端输入",
                4,
            ));
        }
        struct RestoreConsole {
            handle: *mut std::ffi::c_void,
            original: u32,
            handler_installed: bool,
            echo_disabled: bool,
        }
        impl Drop for RestoreConsole {
            fn drop(&mut self) {
                if self.echo_disabled {
                    unsafe {
                        SetConsoleMode(self.handle, self.original);
                    }
                }
                if self.handler_installed {
                    unsafe {
                        SetConsoleCtrlHandler(Some(restore_password_console_on_signal), 0);
                    }
                }
                PASSWORD_CONSOLE.store(std::ptr::null_mut(), std::sync::atomic::Ordering::Release);
            }
        }
        PASSWORD_CONSOLE_MODE.store(original, std::sync::atomic::Ordering::Release);
        PASSWORD_CONSOLE.store(handle, std::sync::atomic::Ordering::Release);
        let mut restore = RestoreConsole {
            handle,
            original,
            handler_installed: false,
            echo_disabled: false,
        };
        if unsafe { SetConsoleCtrlHandler(Some(restore_password_console_on_signal), 1) } == 0 {
            return Err(CliError::new(
                "TERMINAL_ERROR",
                "无法安装密码输入的终端恢复处理器",
                1,
            ));
        }
        restore.handler_installed = true;
        if unsafe { SetConsoleMode(handle, original & !0x0004) } == 0 {
            return Err(CliError::new(
                "INTERACTIVE_TTY_REQUIRED",
                "无法关闭控制台密码回显",
                4,
            ));
        }
        restore.echo_disabled = true;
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

fn base_log_query(filter: &LogFilterBase) -> LogQuery {
    let now = netmate_ipc::now();
    LogQuery {
        cursor: None,
        limit: 200,
        level: filter
            .level
            .map(LogLevel::as_str)
            .unwrap_or_default()
            .into(),
        source: filter.source.clone().unwrap_or_default(),
        keyword: filter.keyword.clone().unwrap_or_default(),
        start_time: filter
            .since
            .map(|since| now.saturating_sub(since.as_millis().min(u64::MAX as u128) as u64)),
        end_time: None,
    }
}

fn list_log_query(args: &LogsListArgs) -> LogQuery {
    let mut query = base_log_query(&args.filter);
    query.cursor = args.cursor.clone();
    query.limit = args.limit;
    query
}

fn export_log_query(args: &LogsExportArgs) -> LogQuery {
    base_log_query(&args.filter)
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
    let segments = path
        .trim_start_matches('.')
        .split('.')
        .filter(|part| !part.is_empty())
        .map(str::to_owned)
        .collect::<Vec<_>>();
    lookup_segments(value, &segments)
}

fn lookup_segments<'a>(value: &'a Value, segments: &[String]) -> Option<&'a Value> {
    segments
        .iter()
        .try_fold(value, |current, part| match current {
            Value::Array(items) => part
                .parse::<usize>()
                .ok()
                .and_then(|index| items.get(index)),
            _ => current.get(part.as_str()),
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

fn cli_schema() -> Value {
    let mut root = Cli::command();
    root.build();
    json!({
        "schemaVersion": 1,
        "program": "netmate-cli",
        "version": env!("CARGO_PKG_VERSION"),
        "commands": command_schema(&root)
    })
}

fn command_schema(command: &clap::Command) -> Value {
    let args = command
        .get_arguments()
        .map(|argument| {
            let help = argument.get_help().map(ToString::to_string);
            json!({
                "name": argument.get_id().as_str(),
                "long": argument.get_long(),
                "short": argument.get_short().map(|short| short.to_string()),
                "required": argument.is_required_set(),
                "positional": argument.is_positional(),
                "index": argument.get_index(),
                "action": format!("{:?}", argument.get_action()),
                "possibleValues": argument.get_possible_values().iter()
                    .filter(|_| argument.get_action().takes_values())
                    .map(|value| value.get_name()).collect::<Vec<_>>(),
                "help": help
            })
        })
        .collect::<Vec<_>>();
    let subcommands = command
        .get_subcommands()
        .filter(|child| !child.is_hide_set() && child.get_name() != "help")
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
        if let Some(details) = error.details {
            detail["details"] = details;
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
            if character == '\n' || character == '\t' || !character.is_control() {
                character
            } else {
                '\u{fffd}'
            }
        })
        .collect()
}

fn sanitize_inline(value: &str) -> String {
    value
        .chars()
        .map(|character| {
            if character.is_control() {
                '\u{fffd}'
            } else {
                character
            }
        })
        .collect()
}

fn format_doctor_text(value: &Value) -> String {
    let checks = value["checks"].as_array().map(Vec::as_slice).unwrap_or(&[]);
    let has_warning = checks.iter().any(|check| check["status"] == "warning");
    let header = if value["healthy"] == true {
        if has_warning {
            "诊断：基本正常（存在警告）"
        } else {
            "诊断：正常"
        }
    } else {
        "诊断：发现需检查的问题"
    };
    let mut lines = vec![header.to_owned()];
    for check in checks {
        let status = check["status"].as_str().unwrap_or("unknown");
        let name = check["name"].as_str().unwrap_or("unknown");
        let detail = match &check["detail"] {
            Value::String(text) => text.clone(),
            other => serde_json::to_string(other).unwrap_or_else(|_| other.to_string()),
        };
        lines.push(format!("- [{status}] {name}: {detail}"));
    }
    if let Some(hint) = value["hint"].as_str() {
        lines.push(format!("提示：{hint}"));
    }
    lines.join("\n")
}

fn text_result(command: Option<&Commands>, value: &Value) -> String {
    let pretty_json = || serde_json::to_string_pretty(value).unwrap_or_else(|_| value.to_string());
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
        Some(Commands::Doctor) => format_doctor_text(value),
        Some(Commands::Config { .. })
        | Some(Commands::Settings {
            command: SettingsCommands::Get { .. } | SettingsCommands::List,
        }) => pretty_json(),
        Some(Commands::Login | Commands::Retry) => {
            let task = if matches!(command, Some(Commands::Login)) {
                "校园网认证"
            } else {
                "网络恢复"
            };
            format!("已提交{task}请求。请运行 `netmate-cli status` 查看结果")
        }
        Some(Commands::Logout) => "已注销门户会话，自动认证已暂停".into(),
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
        Some(Commands::Wifi {
            command: WifiCommands::Connect { .. },
        }) => format!(
            "已提交连接到 WiFi 规则 {} ({}) 的请求；请通过 `netmate-cli status` 查看连接结果",
            value["ruleId"].as_str().unwrap_or(""),
            value["ssid"].as_str().unwrap_or("")
        ),
        _ if value["accounts"].is_array() && value["wifiRules"].is_array() => {
            format!("配置已保存（版本 {}）", value["revision"])
        }
        _ if value["opened"] == true => "已打开 NetMate 界面".into(),
        _ if value["action"].is_string() => match value["action"].as_str() {
            Some("already_running") => "后台已在运行".into(),
            Some("started") => "后台已启动".into(),
            Some("stopped") => "后台已停止".into(),
            _ => pretty_json(),
        },
        _ if value["path"].is_string() => {
            format!("已导出到 {}", value["path"].as_str().unwrap_or(""))
        }
        _ if value.is_boolean() && value == true => "操作成功".into(),
        _ => pretty_json(),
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
        let document = cli_schema();
        let schema = &document["commands"];
        let commands = schema["subcommands"].as_array().unwrap();
        assert!(commands.iter().any(|command| command["name"] == "account"));
        assert!(commands.iter().any(|command| command["name"] == "logs"));
        let settings = commands
            .iter()
            .find(|command| command["name"] == "settings")
            .unwrap();
        let set = settings["subcommands"]
            .as_array()
            .unwrap()
            .iter()
            .find(|command| command["name"] == "set")
            .unwrap();
        let args = set["arguments"].as_array().unwrap();
        let positional = args
            .iter()
            .filter(|arg| arg["positional"] == true)
            .map(|arg| {
                (
                    arg["name"].as_str().unwrap(),
                    arg["index"].as_u64().unwrap(),
                )
            })
            .collect::<Vec<_>>();
        assert_eq!(positional, [("key", 1), ("value", 2)]);
        let yes = args.iter().find(|arg| arg["long"] == "yes").unwrap();
        assert_eq!(yes["positional"], false);
        assert_eq!(yes["possibleValues"], json!([]));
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

    #[test]
    fn terminal_sanitization_preserves_newlines_and_escapes_control_sequences() {
        let text = "line1\n\tline2\x1b[31mred\r";
        assert_eq!(
            sanitize_terminal(text),
            "line1\n\tline2\u{fffd}[31mred\u{fffd}"
        );
        assert_eq!(sanitize_inline("a\nb\x1b"), "a\u{fffd}b\u{fffd}");
    }

    #[test]
    fn logs_list_and_export_expose_only_effective_options() {
        assert!(Cli::try_parse_from(["netmate-cli", "logs", "list", "--format", "text"]).is_err());
        assert!(Cli::try_parse_from(["netmate-cli", "logs", "export", "--limit", "10"]).is_err());
        assert!(Cli::try_parse_from(["netmate-cli", "logs", "export", "--cursor", "abc"]).is_err());
        assert!(Cli::try_parse_from(["netmate-cli", "logs", "list", "--limit", "10"]).is_ok());
        assert!(Cli::try_parse_from(["netmate-cli", "logs", "export", "--format", "text"]).is_ok());
    }

    #[test]
    fn wifi_cli_validates_priority_clear_account_ids_and_security_password_conflicts() {
        assert!(
            Cli::try_parse_from(["netmate-cli", "wifi", "add", "TUST", "--priority", "0"]).is_err()
        );
        assert!(
            Cli::try_parse_from(["netmate-cli", "wifi", "add", "TUST", "--priority", "100"])
                .is_err()
        );
        assert!(
            Cli::try_parse_from(["netmate-cli", "wifi", "update", "w1", "--clear-account-ids"])
                .is_ok()
        );
        assert!(
            Cli::try_parse_from([
                "netmate-cli",
                "wifi",
                "update",
                "w1",
                "--clear-account-ids",
                "--account-id",
                "a1"
            ])
            .is_err()
        );
        assert!(
            Cli::try_parse_from([
                "netmate-cli",
                "wifi",
                "update",
                "w1",
                "--set-password",
                "--clear-security"
            ])
            .is_err()
        );
    }

    #[test]
    fn settings_path_normalization_and_object_merge_protect_nested_fields() {
        assert_eq!(
            normalize_setting_path("settings.heartbeatIntervalSeconds"),
            vec!["heartbeatIntervalSeconds"]
        );
        assert_eq!(
            normalize_setting_path("notificationSettings.wifiDisconnected"),
            vec!["notificationSettings", "wifiDisconnected"]
        );
        let mut target = json!({"wifiDisconnected": true, "reconnectFailed": true});
        apply_setting_value(
            &mut target,
            json!({"wifiDisconnected": false}),
            "notificationSettings",
        )
        .unwrap();
        assert_eq!(target["wifiDisconnected"], json!(false));
        assert_eq!(target["reconnectFailed"], json!(true));
        assert!(
            apply_setting_value(
                &mut target,
                json!({"unknownField": false}),
                "notificationSettings"
            )
            .is_err()
        );
    }

    #[test]
    fn doctor_checks_specific_rule_password_presence_and_failed_phase() {
        let snapshot = json!({
            "phase": "failed",
            "message": "认证失败",
            "requiresAuth": true,
            "internetReachable": false,
            "network": {
                "ssid": "TUST",
                "bssid": "AA:BB:CC:DD:EE:FF",
                "security": "WPA2",
                "ipv4": "10.1.2.3"
            }
        });
        let config = json!({
            "currentAccountId": "a1",
            "accounts": [
                {"id": "a1", "hasPassword": true},
                {"id": "a2", "hasPassword": false}
            ],
            "wifiRules": [
                {"id": "generic", "ssid": "TUST", "linkedAccountIds": ["a1"]},
                {"id": "specific", "ssid": "TUST", "bssid": "aa:bb:cc:dd:ee:ff", "linkedAccountIds": ["a2"]}
            ]
        });
        let report = evaluate_doctor(&snapshot, &config);
        assert_eq!(report["healthy"], json!(false));
        let checks = report["checks"].as_array().unwrap();
        assert!(
            checks
                .iter()
                .any(|c| c["name"] == "account" && c["status"] == "error")
        );
        assert!(
            checks
                .iter()
                .any(|c| c["name"] == "recovery" && c["status"] == "error")
        );
        let rendered = format_doctor_text(&report);
        assert!(rendered.contains("[error] account:"));
        assert!(rendered.contains("[error] recovery:"));
    }

    #[test]
    fn backend_error_classification_distinguishes_timeout_and_validation() {
        let timeout_err: anyhow::Error = io::Error::new(io::ErrorKind::TimedOut, "timeout").into();
        assert!(!is_backend_unavailable(&timeout_err));
        assert_eq!(CliError::backend(&timeout_err).code, "BACKEND_TIMEOUT");

        for msg in [
            "检测与恢复参数无效",
            "认证服务器地址无效",
            "当前账号不存在",
            "invalid type: string \"abc\", expected u64",
        ] {
            let err = anyhow::anyhow!(msg);
            assert_eq!(CliError::backend(&err).code, "CONFIG_INVALID");
        }
    }

    #[test]
    fn agent_stop_waits_for_the_endpoint_to_close_after_a_connection_reset() {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_time()
            .build()
            .unwrap();
        let mut probes = [
            Err(io::Error::from(io::ErrorKind::ConnectionReset).into()),
            Ok(()),
            Err(io::Error::from(io::ErrorKind::NotFound).into()),
        ]
        .into_iter();
        runtime
            .block_on(wait_for_agent_stop(async || probes.next().unwrap()))
            .unwrap();
        assert_eq!(probes.len(), 0);
    }
}
