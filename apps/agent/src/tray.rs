//! 系统托盘前端。
//!
//! Linux 通过 `ksni` 使用 StatusNotifierItem；Windows 在 `win_tray.rs` 中使用
//! 原生 Win32 实现。托盘菜单动作会转换成普通代理命令，因此与 UI 请求走完全
//! 相同的校验、串行化和持久化路径。

use super::*;

#[cfg(target_os = "linux")]
pub(crate) const DESKTOP_ID: &str = "com.netmate.native.ui";

#[cfg(target_os = "linux")]
fn submit(calls: &mpsc::Sender<Call>, command: Command) {
    let (reply, _) = oneshot::channel();
    let _ = calls.try_send(Call { command, reply });
}
#[cfg(target_os = "linux")]
pub fn start(
    calls: mpsc::Sender<Call>,
    mut state: watch::Receiver<Snapshot>,
) -> tokio::task::JoinHandle<()> {
    use ksni::TrayMethods;
    struct Tray {
        calls: mpsc::Sender<Call>,
        online: bool,
    }
    impl ksni::Tray for Tray {
        fn id(&self) -> String {
            DESKTOP_ID.into()
        }
        fn title(&self) -> String {
            if self.online {
                "NetMate · 已联网"
            } else {
                "NetMate · 等待网络"
            }
            .into()
        }
        fn icon_name(&self) -> String {
            DESKTOP_ID.into()
        }
        fn tool_tip(&self) -> ksni::ToolTip {
            ksni::ToolTip {
                icon_name: self.icon_name(),
                title: self.title(),
                ..Default::default()
            }
        }
        fn activate(&mut self, _x: i32, _y: i32) {
            submit(&self.calls, Command::OpenUi);
        }
        fn menu(&self) -> Vec<ksni::MenuItem<Self>> {
            use ksni::menu::StandardItem;
            vec![
                StandardItem {
                    label: self.title(),
                    enabled: false,
                    ..Default::default()
                }
                .into(),
                ksni::MenuItem::Separator,
                StandardItem {
                    label: "打开 NetMate".into(),
                    activate: Box::new(|s: &mut Tray| submit(&s.calls, Command::OpenUi)),
                    ..Default::default()
                }
                .into(),
                StandardItem {
                    label: "立即登录".into(),
                    activate: Box::new(|s: &mut Tray| submit(&s.calls, Command::Login)),
                    ..Default::default()
                }
                .into(),
                StandardItem {
                    label: "注销并暂停认证".into(),
                    activate: Box::new(|s: &mut Tray| submit(&s.calls, Command::Logout)),
                    ..Default::default()
                }
                .into(),
                StandardItem {
                    label: "立即恢复网络".into(),
                    activate: Box::new(|s: &mut Tray| submit(&s.calls, Command::Retry)),
                    ..Default::default()
                }
                .into(),
                ksni::MenuItem::Separator,
                StandardItem {
                    label: "退出 NetMate".into(),
                    activate: Box::new(|s: &mut Tray| submit(&s.calls, Command::Quit)),
                    ..Default::default()
                }
                .into(),
            ]
        }
    }
    tokio::spawn(async move {
        let mut backoff = Duration::from_secs(2);
        loop {
            let online = state.borrow().internet_reachable;
            match (Tray {
                calls: calls.clone(),
                online,
            })
            .spawn()
            .await
            {
                Ok(handle) => {
                    while state.changed().await.is_ok() {
                        let online = state.borrow_and_update().internet_reachable;
                        handle.update(|tray| tray.online = online).await;
                    }
                    break;
                }
                Err(_) => {
                    // 开机自启时桌面面板 / StatusNotifierWatcher 可能尚未就绪，退避重试。
                    tokio::time::sleep(backoff).await;
                    backoff = (backoff * 2).min(Duration::from_secs(30));
                }
            }
        }
    })
}
#[cfg(not(target_os = "linux"))]
pub fn start(
    calls: mpsc::Sender<Call>,
    state: watch::Receiver<Snapshot>,
) -> tokio::task::JoinHandle<()> {
    crate::platform::start_tray(calls, state)
}
