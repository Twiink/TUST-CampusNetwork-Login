/*
 NetMate 的 macOS 菜单栏宿主。

 Rust 后台负责认证、配置持久化、恢复状态和 IPC；这个小型 AppKit 进程只做
 系统事件的“传感器”和菜单栏入口：它监听 CoreWLAN 的 SSID/BSSID/链路/电源
 变化、CoreLocation 授权以及系统休眠/唤醒，再把这些变化转成后台命令。

 菜单栏宿主必须与主窗口分离：用户关闭窗口后，菜单项和 WiFi 事件监听仍要
 继续存在，否则关闭界面会连带停止网络变化感知。通知消息由后台快照中的
 notification.id 去重后展示，宿主自身不保存业务状态。
*/
import AppKit
import CoreWLAN
import CoreLocation
import UserNotifications
import Network
import NetMateIPC
final class Host: NSObject,NSApplicationDelegate,CWEventDelegate,CLLocationManagerDelegate {
    let client=Client();var status:NSStatusItem!;let location=CLLocationManager();let wifi=CWWiFiClient.shared();var lastNotice:UInt64=0;let pathMonitor=NWPathMonitor();var observers=[NSObjectProtocol]();var degradedReported=false
    var canNotify:Bool { Bundle.main.bundleURL.pathExtension == "app" }
    func applicationDidFinishLaunching(_ note:Notification){
        NSApp.setActivationPolicy(.accessory)
        status=NSStatusBar.system.statusItem(withLength:NSStatusItem.variableLength)
        // The host is a helper executable. Prefer the bundle artwork over its process icon.
        let artwork = Bundle.main.url(forResource: "AppIcon", withExtension: "icns")
            .flatMap { NSImage(contentsOf: $0) }
        if let icon = artwork ?? (NSImage(named: "AppIcon")?.copy() as? NSImage) {
            icon.size = NSSize(width: 18, height: 18)
            status.button?.image = icon
            status.button?.imagePosition = .imageLeading
        }
        updateStatus(online: false)
        let menu=NSMenu()
        for(title,selector)in[("打开 NetMate",#selector(open)),("立即登录",#selector(login)),("注销并暂停认证",#selector(logout)),("恢复网络",#selector(retry)),("退出 NetMate",#selector(quit))]{
            let item=NSMenuItem(title:title,action:selector,keyEquivalent:"")
            item.target=self
            menu.addItem(item)
        }
        status.menu=menu
        location.delegate=self
        location.requestWhenInUseAuthorization()
        wifi.delegate=self
        // 同时监听 WiFi 与有线扩展坞网络路径变化，确保有线校园网接入也能立即触发检查。
        pathMonitor.pathUpdateHandler={ [weak self] _ in self?.command("network_changed") }
        pathMonitor.start(queue:DispatchQueue(label:"netmate-network"))
        observers.append(NSWorkspace.shared.notificationCenter.addObserver(forName:NSWorkspace.willSleepNotification,object:nil,queue:nil){[weak self]_ in self?.power(true)})
        observers.append(NSWorkspace.shared.notificationCenter.addObserver(forName:NSWorkspace.didWakeNotification,object:nil,queue:nil){[weak self]_ in self?.power(false)})

        for event in [CWEventType.ssidDidChange,.bssidDidChange,.powerDidChange,.linkDidChange]{
            do{ try wifi.startMonitoringEvent(with:event) }catch{ reportDegraded() }
        }
        if canNotify {
            UNUserNotificationCenter.current().requestAuthorization(options:[.alert,.sound]){_,_ in}
        }
        startSubscribeLoop()
    }
    func updateStatus(online: Bool) {
        guard let button = status.button else { return }
        let name = button.image == nil ? "NM" : ""
        button.title = name + (online ? " ✓" : "")
        button.toolTip = online ? "NetMate · 已联网" : "NetMate · 等待网络"
        button.setAccessibilityLabel(button.toolTip)
    }
    func startSubscribeLoop() {
        DispatchQueue.global(qos:.utility).async{[weak self]in
            var backoff:TimeInterval=0.5
            while let self {
                do {
                    try self.client.subscribe{snapshot in
                        backoff=0.5
                        DispatchQueue.main.async{
                            if snapshot["phase"] as? String=="exiting"{
                                NSApp.terminate(nil)
                                return
                            }
                            self.updateStatus(online: snapshot["internetReachable"] as? Bool == true)
                            if self.canNotify,let notice=snapshot["notification"] as? [String:Any],let id=notice["id"] as? UInt64,id != self.lastNotice {
                                self.lastNotice=id
                                let content=UNMutableNotificationContent()
                                content.title=notice["title"] as? String ?? "NetMate"
                                content.body=notice["message"] as? String ?? ""
                                UNUserNotificationCenter.current().add(UNNotificationRequest(identifier:String(id),content:content,trigger:nil))
                            }
                        }
                    }
                } catch {
                    // 后台刚启动或短时重连时不应立刻自杀丢菜单栏，按指数退避重试。
                    Thread.sleep(forTimeInterval:backoff)
                    backoff=min(backoff*2,4.0)
                }
            }
        }
    }
    func reportDegraded(){
        guard !degradedReported else { return }
        degradedReported=true
        command("monitor_degraded")
    }
    func command(_ op:String){DispatchQueue.global(qos:.utility).async{[client]in _=try? client.request(op)}}
    // 休眠/唤醒必须显式通知后台：休眠前要取消正在进行的门户请求，唤醒后则要
    // 立即重新读取网络快照，不能等下一次心跳，否则用户会看到过期的在线状态。
    func power(_ sleeping:Bool){DispatchQueue.global(qos:.utility).async{[client]in _=try? client.request("system_suspend",sleeping)}}
    @objc func open(){command("open_ui")};@objc func login(){command("login")};@objc func logout(){command("logout")};@objc func retry(){command("retry")}
    @objc func quit(){
        // 等待 quit 命令真正发给后台再退出宿主，避免异步发送尚未完成进程即被终止。
        DispatchQueue.global(qos:.userInitiated).async{[client]in
            _=try? client.request("quit")
            DispatchQueue.main.async{ NSApp.terminate(nil) }
        }
    }
    func ssidDidChangeForWiFiInterface(withName name:String){command("network_changed")}
    func bssidDidChangeForWiFiInterface(withName name:String){command("network_changed")}
    func powerStateDidChangeForWiFiInterface(withName name:String){command("network_changed")}
    func linkDidChangeForWiFiInterface(withName name:String){command("network_changed")}
    func clientConnectionInterrupted(){reportDegraded()}
    func clientConnectionInvalidated(){reportDegraded()}
}
let delegate=Host();NSApplication.shared.delegate=delegate;NSApplication.shared.run()
