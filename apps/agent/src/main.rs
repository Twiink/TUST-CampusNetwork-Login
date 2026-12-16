#![cfg_attr(target_os = "windows", windows_subsystem = "windows")]
//! NetMate 桌面后台代理。
//!
//! Windows、macOS、Linux 的配置、凭据、认证、日志和更新都由本进程持有。
//! UI 进程是可丢弃的：关闭窗口不能中断恢复轮次或心跳，这也是托盘/菜单栏
//! 能在无窗口时继续工作的前提。
//!
//! 进程内有三类执行区域：
//! - `tokio::select!` 主循环：串行处理会改变配置或认证状态的命令；
//! - 有上限的工作任务：扫描、日志和更新等耗时操作；
//! - 每轮恢复任务：通过 `watch` 通道发布快照，完成后把会话状态交回主循环。
//!
//! 整个程序是单实例的。Unix 上先用建议锁保护 socket；拿不到锁就说明已有
//! 后台在服务 UI，新进程应立即退出，不能再打开第二份日志库或配置。

mod integration;
mod logging;
mod platform;
mod tray;
#[cfg(target_os = "windows")]
mod win_tray;
use anyhow::Result;
use netmate_core::{
    ipc,
    journal::Journal,
    model::*,
    protocol::*,
    recovery::{Recovery, Trigger, Wifi},
    store::{Store, SystemSecrets, data_dir},
};
use serde_json::{Value, json};
use std::{
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::sync::{Semaphore, mpsc, oneshot, watch};
/// 一条来自 IPC 连接的命令，以及用于回传结果的 oneshot 通道。
///
/// `reply` 只发送一次；连接任务等待它并写回响应，主循环本身不直接持有 socket。
struct Call {
    command: Command,
    reply: oneshot::Sender<Result<Value>>,
}
/// 一轮恢复任务。
///
/// 任务结束时把 `Recovery` 引擎一并返回，主循环即可保留 session、离线计数
/// 和 PortalPool，不必为每轮重新建立连接池或丢失认证上下文。
type Job = tokio::task::JoinHandle<(Recovery<platform::Platform>, Result<()>)>;

fn main() {
    let runtime = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .max_blocking_threads(16)
        .build()
        .expect("runtime");
    if let Err(error) = runtime.block_on(run()) {
        eprintln!(
            "NetMate: {}",
            netmate_core::journal::redact(&error.to_string())
        );
        std::process::exit(1)
    }
}

/// 创建 Tokio 运行时之后的进程入口。
///
/// 参数分发顺序很重要：
/// 1. `--version` 和 macOS 更新辅助模式必须在没有后台时也能工作；
/// 2. `--request`/`--status` 是一次性 IPC 客户端，不能变成服务器；
/// 3. `--background` 若发现已有后台，应立即返回，避免重复实例；
/// 4. 只有以上都没有命中，当前进程才获取监听器并成为真正的后台。
async fn run() -> Result<()> {
    let args: Vec<_> = std::env::args().collect();
    if args.get(1).is_some_and(|value| value == "--version") {
        println!(
            "NetMate {}{}",
            env!("CARGO_PKG_VERSION"),
            if cfg!(feature = "test-driver") {
                " [controlled OS adapter]"
            } else {
                ""
            }
        );
        return Ok(());
    }
    #[cfg(target_os = "macos")]
    if args.get(1).is_some_and(|s| s == "--apply-update") {
        return integration::apply_update(&args);
    }
    if args
        .get(1)
        .is_some_and(|a| a == "--request" || a == "--status")
    {
        let command = if args[1] == "--status" {
            Command::Snapshot
        } else {
            serde_json::from_str(
                args.get(2)
                    .ok_or_else(|| anyhow::anyhow!("missing command"))?,
            )?
        };
        println!("{}", ipc::request(command).await?);
        return Ok(());
    }
    if ipc::request(if args.iter().any(|a| a == "--background") {
        Command::Snapshot
    } else {
        Command::OpenUi
    })
    .await
    .is_ok()
    {
        return Ok(());
    }

    // 走到这里，当前进程就是唯一后台。先绑定监听器再加载存储，
    // 这样第二个实例不可能在发现自己重复之前修改配置或日志。
    let listener = ipc::Listener::bind()?;
    let directory = data_dir()?;
    let store = Arc::new(Store::new(&directory, Box::new(SystemSecrets))?);
    let mut config = store.load()?;
    let platform = Arc::new(platform::Platform::new().await?);
    let journal = Arc::new(Mutex::new(Journal::open(&directory.join("logs-v1.db"))?));
    journal.lock().unwrap().append(
        "info",
        "agent",
        &format!("NetMate 原生后台启动（v{}）", env!("CARGO_PKG_VERSION")),
        json!({
            "version": env!("CARGO_PKG_VERSION"),
            "accounts": config.accounts.len(),
            "wifiRules": config.wifi_rules.len(),
            "enableHeartbeat": config.settings.enable_heartbeat,
            "heartbeatIntervalSeconds": config.settings.heartbeat_interval_seconds,
            "autoReconnect": config.settings.auto_reconnect,
        }),
    )?;
    let (calls, mut requests) = mpsc::channel::<Call>(16);
    // `watch` 只保留最新快照。慢 UI 可以跳过中间状态，
    // 恢复任务不会因为某个窗口没读完而阻塞。
    let (state, receiver) = watch::channel(Snapshot::default());
    let logs = logging::Sink::new(journal.clone(), state.clone());
    let log_tracker = Arc::new(Mutex::new(logging::LogTracker::default()));
    let mut last_notice_state = Snapshot::default();
    let mut notice_id = 0;
    let (events, mut changes) = mpsc::channel::<()>(1);
    let background = args.iter().any(|a| a == "--background");
    let ui_ready = Arc::new(tokio::sync::Notify::new());
    // 平台事件只是提示，不是事实：系统监听可能漏事件，也可能直接退出。
    // 监听失败时标记 monitor_degraded，并每 15 秒重试；主循环在降级期间
    // 会根据界面是否可见，收紧兜底轮询间隔。
    let event_task = {
        let platform = platform.clone();
        let events = events.clone();
        let state = state.clone();
        let wait_ui = !background && cfg!(target_os = "macos");
        let ui_ready = ui_ready.clone();
        tokio::spawn(async move {
            if wait_ui {
                // macOS 的 `platform.watch()` 会拉起第二个 Swift/AppKit 进程（netmate-host）。
                // 延后到主窗口完成首帧渲染或超时后再启动，避免与 `netmate-ui` 竞争首帧冷启动资源。
                let _ =
                    tokio::time::timeout(Duration::from_millis(1500), ui_ready.notified()).await;
            }
            loop {
                if platform.watch(events.clone()).await.is_err() {
                    state.send_modify(|s| {
                        s.monitor_degraded = true;
                        s.sequence += 1;
                    });
                    let _ = events.try_send(());
                }
                tokio::time::sleep(Duration::from_secs(15)).await;
                let _ = events.try_send(());
            }
        })
    };
    // IPC 服务：将长连接 `subscribe` 与普通 RPC 命令分离限流，避免多窗口订阅
    // 占满并发许可后阻塞普通命令。普通命令转发给主循环串行处理，避免配置竞态。
    let server = {
        let calls = calls.clone();
        let receiver = receiver.clone();
        tokio::spawn(async move {
            let cmd_permits = Arc::new(Semaphore::new(16));
            let sub_permits = Arc::new(Semaphore::new(8));
            loop {
                let permit = cmd_permits.clone().acquire_owned().await.unwrap();
                let mut stream = match listener.accept().await {
                    Ok(s) => s,
                    Err(_) => {
                        tokio::time::sleep(Duration::from_millis(100)).await;
                        continue;
                    }
                };
                let calls = calls.clone();
                let mut state = receiver.clone();
                let sub_permits = sub_permits.clone();
                tokio::spawn(async move {
                    let action = async {
                        let request: Request = tokio::time::timeout(
                            Duration::from_secs(10),
                            ipc::read_frame(&mut stream),
                        )
                        .await??;
                        if request.version != VERSION {
                            ipc::write_frame(
                                &mut stream,
                                &Response::from_result(
                                    request.id,
                                    Err(anyhow::anyhow!("协议版本不一致")),
                                ),
                            )
                            .await?;
                            return Ok::<(), anyhow::Error>(());
                        }
                        if matches!(request.command, Command::Subscribe) {
                            drop(permit);
                            let Ok(_sub_permit) = sub_permits.try_acquire_owned() else {
                                ipc::write_frame(
                                    &mut stream,
                                    &Response::from_result(
                                        request.id,
                                        Err(anyhow::anyhow!("订阅连接数已达上限")),
                                    ),
                                )
                                .await?;
                                return Ok(());
                            };
                            let initial = serde_json::to_value(state.borrow_and_update().clone())?;
                            ipc::write_frame(
                                &mut stream,
                                &Response::from_result(request.id, Ok(initial)),
                            )
                            .await?;
                            loop {
                                use tokio::io::AsyncReadExt;
                                tokio::select! {_=stream.read_u8()=>break,changed=state.changed()=>{if changed.is_err(){break}let snapshot=serde_json::to_value(state.borrow_and_update().clone())?;tokio::time::timeout(Duration::from_secs(5),ipc::write_frame(&mut stream,&Response::from_result(request.id,Ok(snapshot)))).await??;}}
                            }
                        } else {
                            let _cmd_permit = permit;
                            let (tx, rx) = oneshot::channel();
                            calls
                                .send(Call {
                                    command: request.command,
                                    reply: tx,
                                })
                                .await?;
                            let response = rx.await?;
                            ipc::write_frame(
                                &mut stream,
                                &Response::from_result(request.id, response),
                            )
                            .await?;
                        }
                        Ok(())
                    };
                    let _: Result<()> = action.await;
                });
            }
        })
    };
    let tray_task = tray::start(calls.clone(), receiver.clone());
    let mut ui: Option<tokio::process::Child> = None;
    if !background {
        ui = Some(integration::open_ui()?);
    }
    let mut session = None;
    let portals = Arc::new(netmate_core::auth::PortalPool::default());
    let mut offline_streak = 0;
    let mut job: Option<Job> = None;
    let mut next_check = tokio::time::Instant::now();
    let mut started = false;
    let mut network_dirty = false;
    let mut suspended = false;
    let mut update_at = tokio::time::Instant::now() + Duration::from_secs(30);
    let available = Arc::new(Mutex::new(None::<netmate_core::update::Release>));
    let mut operations = tokio::task::JoinSet::new();
    {
        let platform = platform.clone();
        let auto_launch = config.settings.auto_launch;
        let logs = logs.clone();
        operations.spawn(async move {
            match tokio::task::spawn_blocking(move || platform.autostart(auto_launch)).await {
                Ok(Ok(())) => {}
                Ok(Err(error)) => logs.write("warn", &format!("开机自启配置同步失败：{error}")),
                Err(error) => logs.write("warn", &format!("开机自启配置同步失败：{error}")),
            }
        });
    }
    let scan_gate = Arc::new(Semaphore::new(1));
    let update_gate = Arc::new(Semaphore::new(1));
    let journal_gate = Arc::new(Semaphore::new(1));
    let progress = Arc::new(std::sync::atomic::AtomicU64::new(0));
    let mut update_error: Option<String> = None;
    let mut download: Option<tokio::task::JoinHandle<Result<()>>> = None;
    let mut update_file = directory.join(if cfg!(windows) {
        "update.exe"
    } else if cfg!(target_os = "macos") {
        "update.zip"
    } else {
        "update.pkg"
    });

    // 主事件循环。只有这里能修改权威 `config` 和启停恢复任务；
    // 扫描/日志/更新等工作线程只能通过通道回传结果，不能直接改状态。
    loop {
        tokio::select! {
             _=operations.join_next(),if !operations.is_empty()=>{},
             _=tokio::signal::ctrl_c()=>break,
             result=async{match &mut job{Some(handle)=>Some(handle.await),None=>std::future::pending().await}}=>{
              job=None;
              // 恢复任务运行期间可能收到系统网络事件。任务结束后立即再检查一次，
              // 否则网络已经变化却要等到下一次心跳才被发现。
              if network_dirty{network_dirty=false;next_check=tokio::time::Instant::now()+Duration::from_millis(200);}
              if let Some(Ok((engine,result)))=result{
               let prev_streak = offline_streak;
               session=engine.session;offline_streak=engine.offline_streak;let mut final_state=engine.state;
               if let Err(error)=result{
                final_state.phase="failed".into();
                final_state.message=netmate_core::journal::redact(&error.to_string());
                logs.record(
                    "error",
                    "network",
                    &format!("网络恢复异常 · {}", final_state.message),
                    json!({
                        "phase": final_state.phase,
                        "error": final_state.message,
                        "network": logging::network_data(&final_state.network),
                    }),
                );
                let mut tracker = log_tracker.lock().unwrap();
                tracker.phase = final_state.phase.clone();
                tracker.message = final_state.message.clone();
               } else if offline_streak > prev_streak
                && offline_streak < config.settings.heartbeat_failure_threshold
               {
                logs.record(
                    "warn",
                    "heartbeat",
                    &format!(
                        "心跳外网探测失败（连续 {}/{} 次）· {}",
                        offline_streak,
                        config.settings.heartbeat_failure_threshold,
                        logging::network_brief(&final_state.network),
                    ),
                    json!({
                        "offlineStreak": offline_streak,
                        "threshold": config.settings.heartbeat_failure_threshold,
                       "network": logging::network_data(&final_state.network),
                   }),
               );
               }
               if final_state.phase=="network-changed"{next_check=tokio::time::Instant::now()+Duration::from_millis(200);}
               if let Some(deadline)=final_state.next_retry_at{next_check=next_check.min(tokio::time::Instant::now()+Duration::from_millis(deadline.saturating_sub(now())));}
               let settings=&config.settings;
               let flags = &settings.notification_settings;
               let same = last_notice_state.network.key() == final_state.network.key();
               let notice = if final_state.phase=="online" && (!same || !last_notice_state.internet_reachable) && (if same && final_state.authenticated {flags.auth_recovered}else{flags.reconnect_success}) {Some("网络已恢复")}
                else if matches!(final_state.phase.as_str(), "failed"|"cooldown") && last_notice_state.phase!=final_state.phase && flags.reconnect_failed {Some("网络恢复失败")}
                else if last_notice_state.network.connected() && !final_state.network.connected() && flags.wifi_disconnected {Some("WiFi 已断开")}
                else {None};
               final_state.notification=state.borrow().notification.clone();
               if let Some(title)=notice {notice_id+=1;platform.notify(title,&final_state.message).await;final_state.notification=Some(Notification{id:notice_id,title:title.into(),message:final_state.message.clone()});}
               last_notice_state=final_state.clone();
               final_state.log_revision=state.borrow().log_revision;
               final_state.monitor_degraded=state.borrow().monitor_degraded;final_state.next_heartbeat_at=state.borrow().next_heartbeat_at;final_state.sequence=state.borrow().sequence+1;state.send_replace(final_state);
              }
             },
             Some(_)=changes.recv()=>{
        #[cfg(target_os="linux")] {suspended=platform.suspended();}
        // 休眠会取消当前恢复轮次并把调度器停到很远的未来；唤醒事件到达后，
        // 事件任务会再发一次变更，主循环随即恢复正常检查。
        if suspended{if let Some(task)=job.take(){task.abort();}next_check=tokio::time::Instant::now()+Duration::from_secs(86400);logs.record("info","agent","系统进入休眠，暂停网络守护",Value::Null);state.send_modify(|s|{s.phase="suspended".into();s.sequence+=1;});continue;}
        // 如果恢复轮次进行中网络身份已经变化，先取消该任务，
        // 防止它把旧网络的门户结果发布到新网络上。
        if job.is_some() && !matches!(state.borrow().phase.as_str(),"connecting"|"awaiting-address")
            && let Ok(actual)=platform.snapshot().await && actual.key()!=state.borrow().network.key() {
                if let Some(task)=job.take(){task.abort();}
                session=None;offline_streak=0;
                logs.record(
                    "info",
                    "wifi",
                    &format!("检测到网络环境切换 · {}", logging::network_brief(&actual)),
                    json!({ "network": logging::network_data(&actual) }),
                );
                state.send_modify(|s|{s.network=actual;s.authenticated=false;s.internet_reachable=false;s.phase="network-changed".into();s.next_retry_at=None;s.sequence+=1;});
        }
        if job.is_none(){next_check=tokio::time::Instant::now()+Duration::from_millis(200)}else{network_dirty=true;}},
             _=tokio::time::sleep_until(next_check)=>{
              if suspended {
               next_check=tokio::time::Instant::now()+Duration::from_secs(86400);
               continue;
              }
              let snapshot=state.borrow().clone();let retry=snapshot.next_retry_at.is_some_and(|t|now()>=t);
              if job.is_none(){let trigger=if !started{Trigger::Startup}else if retry{Trigger::Retry}else{Trigger::Check};job=Some(start_job(platform.clone(),config.clone(),snapshot,(session.clone(),offline_streak,portals.clone()),trigger,state.clone(),logs.clone(),log_tracker.clone()));started=true;}
              let heartbeat=if config.settings.enable_heartbeat{config.settings.heartbeat_interval_seconds}else{86400};
              // 系统监听降级时，只有界面可见才用 2 秒短轮询；没有窗口时
              // 回到 15 秒，避免纯后台状态下的无谓唤醒。
              let fallback=if state.borrow().monitor_degraded{if ui.as_mut().is_some_and(|child|child.try_wait().ok().flatten().is_none()){2}else{15}}else{86400};
              let interval=heartbeat.min(fallback);
              next_check=tokio::time::Instant::now()+Duration::from_secs(interval);state.send_modify(|s|{s.next_heartbeat_at=if config.settings.enable_heartbeat{Some(now()+interval*1000)}else{None};});
             },
             _=tokio::time::sleep_until(update_at)=>{
              update_at=tokio::time::Instant::now()+Duration::from_secs(86400);
              if config.settings.auto_update{let available=available.clone();operations.spawn(async move{if let Ok(release)=check_for_update().await{*available.lock().unwrap()=release;}});}
             },
             Some(call)=requests.recv()=>{
              // 扫描/日志/更新移出主循环。每类任务各有一个信号量闸门，
              // 第二个并发请求会快速返回可读错误，而不是无限排队。
              if matches!(call.command,Command::Scan){
               if let Ok(permit)=scan_gate.clone().try_acquire_owned(){
                let platform=platform.clone();
                let logs=logs.clone();
                operations.spawn(async move{
                 let _permit=permit;
                 let result=platform.scan().await.and_then(|v|{
                  logs.record("info","wifi",&format!("完成附近 WiFi 扫描，发现 {} 个网络",v.len()),json!({"count":v.len()}));
                  serde_json::to_value(v).map_err(Into::into)
                 });
                 if let Err(ref err)=result{
                  logs.record("warn","wifi",&format!("扫描附近 WiFi 失败：{err}"),Value::Null);
                 }
                 let _=call.reply.send(result);
                });
               }else{let _=call.reply.send(Err(anyhow::anyhow!("WiFi 正在扫描")));}continue;
              }
              if matches!(call.command,Command::UpdateCheck){
               if let Ok(permit)=update_gate.clone().try_acquire_owned(){
                let available=available.clone();
                let logs=logs.clone();
                operations.spawn(async move{
                 let _permit=permit;
                 let result=check_for_update().await.map(|release|{
                  match &release {
                   Some(rel)=>logs.record("info","update",&format!("发现新版本 v{}",rel.version),json!({"version":rel.version})),
                   None=>logs.record("info","update","检查更新完成，当前已是最新版本",json!({"currentVersion":env!("CARGO_PKG_VERSION")})),
                  }
                  *available.lock().unwrap()=release.clone();
                  json!(release)
                 });
                 if let Err(ref err)=result{
                  logs.record("warn","update",&format!("检查更新失败：{err}"),Value::Null);
                 }
                 let _=call.reply.send(result);
                });
               }else{let _=call.reply.send(Err(anyhow::anyhow!("正在检查更新")));}continue;
              }
              if matches!(call.command,Command::Logs(_)|Command::ClearLogs|Command::ExportLogs{..}) {
               if let Ok(permit)=journal_gate.clone().try_acquire_owned(){let journal=journal.clone();let directory=directory.clone();let state=state.clone();operations.spawn(async move{let _permit=permit;let result=tokio::task::spawn_blocking(move||journal_request(call.command,&journal,&directory,&state)).await.unwrap_or_else(|error|Err(error.into()));let _=call.reply.send(result);});}
               else {let _=call.reply.send(Err(anyhow::anyhow!("日志操作进行中，请稍后重试")));}
               continue;
              }
              if matches!(call.command,Command::Logout) {
               if let Some(task)=job.take(){task.abort();}
               let mut next=config.clone();
               next.settings.auto_auth_paused=true;
               next.revision+=1;
               let copy=next.clone();
               let store_ref=store.clone();
               match tokio::task::spawn_blocking(move||store_ref.save(&copy)).await {
                Ok(Ok(())) => {
                 config=next;
                 let revision = config.revision;
                 // 保留最后一次确认的门户地址，供网络暂时中断后的注销重试使用。
                 let active_session = session.clone();
                 state.send_modify(|s| {
                     s.revision = revision;
                     s.paused = true;
                     s.next_retry_at = None;
                     s.phase = "paused".into();
                     s.message = "自动认证已暂停，正在注销门户会话".into();
                     s.sequence += 1;
                 });
                 let platform=platform.clone();
                 let portals=portals.clone();
                 let state=state.clone();
                 let logs=logs.clone();
                 let fallback_server = config.current_account_id.as_ref()
                     .and_then(|id| config.accounts.iter().find(|a| &a.id == id))
                     .map(|a| a.server_url.clone());
                 operations.spawn(async move {
                     let result: Result<()> = async {
                         let network = platform.snapshot().await?;
                         let server = active_session
                             .filter(|session| session.0 == network.key())
                             .map(|session| session.1)
                             .or(fallback_server)
                             .ok_or_else(|| anyhow::anyhow!("无法确定当前认证服务器"))?;
                         let logged_server = server.clone();
                         let logged_brief = logging::network_brief(&network);
                         let logged_network = logging::network_data(&network);
                         let outcome = portals.for_network(&network)?.logout(&server).await;
                         if outcome.is_ok() {
                             logs.record(
                                 "success",
                                 "auth",
                                 &format!("已手动注销校园网认证并暂停自动认证 · {logged_brief}"),
                                 json!({
                                     "serverUrl": logged_server,
                                     "network": logged_network,
                                 }),
                             );
                         }
                         outcome
                     }.await;
                     let message = match &result {
                         Ok(()) => "已注销门户会话，自动认证已暂停".to_owned(),
                         Err(error) => {
                             let reason = netmate_core::journal::redact(&error.to_string());
                             let message = format!("自动认证已暂停，门户注销未确认：{reason}");
                             logs.record(
                                 "warn",
                                 "auth",
                                 &format!("注销校园网认证失败：{reason}"),
                                 json!({ "logoutIncomplete": true }),
                             );
                             message
                         }
                     };
                     state.send_if_modified(|s| {
                         // 如果用户已重新登录，较早的注销响应不能改写新的状态。
                         if s.revision != revision || !s.paused {
                             return false;
                         }
                         if result.is_ok() {
                             s.authenticated = false;
                             s.internet_reachable = false;
                         }
                         s.message = message.clone();
                         s.sequence += 1;
                         true
                     });
                     let _ = call.reply.send(result.map(|()| json!(true)).map_err(|_| {
                         CommandError { code: LOGOUT_INCOMPLETE.into(), message }.into()
                     }));
                 });
                }
                Ok(Err(error)) => { let _=call.reply.send(Err(error)); }
                Err(error) => { let _=call.reply.send(Err(error.into())); }
               }
               continue;
              }
              let quitting=matches!(call.command,Command::Quit)||(!cfg!(target_os="linux")&&matches!(call.command,Command::UpdateInstall));
              let result:Result<Value>=async{match call.command {
               Command::UiReady{pid}=>{if std::env::var_os("NETMATE_PERF_READY").is_some(){netmate_core::store::atomic_write(&directory.join("ui-ready"),pid.to_string().as_bytes())?;}ui_ready.notify_one();Ok(json!(true))},
           Command::Snapshot|Command::Subscribe=>Ok(serde_json::to_value(state.borrow().clone())?),
               Command::Config=>Ok(config.public()),
               Command::SaveConfig(value)=>{
                let next=config.edit(value)?;let copy=next.clone();let store=store.clone();tokio::task::spawn_blocking(move||store.save(&copy)).await??;
                platform.autostart(next.settings.auto_launch)?;if next.settings.auto_update!=config.settings.auto_update{update_at=tokio::time::Instant::now()+Duration::from_secs(if next.settings.auto_update{30}else{86400});}config=next;
                logs.record(
                    "info",
                    "config",
                    &format!("配置已更新（版本 #{}）", config.revision),
                    json!({
                        "revision": config.revision,
                        "accounts": config.accounts.len(),
                        "wifiRules": config.wifi_rules.len(),
                        "enableHeartbeat": config.settings.enable_heartbeat,
                        "heartbeatIntervalSeconds": config.settings.heartbeat_interval_seconds,
                        "heartbeatFailureThreshold": config.settings.heartbeat_failure_threshold,
                        "autoReconnect": config.settings.auto_reconnect,
                        "autoAuthPaused": config.settings.auto_auth_paused,
                    }),
                );
                if let Some(task)=job.take(){task.abort();}
                if !suspended{next_check=tokio::time::Instant::now();}state.send_modify(|s|{s.revision=config.revision;s.paused=config.settings.auto_auth_paused;s.next_retry_at=None;s.sequence+=1;});Ok(config.public())
               },
               Command::Scan=>Ok(serde_json::to_value(platform.scan().await?)?),
               Command::Login|Command::Retry|Command::Connect{..}=>{
                if let Some(task)=job.take(){task.abort();}
                let trigger=match call.command {
                 Command::Login=>{
                  let mut next=config.clone();next.settings.auto_auth_paused=false;next.revision+=1;let copy=next.clone();let store=store.clone();tokio::task::spawn_blocking(move||store.save(&copy)).await??;config=next;state.send_modify(|s|{s.revision=config.revision;s.paused=false;s.sequence+=1;});
                  logs.record("info","auth","手动触发立即登录",Value::Null);
                  Trigger::Login
                 },
                 Command::Connect{id}=>{
                  let target=config.wifi_rules.iter().find(|r|r.id==id).map(|r|r.ssid.clone()).unwrap_or_else(||id.clone());
                  logs.record("info","wifi",&format!("手动触发切换连接 · {target}"),json!({"ruleId": id, "ssid": target}));
                  Trigger::Connect(id)
                 },
                 _=>{
                  logs.record("info","network","手动触发立即重试",Value::Null);
                  Trigger::Retry
                 }
                };
                job=Some(start_job(platform.clone(),config.clone(),state.borrow().clone(),(session.clone(),offline_streak,portals.clone()),trigger,state.clone(),logs.clone(),log_tracker.clone()));Ok(json!(true))
               },
               Command::StopRecovery=>{if let Some(task)=job.take(){task.abort();}logs.record("warn","network","已手动停止自动恢复",Value::Null);state.send_modify(|s|{s.phase="cancelled".into();s.message="自动恢复已停止".into();s.next_retry_at=None;s.sequence+=1;});Ok(json!(true))},
               Command::Logout=>unreachable!(),
               Command::Logs(_)|Command::ClearLogs|Command::ExportLogs{..}=>unreachable!(),
               Command::UpdateCheck=>unreachable!(),
               Command::UpdateStatus=>{if download.as_ref().is_some_and(|task|task.is_finished())&& let Some(task)=download.take(){match task.await{Ok(Ok(()))=>{},Ok(Err(error))=>update_error=Some(error.to_string()),Err(_)=>update_error=Some("下载已取消".into())}}Ok(json!({"state":if update_error.is_some(){"failed"}else if download.is_some(){"downloading"}else if update_file.exists(){"downloaded"}else{"idle"},"received":progress.load(std::sync::atomic::Ordering::Relaxed),"total":available.lock().unwrap().as_ref().map(|r|r.length),"error":update_error}))},
               Command::UpdateDownload=>{if download.as_ref().is_some_and(|j|!j.is_finished()){anyhow::bail!("正在下载")};let release=available.lock().unwrap().clone().ok_or_else(||anyhow::anyhow!("请先检查更新"))?;let extension=if cfg!(target_os="linux"){if release.url.split('?').next().unwrap_or("").ends_with(".rpm"){"rpm"}else{"deb"}}else if cfg!(windows){"exe"}else{"zip"};update_file=directory.join(format!("update.{extension}"));let path=update_file.clone();let progress=progress.clone();progress.store(0,std::sync::atomic::Ordering::Relaxed);update_error=None;download=Some(tokio::spawn(async move{release.download(&path,|n|{progress.store(n,std::sync::atomic::Ordering::Relaxed);}).await}));Ok(json!({"state":"downloading"}))},
               Command::UpdateCancel=>{if let Some(task)=download.take(){task.abort();}let _=std::fs::remove_file(update_file.with_extension("partial"));Ok(json!(true))},
               Command::UpdateInstall=>{let release=available.lock().unwrap().clone().ok_or_else(||anyhow::anyhow!("请先检查更新"))?;release.verify_file(&update_file)?;integration::install(&update_file,&release)?;Ok(json!(true))},
               Command::OpenUi=>{if ui.as_mut().is_none_or(|child|child.try_wait().ok().flatten().is_some()){ui=Some(integration::open_ui()?);}else{let mut activation=integration::open_ui()?;operations.spawn(async move{let _=activation.wait().await;});}Ok(json!(true))},
               Command::SystemSuspend(value)=>{suspended=value;if let Some(task)=job.take(){task.abort();}next_check=tokio::time::Instant::now()+Duration::from_secs(if value{86400}else{0});logs.record("info","agent",if value{"系统进入休眠，暂停网络守护"}else{"系统已唤醒，恢复网络检测"},Value::Null);state.send_modify(|s|{s.phase=if value{"suspended"}else{"checking"}.into();s.sequence+=1;});Ok(json!(true))},
               Command::NetworkChanged=>{let _=events.try_send(());Ok(json!(true))},
               Command::MonitorDegraded=>{state.send_modify(|s|{s.monitor_degraded=true;s.sequence+=1;});if !suspended{next_check=tokio::time::Instant::now();}Ok(json!(true))},
               Command::Quit=>{logs.record("info","agent","收到退出指令，正在停止 NetMate 后台",Value::Null);Ok(json!(true))},
              }}.await;let success=result.is_ok();let _=call.reply.send(result);if quitting&&success{state.send_modify(|s|{s.phase="exiting".into();s.sequence+=1;});tokio::time::sleep(Duration::from_millis(100)).await;break;}
             }
            }
    }
    if let Some(task) = job {
        task.abort();
    }
    if let Some(task) = download {
        task.abort();
    }
    if let Some(mut child) = ui {
        let _ = child.kill().await;
    }
    operations.abort_all();
    server.abort();
    event_task.abort();
    #[cfg(windows)]
    win_tray::shutdown();
    tray_task.abort();
    Ok(())
}
#[allow(clippy::too_many_arguments)]
fn start_job(
    platform: Arc<platform::Platform>,
    config: Config,
    snapshot: Snapshot,
    memory: (
        Option<(String, String)>,
        u32,
        Arc<netmate_core::auth::PortalPool>,
    ),
    trigger: Trigger,
    state: watch::Sender<Snapshot>,
    logs: logging::Sink,
    tracker: Arc<Mutex<logging::LogTracker>>,
) -> Job {
    let trigger_name = match &trigger {
        Trigger::Startup => "startup",
        Trigger::Check => "heartbeat",
        Trigger::Login => "manual-login",
        Trigger::Retry => "manual-retry",
        Trigger::Connect(_) => "manual-connect",
    };
    tokio::spawn(async move {
        let mut engine = Recovery::new(platform, config, snapshot);
        // 会话内存显式传入新任务；恢复引擎在本轮期间拥有它，
        // 结束后连同引擎一起返回主循环。
        engine.session = memory.0;
        engine.offline_streak = memory.1;
        engine.portals = memory.2;
        let result = engine
            .run(trigger, |snapshot| {
                // 跨轮次去重：稳态心跳无变化时不重复刷屏，仅在状态/网络/尝试变化时写入详细结构化日志。
                if let Some((level, source, message, data)) = tracker
                    .lock()
                    .unwrap()
                    .record_transition(snapshot, trigger_name)
                {
                    logs.record(level, source, &message, data);
                }
                let mut snapshot = snapshot.clone();
                snapshot.log_revision = state.borrow().log_revision;
                snapshot.notification = state.borrow().notification.clone();
                snapshot.next_heartbeat_at = state.borrow().next_heartbeat_at;
                snapshot.monitor_degraded = state.borrow().monitor_degraded;
                snapshot.sequence = state.borrow().sequence + 1;
                state.send_replace(snapshot);
            })
            .await;
        (engine, result)
    })
}

async fn check_for_update() -> Result<Option<netmate_core::update::Release>> {
    if cfg!(feature = "test-driver") {
        // 测试驱动使用确定的“已是最新版本”，避免依赖外部更新服务器。
        Ok(None)
    } else {
        netmate_core::update::check().await
    }
}

fn journal_request(
    command: Command,
    journal: &Mutex<Journal>,
    directory: &std::path::Path,
    state: &watch::Sender<Snapshot>,
) -> Result<Value> {
    let mut journal = journal.lock().unwrap();
    match command {
        Command::Logs(query) => journal.query(&query),
        Command::ClearLogs => {
            let generation = journal.clear()?;
            state.send_modify(|s| {
                s.log_revision += 1;
                s.sequence += 1;
            });
            Ok(json!(generation))
        }
        Command::ExportLogs { query, format } => {
            let path = logging::export(&journal, directory, &query, &format)?;
            Ok(json!({"path": path}))
        }
        _ => unreachable!(),
    }
}
