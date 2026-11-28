//! 仅供单独构建的原生 UI 测试驱动使用的受控系统边界。
//!
//! 测试驱动需要在不触碰真实无线网卡的情况下验证界面布局、IPC 和状态更新；
//! 这里的实现返回固定的“已连接但无 SSID”快照，并让 `connect` 明确失败，
//! 从而保证测试不会意外修改宿主机的网络配置。
use super::*;
#[derive(Clone)]
pub struct Platform;
impl Platform {
    pub fn suspended(&self) -> bool {
        false
    }
    pub async fn new() -> Result<Self> {
        Ok(Self)
    }
    pub async fn watch(&self, _events: tokio::sync::mpsc::Sender<()>) -> Result<()> {
        std::future::pending().await
    }
    pub async fn notify(&self, _title: &str, _message: &str) {}
    pub fn autostart(&self, _enabled: bool) -> Result<()> {
        Ok(())
    }
}
impl Wifi for Platform {
    async fn snapshot(&self) -> Result<Network> {
        Ok(Network {
            enabled: true,
            ..Network::default()
        })
    }
    async fn scan(&self) -> Result<Vec<Network>> {
        Ok(vec![Network {
            enabled: true,
            ssid: Some("Test WiFi".into()),
            security: Some("Open".into()),
            ..Network::default()
        }])
    }
    async fn connect(&self, _rule: &WifiRule) -> Result<()> {
        anyhow::bail!("Controlled driver never changes the host network")
    }
}
