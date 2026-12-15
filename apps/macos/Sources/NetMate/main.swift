/*
 NetMate 的 macOS AppKit 客户端。

 这里刻意只做“薄视图”：界面通过 `NetMateIPC.Client` 从 Rust 后台读取 JSON
 快照、发送命令，与 GTK4、Win32 和 Android 客户端使用同一套业务语义。
 AppKit 进程不解析校园门户响应，也不读取或保存账号密码；凭据、认证和恢复
 始终由后台持有，因此关闭窗口或重启界面不会中断正在进行的认证。

 页面结构与 `apps/native-ui/src/linux.rs` 保持一致：
   侧边栏 -> 运行状态 / 配置设置 / 运行日志 / 关于
   运行状态 -> 账号卡、恢复进度、网络指标和 WiFi 详情
   配置设置 -> 账号、WiFi 规则、附近扫描和启动/心跳/更新开关
   运行日志 -> 游标分页、级别筛选、详情和导出

 快照到达时不会重建整个窗口：AppKit 控件在多次刷新之间保留，页面函数只
 增量修改标签和列表。否则每次心跳都会丢失输入焦点、滚动位置和弹窗状态，
 主题切换也会出现闪烁。只有切换页面或配置结构变化时才重建内容区。
*/
import AppKit
import ObjectiveC
import NetMateIPC

// 页面结构和交互行为以 apps/native-ui/src/linux.rs 为基准，该文件又对应旧版
// React 页面；颜色统一来自 Appearance.swift，因此四个原生客户端的视觉语义一致。

private var actionKey: UInt8 = 0
final class Action: NSObject {
    let body: () -> Void
    init(_ body: @escaping () -> Void) { self.body = body }
    @objc func invoke() { body() }
}
typealias JSON = [String: Any]
typealias Edit = (inout JSON) -> Void

func str(_ value: Any?) -> String? {
    guard let value, !(value is NSNull) else { return nil }
    if let s = value as? String { return s }
    return "\(value)"
}
func int(_ value: Any?) -> Int? { (value as? NSNumber)?.intValue }
func flag(_ value: Any?) -> Bool { (value as? Bool) == true }
func nowMs() -> Int64 { Int64(Date().timeIntervalSince1970 * 1000) }
func describe(_ error: Error) -> String {
    guard let ipc = error as? IPCError else { return "\(error)" }
    switch ipc {
    case .backend(let message): return message
    case .unavailable: return "无法连接后台服务"
    case .invalidFrame: return "后台响应格式无效"
    }
}
/// netmate_core::model::security: normalises a security label for identity comparison.
func normalizedSecurity(_ value: String) -> String {
    var s = value.lowercased()
    for c in ["-", "_", " "] { s = s.replacingOccurrences(of: c, with: "") }
    if s.contains("eap") || s.contains("enterprise") { return "enterprise" }
    if s.contains("sae") || s.contains("wpa3") { return s.contains("wpa2") || s.contains("psk") ? "wpa2wpa3" : "wpa3" }
    if s.contains("wpa2") || s.contains("psk") { return "wpa2" }
    if s.contains("wpa") { return "wpa" }
    if s.contains("wep") { return "wep" }
    return "open"
}
func securityMatches(_ expected: String, _ actual: String) -> Bool {
    let e = normalizedSecurity(expected), a = normalizedSecurity(actual)
    return e == a || (e == "wpa2wpa3" && (a == "wpa2" || a == "wpa3"))
}
/// Network::matches: same SSID, and BSSID/security when the rule names them.
func networkMatches(_ n: JSON, _ rule: JSON) -> Bool {
    guard let ssid = str(n["ssid"]), ssid == str(rule["ssid"]) else { return false }
    if let bssid = str(rule["bssid"]) {
        guard let actual = str(n["bssid"]), actual.caseInsensitiveCompare(bssid) == .orderedSame else { return false }
    }
    if let security = str(rule["security"]) {
        guard let actual = str(n["security"]), securityMatches(security, actual) else { return false }
    }
    return true
}
func ispLabel(_ isp: String) -> String {
    ["campus": "校园网", "cmcc": "中国移动", "cucc": "中国联通", "ctcc": "中国电信"][isp] ?? isp
}
func levelLabel(_ level: String) -> String {
    ["info": "信息", "success": "成功", "warn": "警告", "error": "错误", "debug": "调试"][level] ?? level
}
let timeFormatter: DateFormatter = {
    let f = DateFormatter(); f.dateFormat = "yyyy-MM-dd HH:mm:ss"; return f
}()
func formatTime(_ ms: Any?) -> String {
    guard let ms = (ms as? NSNumber)?.doubleValue else { return "" }
    return timeFormatter.string(from: Date(timeIntervalSince1970: ms / 1000))
}

final class App: NSObject, NSApplicationDelegate, NSWindowDelegate, NSTableViewDataSource, NSTableViewDelegate, NSTextFieldDelegate {
    let client = Client()
    var window: NSWindow!
    let dockLed = NetMateLamp(frame: .zero)
    let dockBody = NSStackView()
    var dockSignature = ""
    /// Persistent dock countdowns: `(label, optional heartbeat progress bar, is_heartbeat)`.
    var dockCountdowns = [(NSTextField, NetMateProgressBar?, Bool)]()
    let pageHost = NSView()
    let feedback = NSTextField(wrappingLabelWithString: "")
    var navigation = [String: NetMateButton]()
    let themeSwitch = DayNightButton()
    var config = JSON()
    var snapshot = JSON()
    var page = "运行状态"
    var renderedPage = ""
    var pageScroll: NSScrollView?
    var readySent = false
    // MARK: - 运行状态页状态
    // 首页使用 renderedPage/homeSignature 判断是否需要重建或原地更新；
    // 倒计时视图与 timer 分开保存，避免每秒刷新都重建整张卡片。
    var home: NSStackView?
    var homeSignature = ""
    /// Countdown views; `true` reads the heartbeat deadline, `false` the retry deadline.
    var countdowns = [(NSView, NSTextField, Bool)]()
    var ticker: Timer?
    // MARK: - 配置设置页状态
    // 扫描结果、未保存表单草稿、正在执行的编辑和防抖定时器都留在这里。
    // 配置保存成功后会重新读取后台 revision，不能把旧草稿覆盖到新配置上。
    var scan: [JSON]?
    var scanning = false
    weak var scanButton: NetMateButton?
    /// Unsaved add-form input survives re-renders after each configuration save.
    var drafts = [String: String]()
    var clearOnSave = [String]()
    var saving = false
    var edits = [Edit]()
    var changeHandlers = [ObjectIdentifier: (String) -> Void]()
    var debounces = [String: Timer]()
    // MARK: - 关于页状态
    // 更新状态来自后台签名校验后的快照；页面只展示结果和触发下载/安装。
    var update = JSON()
    var updateLabel: NSTextField?
    var updateActions: NSStackView?
    // MARK: - 运行日志页状态
    // cursor 与 generation 共同标识一次查询；筛选或清空日志后旧响应必须丢弃，
    // 否则迟到的分页结果会和新的日志列表混在一起。
    var entries = [JSON]()
    var table: NSTableView?
    var query = JSON()
    var cursors = [String?]()
    var cursor: String?
    var nextCursor: String?
    var logCount: NSTextField?
    var logEmpty: NSTextField?
    var logRequest = 0
    var logGeneration = 0

    func applicationDidFinishLaunching(_ note: Notification) {
        if let existing = NSRunningApplication.runningApplications(withBundleIdentifier: Bundle.main.bundleIdentifier ?? "com.netmate.native").first(where: {
            $0.processIdentifier != ProcessInfo.processInfo.processIdentifier && ["netmate-ui", "NetMate"].contains($0.executableURL?.lastPathComponent ?? "")
        }) {
            existing.activate(options: .activateIgnoringOtherApps); NSApp.terminate(nil); return
        }
        if let theme = UserDefaults.standard.string(forKey: "netmate.appearance") {
            NSApp.appearance = NSAppearance(named: theme == "dark" ? .darkAqua : .aqua)
        }
        // 在构建窗口与激活 AppKit 的同时并行拉取初始配置和建立订阅，减少冷启动串行等待。
        startSubscription()
        NSApp.setActivationPolicy(.regular)
        window = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 1100, height: 800), styleMask: [.titled, .closable, .miniaturizable, .resizable], backing: .buffered, defer: false)
        window.title = "NetMate"; window.titlebarAppearsTransparent = true; window.minSize = NSSize(width: 980, height: 640)
        window.standardWindowButton(.closeButton)?.setAccessibilityIdentifier("netmate-close")
        window.delegate = self; window.center()
        let root = NetMateBackground()
        root.onAppearanceChange = { [weak self] dark in self?.themeSwitch.dark = dark }
        window.contentView = root

        // =====================================================================
        // Left: Persistent 316 pt Control Dock
        // =====================================================================
        let sidebar = NetMateSidebar(); sidebar.translatesAutoresizingMaskIntoConstraints = false; root.addSubview(sidebar)
        let dockStack = NSStackView(); dockStack.orientation = .vertical; dockStack.alignment = .leading; dockStack.spacing = 16
        dockStack.translatesAutoresizingMaskIntoConstraints = false; sidebar.addSubview(dockStack)
        let version = Bundle.main.infoDictionary?["CFBundleShortVersionString"] as? String ?? "2.1.0"
        let brand = hstack(8, in: dockStack, fill: true)
        brand.addArrangedSubview(dockLed)
        tag("NetMate", in: brand, size: 16, weight: .bold, color: NetMateColors.text)
        spacer(in: brand)
        label("v\(version)", in: brand, size: 11, color: NetMateColors.faint, mono: true)

        dockBody.orientation = .vertical; dockBody.alignment = .leading; dockBody.spacing = 14
        dockBody.translatesAutoresizingMaskIntoConstraints = false
        dockStack.addArrangedSubview(dockBody); fillWidth(dockBody, dockStack)

        let footRule = NetMateRule(NetMateColors.dockBorder); sidebar.addSubview(footRule)
        let themeAction = Action { [weak self] in self?.switchTheme() }
        themeSwitch.target = themeAction; themeSwitch.action = #selector(Action.invoke)
        objc_setAssociatedObject(themeSwitch, &actionKey, themeAction, .OBJC_ASSOCIATION_RETAIN_NONATOMIC)
        themeSwitch.translatesAutoresizingMaskIntoConstraints = false; sidebar.addSubview(themeSwitch)
        themeSwitch.dark = NetMateColors.isDark(window.effectiveAppearance)
        let themeCaption = NSTextField(labelWithString: "白天 / 黑夜")
        themeCaption.font = .systemFont(ofSize: 12, weight: .medium); themeCaption.textColor = NetMateColors.secondary
        themeCaption.translatesAutoresizingMaskIntoConstraints = false; sidebar.addSubview(themeCaption)

        // =====================================================================
        // Right: Top Underline Tab Bar + Clean Monochrome Workspace
        // =====================================================================
        let workspace = NSView(); workspace.translatesAutoresizingMaskIntoConstraints = false; root.addSubview(workspace)
        let tabBar = NetMateBox(.horizontal, padding: NSEdgeInsets(top: 0, left: 28, bottom: 0, right: 28), spacing: 20)
        tabBar.bottomRule = NetMateColors.line; tabBar.bottomRuleWidth = 1
        workspace.addSubview(tabBar)
        for (name, title) in [("运行状态", "运行状态"), ("配置设置", "配置设置"), ("日志", "运行日志"), ("关于", "关于")] {
            let b = button(title, in: tabBar.content) { [weak self] in self?.go(name) }
            b.navigation = true
            navigation[name] = b
        }
        spacer(in: tabBar.content)

        let main = NSStackView(); main.orientation = .vertical; main.alignment = .leading; main.spacing = 10
        main.translatesAutoresizingMaskIntoConstraints = false; workspace.addSubview(main)
        pageHost.translatesAutoresizingMaskIntoConstraints = false
        main.addArrangedSubview(pageHost)
        feedback.font = .systemFont(ofSize: 12); feedback.textColor = NetMateColors.secondary; feedback.isSelectable = true
        main.addArrangedSubview(feedback)

        NSLayoutConstraint.activate([
            sidebar.leadingAnchor.constraint(equalTo: root.leadingAnchor), sidebar.topAnchor.constraint(equalTo: root.topAnchor),
            sidebar.bottomAnchor.constraint(equalTo: root.bottomAnchor), sidebar.widthAnchor.constraint(equalToConstant: 316),
            dockStack.leadingAnchor.constraint(equalTo: sidebar.leadingAnchor, constant: 20), dockStack.trailingAnchor.constraint(equalTo: sidebar.trailingAnchor, constant: -20),
            dockStack.topAnchor.constraint(equalTo: sidebar.topAnchor, constant: 34),
            footRule.leadingAnchor.constraint(equalTo: sidebar.leadingAnchor, constant: 20), footRule.trailingAnchor.constraint(equalTo: sidebar.trailingAnchor, constant: -20),
            footRule.topAnchor.constraint(greaterThanOrEqualTo: dockStack.bottomAnchor, constant: 16),
            footRule.bottomAnchor.constraint(equalTo: themeSwitch.topAnchor, constant: -14),
            themeCaption.leadingAnchor.constraint(equalTo: sidebar.leadingAnchor, constant: 20),
            themeCaption.centerYAnchor.constraint(equalTo: themeSwitch.centerYAnchor),
            themeSwitch.trailingAnchor.constraint(equalTo: sidebar.trailingAnchor, constant: -20),
            themeSwitch.bottomAnchor.constraint(equalTo: sidebar.bottomAnchor, constant: -18),
            themeSwitch.widthAnchor.constraint(equalToConstant: 96), themeSwitch.heightAnchor.constraint(equalToConstant: 46),

            workspace.leadingAnchor.constraint(equalTo: sidebar.trailingAnchor), workspace.trailingAnchor.constraint(equalTo: root.trailingAnchor),
            workspace.topAnchor.constraint(equalTo: root.topAnchor), workspace.bottomAnchor.constraint(equalTo: root.bottomAnchor),
            tabBar.leadingAnchor.constraint(equalTo: workspace.leadingAnchor), tabBar.trailingAnchor.constraint(equalTo: workspace.trailingAnchor),
            tabBar.topAnchor.constraint(equalTo: workspace.topAnchor, constant: 12), tabBar.heightAnchor.constraint(equalToConstant: 53),
            main.leadingAnchor.constraint(equalTo: workspace.leadingAnchor, constant: 28), main.trailingAnchor.constraint(equalTo: workspace.trailingAnchor, constant: -28),
            main.topAnchor.constraint(equalTo: tabBar.bottomAnchor, constant: 20), main.bottomAnchor.constraint(equalTo: workspace.bottomAnchor, constant: -20),
            pageHost.widthAnchor.constraint(equalTo: main.widthAnchor), feedback.widthAnchor.constraint(equalTo: main.widthAnchor),
            pageHost.heightAnchor.constraint(greaterThanOrEqualToConstant: 400)
        ])
        pageHost.setContentHuggingPriority(.init(1), for: .vertical)
        refreshDock()
        render(); window.makeKeyAndOrderFront(nil); NSApp.activate(ignoringOtherApps: true)
    }
    func startSubscription() {
        // 使用独立线程保留订阅。首次只读一次配置并立即订阅，订阅建立后后台
        // 会推送快照；不再在首屏前串行请求一次重复的 snapshot。
        Thread.detachNewThread { [weak self] in
            var reconnecting = false
            var retryDelay: TimeInterval = 0.05
            while let self {
                do {
                    // 重连后旧订阅已关闭，需要先取一次快照；配置也按 revision 重读。
                    if reconnecting {
                        let first = try self.client.request("snapshot")
                        DispatchQueue.main.async { if let value = first as? JSON { self.applyState(value) } }
                        // 配置和快照分别按各自 revision 重读，避免覆盖尚未保存的表单。
                        if let fresh = try? self.client.request("config") {
                            DispatchQueue.main.async { if !self.saving { self.configReceived(fresh, saved: false) } }
                        }
                    } else {
                        // 初次启动先取配置以驱动首帧；紧随其后的订阅会自带状态快照。
                        let initial = try self.client.request("config")
                        DispatchQueue.main.async { self.configReceived(initial, saved: false) }
                    }
                    reconnecting = true
                    retryDelay = 0.05
                    try self.client.subscribe { value in DispatchQueue.main.async { self.applyState(value) } }
                } catch {
                    DispatchQueue.main.async { self.feedback.stringValue = "后台连接中断，正在重连" }
                }
                Thread.sleep(forTimeInterval: retryDelay)
                retryDelay = min(retryDelay * 2, 1.0)
            }
        }
    }
    func applyState(_ value: JSON) {
        if value["phase"] as? String == "exiting" { NSApp.terminate(nil); return }
        if let prevSeq = int(snapshot["sequence"]), let nextSeq = int(value["sequence"]), prevSeq > 0, nextSeq > 0, nextSeq < prevSeq {
            return
        }
        let refresh = page == "日志" && cursor == nil && (value["logRevision"] as? NSNumber != snapshot["logRevision"] as? NSNumber)
        let reloadConfig = !saving && !config.isEmpty && value["revision"] as? NSNumber != nil && (value["revision"] as? NSNumber != config["revision"] as? NSNumber)
        snapshot = value
        if feedback.stringValue == "后台连接中断，正在重连" { feedback.stringValue = "" }
        refreshDock()
        refreshHome()
        if reloadConfig {
            request("config") { [weak self] fresh in
                guard let self, !self.saving else { return }
                self.configReceived(fresh, saved: false)
            }
        }
        if refresh { loadLogs() }
    }
    func switchTheme() {
        let dark = !NetMateColors.isDark(window.effectiveAppearance)
        UserDefaults.standard.set(dark ? "dark" : "light", forKey: "netmate.appearance")
        NSApp.appearance = NSAppearance(named: dark ? .darkAqua : .aqua); themeSwitch.dark = dark
        func invalidate(_ view: NSView) { view.needsDisplay = true; view.subviews.forEach(invalidate) }
        if let root = window.contentView { invalidate(root) }
        for sheet in window.sheets { if let view = sheet.contentView { invalidate(view) } }
    }
    func windowWillClose(_ notification: Notification) {
        if let closing = notification.object as? NSWindow, closing !== window { window.endSheet(closing); closing.contentView = nil } else { NSApp.terminate(nil) }
    }
    /// Called from a button inside the sheet: the views (and the running action) are released
    /// after the action returns, not while it still executes.
    func closeSheet(_ sheet: NSWindow) {
        window.endSheet(sheet); sheet.orderOut(nil)
        DispatchQueue.main.async { sheet.contentView = nil; sheet.close() }
    }

    // MARK: 进程间通信
    // 普通请求在后台队列执行，结果切回主线程更新 AppKit。这样界面线程不会
    // 因为等待 socket、磁盘导出或门户状态而卡死；失败统一写入 feedback。

    func request(_ op: String, _ args: Any? = nil, _ done: @escaping (Any) -> Void = { _ in }, failed: ((String) -> Void)? = nil) {
        DispatchQueue.global(qos: .userInitiated).async { [weak self] in
            guard let self else { return }
            do {
                let result = try self.client.request(op, args)
                DispatchQueue.main.async { done(result) }
            } catch {
                let message = describe(error)
                DispatchQueue.main.async { self.feedback.stringValue = message; failed?(message) }
            }
        }
    }
    func list(_ key: String) -> [JSON] { config[key] as? [JSON] ?? [] }
    var settingsValue: JSON { config["settings"] as? JSON ?? [:] }
    func setting(_ key: String, _ value: Any) -> Edit {
        { c in var s = c["settings"] as? JSON ?? [:]; s[key] = value; c["settings"] = s }
    }
    /// Queues a configuration edit; edits apply to the newest config, one save at a time.
    func mutate(_ edit: @escaping Edit) {
        edits.append(edit)
        if !saving && !config.isEmpty { flush() }
    }
    func flush() {
        guard !edits.isEmpty else { return }
        var next = config
        for edit in edits { edit(&next) }
        edits = []; saving = true
        request("save_config", next, { [weak self] value in self?.configReceived(value, saved: true) }, failed: { [weak self] _ in
            guard let self else { return }
            self.saving = false; self.clearOnSave = []
            self.request("config") { [weak self] value in self?.configReceived(value, saved: false) }
        })
    }
    func configReceived(_ value: Any, saved: Bool) {
        config = value as? JSON ?? [:]
        if saved {
            saving = false
            let prefixes = clearOnSave; clearOnSave = []
            drafts = drafts.filter { key, _ in !prefixes.contains { key.hasPrefix($0) } }
            feedback.stringValue = "配置已保存并生效"
        }
        if !readySent {
            readySent = true
            // 在当前主线程事件中同步完成配置页面构建、布局和显示，再通知后台
            // 写入采样标记；不能仅把 `ui_ready` 异步排队，就假定 AppKit 已完成本帧。
            refreshDock()
            render()
            window.layoutIfNeeded()
            window.displayIfNeeded()
            request("ui_ready", ["pid": ProcessInfo.processInfo.processIdentifier])
            return
        }
        // 后续配置响应和快照分别更新对应状态。首页以内容签名决定重建或
        // 原地更新，避免高频网络指标变化反复移除并创建整棵视图树。
        flush()
        refreshDock()
        if page == "运行状态" && renderedPage == page { refreshHome() } else if page != "日志" { render() }
    }
    func go(_ name: String) { page = name; render() }

    // MARK: 通用视图辅助
    // 这些函数只创建控件和约束，不直接访问后台状态，便于各页面复用同一套
    // 间距、字体、可访问性名称和按钮行为。

    func retain(_ action: Action, on object: NSObject) {
        objc_setAssociatedObject(object, &actionKey, action, .OBJC_ASSOCIATION_RETAIN_NONATOMIC)
    }
    func bind(_ control: NSControl, _ fn: @escaping () -> Void) {
        let action = Action(fn); control.target = action; control.action = #selector(Action.invoke); retain(action, on: control)
    }
    func onChange(_ field: NSTextField, _ fn: @escaping (String) -> Void) {
        field.delegate = self; changeHandlers[ObjectIdentifier(field)] = fn
    }
    func controlTextDidChange(_ obj: Notification) {
        guard let field = obj.object as? NSTextField else { return }
        changeHandlers[ObjectIdentifier(field)]?(field.stringValue)
    }
    func vstack(_ spacing: CGFloat = 8, in parent: NSStackView? = nil, fill: Bool = true) -> NSStackView {
        let s = NSStackView(); s.orientation = .vertical; s.alignment = .leading; s.spacing = spacing; s.distribution = .fill
        s.edgeInsets = NSEdgeInsets(top: 0, left: 0, bottom: 0, right: 0)
        s.translatesAutoresizingMaskIntoConstraints = false
        if let parent { parent.addArrangedSubview(s); if fill { fillWidth(s, parent) } }
        return s
    }
    func hstack(_ spacing: CGFloat = 8, in parent: NSStackView? = nil, fill: Bool = false) -> NSStackView {
        let s = NSStackView(); s.orientation = .horizontal; s.alignment = .centerY; s.spacing = spacing; s.distribution = .fill
        s.edgeInsets = NSEdgeInsets(top: 0, left: 0, bottom: 0, right: 0)
        s.translatesAutoresizingMaskIntoConstraints = false
        if let parent { parent.addArrangedSubview(s); if fill { fillWidth(s, parent) } }
        return s
    }
    func fillWidth(_ view: NSView, _ parent: NSView) { view.widthAnchor.constraint(equalTo: parent.widthAnchor).isActive = true }
    func spacer(in parent: NSStackView) {
        let s = NSView(); s.translatesAutoresizingMaskIntoConstraints = false
        s.setContentHuggingPriority(.init(1), for: .horizontal); s.setContentCompressionResistancePriority(.init(1), for: .horizontal)
        parent.addArrangedSubview(s)
    }
    /// A wrapped, selectable label constrained to its parent's width.
    @discardableResult func text(_ value: String, in parent: NSStackView, size: CGFloat = 15, weight: NSFont.Weight = .regular,
                                 color: NSColor = NetMateColors.text, center: Bool = false, mono: Bool = false) -> NSTextField {
        let field = NSTextField(wrappingLabelWithString: value)
        field.isSelectable = true
        field.font = mono ? .monospacedSystemFont(ofSize: size, weight: weight) : .systemFont(ofSize: size, weight: weight)
        field.textColor = color
        if center { field.alignment = .center }
        parent.addArrangedSubview(field)
        field.widthAnchor.constraint(lessThanOrEqualTo: parent.widthAnchor).isActive = true
        field.setContentCompressionResistancePriority(.init(249), for: .horizontal)
        return field
    }
    /// A single-line label that keeps its size inside rows.
    @discardableResult func tag(_ value: String, in parent: NSStackView, size: CGFloat = 15, weight: NSFont.Weight = .regular, color: NSColor = NetMateColors.text) -> NSTextField {
        let field = NSTextField(labelWithString: value)
        field.font = .systemFont(ofSize: size, weight: weight); field.textColor = color
        field.lineBreakMode = .byTruncatingTail
        parent.addArrangedSubview(field)
        return field
    }
    @discardableResult func button(_ title: String, in box: NSStackView, name: String? = nil, _ fn: @escaping () -> Void) -> NetMateButton {
        let action = Action(fn)
        let b = NetMateButton(title: title, target: action, action: #selector(Action.invoke))
        b.primary = ["立即连接", "保存", "添加认证账号", "添加 WiFi", "保存并添加账号", "恢复自动认证", "下载更新", "立即安装"].contains(title)
        b.destructive = title.contains("删除") || ["断开连接", "清除日志", "确认清空"].contains(title)
        b.font = .systemFont(ofSize: 13.5, weight: .medium)
        let accessible = name ?? title
        b.setAccessibilityLabel(accessible); b.setAccessibilityIdentifier(accessible)
        retain(action, on: b); box.addArrangedSubview(b)
        b.setContentHuggingPriority(.init(750), for: .horizontal)
        return b
    }
    @discardableResult func iconButton(_ symbol: String, _ name: String, in box: NSStackView, _ fn: @escaping () -> Void) -> NetMateButton {
        let b = button("", in: box, name: name, fn)
        b.symbol = symbol; b.toolTip = name; b.invalidateIntrinsicContentSize()
        return b
    }
    func icon(_ symbol: String, size: CGFloat, color: NSColor, in parent: NSStackView) {
        guard let image = NSImage(systemSymbolName: symbol, accessibilityDescription: nil) else { return }
        let view = NSImageView(image: image)
        view.symbolConfiguration = NSImage.SymbolConfiguration(pointSize: size, weight: .regular)
        view.contentTintColor = color
        parent.addArrangedSubview(view)
    }
    /// A single-line label with optional letter spacing (in em) and a monospaced face.
    @discardableResult func label(_ value: String, in parent: NSStackView, size: CGFloat, weight: NSFont.Weight = .regular,
                                  color: NSColor, tracking: CGFloat = 0, mono: Bool = false) -> NSTextField {
        let font: NSFont = mono ? .monospacedSystemFont(ofSize: size, weight: weight) : .systemFont(ofSize: size, weight: weight)
        let field = NSTextField(labelWithString: value)
        field.font = font; field.textColor = color; field.lineBreakMode = .byTruncatingTail
        if tracking != 0 {
            let paragraph = NSMutableParagraphStyle(); paragraph.lineBreakMode = .byTruncatingTail
            field.attributedStringValue = NSAttributedString(string: value, attributes: [.font: font, .foregroundColor: color, .kern: tracking * size, .paragraphStyle: paragraph])
        }
        parent.addArrangedSubview(field)
        return field
    }
    /// `.badge`: an outlined 11.5 px tag.
    @discardableResult func badge(_ value: String, _ color: NSColor, border: NSColor, in parent: NSStackView) -> NetMateBadge {
        let b = NetMateBadge(value, color, border: border); parent.addArrangedSubview(b); return b
    }
    /// `.note`: the outlined pills beside the home card; `kind` is `gold`, `bad` or empty.
    func note(_ value: String, _ kind: String) -> NetMateBadge {
        let color = kind == "gold" ? NetMateColors.goldText : (kind == "bad" ? NetMateColors.bad : NetMateColors.secondary)
        let border = kind == "gold" ? NetMateColors.gold : (kind == "bad" ? NetMateColors.bad : NetMateColors.line)
        let n = NetMateBadge(value, color, border: border, size: 12, padding: NSEdgeInsets(top: 2, left: 8, bottom: 2, right: 8), radius: 5)
        n.label.font = .systemFont(ofSize: 12)
        return n
    }
    func rule(in parent: NSStackView) { let r = NetMateRule(); parent.addArrangedSubview(r); fillWidth(r, parent) }
    /// `.sec`: a section whose heading sits on a 1.5 px ink rule; its rows are split by hairlines
    /// instead of sitting on a card.
    func section(_ title: String, in parent: NSStackView) -> NetMateBox {
        let s = NetMateBox(.vertical, spacing: 0)
        parent.addArrangedSubview(s); fillWidth(s, parent)
        if !title.isEmpty { sectionHead(title, in: s.content) }
        return s
    }
    /// `.panel-head`: quiet monochrome 12 px section title over a subtle 1 px hairline.
    @discardableResult func sectionHead(_ title: String, in parent: NSStackView) -> NSStackView {
        let head = NetMateBox(.horizontal, padding: NSEdgeInsets(top: 0, left: 0, bottom: 8, right: 0), spacing: 10)
        head.bottomRule = NetMateColors.line; head.bottomRuleWidth = 1
        parent.addArrangedSubview(head); fillWidth(head, parent)
        head.heightAnchor.constraint(greaterThanOrEqualToConstant: 30).isActive = true
        label(title, in: head.content, size: 12, weight: .bold, color: NetMateColors.secondary, tracking: 0.03)
        spacer(in: head.content)
        return head.content
    }
    /// A section with a head row; returns the section body and the head row.
    func panel(_ title: String, in parent: NSStackView) -> (NSStackView, NSStackView) {
        let s = section("", in: parent)
        let head = sectionHead(title, in: s.content)
        return (s.content, head)
    }
    /// A row on a 1 px hairline (`.set`, `.acct`, `.rule`, `.list-row`, `.kv`, `.feature` …).
    func hairRow(in parent: NSStackView, _ orientation: NSUserInterfaceLayoutOrientation = .horizontal,
                 padding: NSEdgeInsets = NSEdgeInsets(top: 10, left: 0, bottom: 10, right: 0), spacing: CGFloat = 12, minHeight: CGFloat = 0) -> NetMateBox {
        let r = NetMateBox(orientation, padding: padding, spacing: spacing)
        r.bottomRule = NetMateColors.line
        parent.addArrangedSubview(r); fillWidth(r, parent)
        if minHeight > 0 { r.heightAnchor.constraint(greaterThanOrEqualToConstant: minHeight).isActive = true }
        return r
    }
    /// `.dialog-title` in the edit sheets.
    func cardTitle(_ title: String, in parent: NSStackView) {
        let heading = tag(title, in: parent, size: 18, weight: .bold, color: NetMateColors.heading)
        parent.setCustomSpacing(14, after: heading)
    }
    func box(_ orientation: NSUserInterfaceLayoutOrientation, in parent: NSStackView, padding: NSEdgeInsets, spacing: CGFloat = 8,
             fill: NSColor?, stroke: NSColor? = nil, radius: CGFloat = 8, fullWidth: Bool = true) -> NetMateBox {
        let b = NetMateBox(orientation, padding: padding, spacing: spacing)
        b.fill = fill; b.stroke = stroke; b.radius = radius
        parent.addArrangedSubview(b); if fullWidth { fillWidth(b, parent) }
        return b
    }
    func insets(_ v: CGFloat, _ h: CGFloat) -> NSEdgeInsets { NSEdgeInsets(top: v, left: h, bottom: v, right: h) }
    /// Rows of equal-width cells, `columns` per row.
    func grid(_ views: [NSView], columns: Int, in parent: NSStackView, spacing: CGFloat = 12) {
        let rows = vstack(spacing, in: parent)
        var index = 0
        while index < views.count {
            let line = hstack(spacing, in: rows, fill: true)
            line.distribution = .fillEqually; line.alignment = .top
            for column in 0..<columns {
                if index + column < views.count { line.addArrangedSubview(views[index + column]) } else { line.addArrangedSubview(NSView()) }
            }
            index += columns
        }
    }
    /// `.page-title-row`: the 22 px title in a row at least 40 high.
    func pageTitle(_ title: String, in parent: NSStackView? = nil) -> NSStackView {
        let row = hstack(14, in: parent)
        row.heightAnchor.constraint(greaterThanOrEqualToConstant: 40).isActive = true
        tag(title, in: row, size: 22, weight: .bold, color: NetMateColors.heading)
        return row
    }
    /// `.dd`: a styled select whose choice runs `fn` with the selected index.
    func dropdown(_ items: [String], name: String, selected: Int = 0, upward: Bool = false, _ fn: ((Int) -> Void)? = nil) -> NetMateSelect {
        let popup = NetMateSelect(items, name: name)
        popup.opensUpward = upward
        popup.selectItem(at: max(0, min(selected, items.count - 1)))
        if let fn { bind(popup) { [weak popup] in fn(popup?.indexOfSelectedItem ?? 0) } }
        return popup
    }
    /// `.form-group`: a 12.5 px label over its control; in a row the groups share the width.
    func formGroup(_ title: String, in parent: NSStackView) -> NSStackView {
        let vertical = parent.orientation == .vertical
        let group = vstack(8, in: parent, fill: vertical)
        text(title, in: group, size: 12.5, color: NetMateColors.label)
        if vertical { parent.setCustomSpacing(10, after: group) }
        return group
    }
    func inputField(_ value: String, secure: Bool = false, placeholder: String = "", name: String) -> NSTextField {
        let f: NSTextField = secure ? NSSecureTextField(string: value) : NSTextField(string: value)
        f.placeholderString = placeholder; f.font = .systemFont(ofSize: 13.5)
        f.bezelStyle = .roundedBezel; f.controlSize = .large
        f.setAccessibilityLabel(name); f.setAccessibilityIdentifier(name)
        return f
    }
    func entry(_ title: String, _ value: String, secure: Bool = false, in parent: NSStackView) -> NSTextField {
        let group = formGroup(title, in: parent)
        let f = inputField(value, secure: secure, name: title)
        group.addArrangedSubview(f); fillWidth(f, group)
        return f
    }
    func draft(_ key: String, _ fallback: String = "") -> String { drafts[key] ?? fallback }
    /// An add-form field whose text is kept in `drafts` across re-renders.
    func draftEntry(_ key: String, _ title: String, _ name: String, _ placeholder: String, secure: Bool = false, in parent: NSStackView) -> NSTextField {
        let group = formGroup(title, in: parent)
        let f = inputField(draft(key), secure: secure, placeholder: placeholder, name: name)
        onChange(f) { [weak self] value in self?.drafts[key] = value }
        group.addArrangedSubview(f); fillWidth(f, group)
        return f
    }
    @discardableResult func check(_ title: String, _ value: Bool, in parent: NSStackView, _ fn: ((Bool) -> Void)? = nil) -> NSButton {
        let b = NSButton(checkboxWithTitle: title, target: nil, action: nil)
        b.state = value ? .on : .off; b.font = .systemFont(ofSize: 13.5)
        if let fn { bind(b) { [weak b] in fn(b?.state == .on) } }
        parent.addArrangedSubview(b)
        return b
    }
    /// A form checkbox with its explanation inline: `label (desc)`.
    func checkRow(_ title: String, _ desc: String, _ value: Bool, in parent: NSStackView, _ fn: @escaping (Bool) -> Void) {
        let line = hstack(8, in: parent)
        check(title, value, in: line, fn)
        if !desc.isEmpty { tag("(\(desc))", in: line, size: 12.5, color: NetMateColors.secondary) }
        parent.setCustomSpacing(10, after: line)
    }
    /// `.set`: label and description on the left, a switch on the right, over a hairline.
    func setRow(_ title: String, _ desc: String, _ value: Bool, in parent: NSStackView, _ fn: @escaping (Bool) -> Void) {
        let line = hairRow(in: parent, padding: insets(10, 0), spacing: 24, minHeight: 46)
        let copy = vstack(2, in: line.content, fill: false)
        copy.setContentHuggingPriority(.init(1), for: .horizontal)
        text(title, in: copy, size: 14, weight: .medium)
        if !desc.isEmpty { text(desc, in: copy, size: 12.5, color: NetMateColors.secondary) }
        let toggle = NSSwitch()
        toggle.state = value ? .on : .off
        toggle.setAccessibilityLabel(title)
        bind(toggle) { [weak toggle] in fn(toggle?.state == .on) }
        line.content.addArrangedSubview(toggle)
    }
    /// A group of buttons where exactly one is selected; `chip` draws the log level `.seg` track.
    func choices(_ items: [(String, String)], selected: String, chip: Bool, columns: Int, in parent: NSStackView, _ fn: @escaping (String) -> Void) {
        let buttons = NSHashTable<NetMateButton>.weakObjects()
        var views = [NSView]()
        for (value, title) in items {
            let b = NetMateButton(title: title, target: nil, action: nil)
            b.choice = !chip; b.chip = chip; b.selectedPage = value == selected
            b.font = .systemFont(ofSize: chip ? 12.5 : 13.5, weight: .medium)
            b.setAccessibilityLabel(title); b.setAccessibilityIdentifier(title)
            bind(b) { [weak b] in
                guard let b else { return }
                for other in buttons.allObjects { other.selectedPage = other === b }
                fn(value)
            }
            buttons.add(b); views.append(b)
        }
        if columns > 0 {
            grid(views, columns: columns, in: parent, spacing: 10)
        } else {
            let track = box(.horizontal, in: parent, padding: insets(3, 3), spacing: 2, fill: NetMateColors.field, stroke: NetMateColors.line, radius: 8, fullWidth: false)
            views.forEach { track.content.addArrangedSubview($0) }
        }
    }
    /// `.empty-box`: a dashed outline with a faded icon.
    func emptyBox(_ symbol: String, _ message: String, in parent: NSStackView) {
        let previous = parent.arrangedSubviews.last
        let b = box(.vertical, in: parent, padding: insets(24, 24), fill: nil, stroke: NetMateColors.faint, radius: 10)
        if let previous { parent.setCustomSpacing(12, after: previous) }
        b.lineWidth = 1.5; b.dashed = true; b.content.alignment = .centerX
        icon(symbol, size: 28, color: NetMateColors.secondary.withAlphaComponent(0.5), in: b.content)
        text(message, in: b.content, size: 14, color: NetMateColors.secondary, center: true)
    }
}



let delegate = App()
NSApplication.shared.delegate = delegate
NSApplication.shared.run()
