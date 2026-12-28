import AppKit
import NetMateIPC

// MARK: 渲染入口、常驻主控柱与运行状态页
extension App {
    func scrolled(in parent: NSView, showsScroller: Bool = true) -> (NSScrollView, NSStackView) {
        let content = TopAlignedStack(); content.orientation = .vertical; content.alignment = .leading; content.spacing = 22
        content.edgeInsets = NSEdgeInsets(top: 0, left: 0, bottom: 24, right: 0)
        content.translatesAutoresizingMaskIntoConstraints = false
        let scroll = NSScrollView(); scroll.hasVerticalScroller = showsScroller; scroll.drawsBackground = false
        scroll.autohidesScrollers = true
        scroll.documentView = content; scroll.translatesAutoresizingMaskIntoConstraints = false
        parent.addSubview(scroll)
        NSLayoutConstraint.activate([
            content.widthAnchor.constraint(equalTo: scroll.contentView.widthAnchor),
            content.leadingAnchor.constraint(equalTo: scroll.contentView.leadingAnchor),
            content.topAnchor.constraint(equalTo: scroll.contentView.topAnchor)
        ])
        return (scroll, content)
    }
    /// The page column: optional header row on top and the remaining height for `body`.
    func layout(_ top: NSView?, _ body: NSView, gap: CGFloat = 16) {
        if let top {
            top.translatesAutoresizingMaskIntoConstraints = false; pageHost.addSubview(top)
            NSLayoutConstraint.activate([
                top.leadingAnchor.constraint(equalTo: pageHost.leadingAnchor), top.trailingAnchor.constraint(equalTo: pageHost.trailingAnchor),
                top.topAnchor.constraint(equalTo: pageHost.topAnchor)
            ])
        }
        NSLayoutConstraint.activate([
            body.leadingAnchor.constraint(equalTo: pageHost.leadingAnchor), body.trailingAnchor.constraint(equalTo: pageHost.trailingAnchor),
            body.bottomAnchor.constraint(equalTo: pageHost.bottomAnchor),
            body.topAnchor.constraint(equalTo: top?.bottomAnchor ?? pageHost.topAnchor, constant: top == nil ? 0 : gap)
        ])
    }
    func render() {
        let offset = renderedPage == page ? (pageScroll?.contentView.bounds.origin.y ?? 0) : 0
        logRequest += 1; entries = []; table = nil; logCount = nil; logEmpty = nil
        home = nil; campusPanoramaView = nil; homeSignature = ""; countdowns = []; updateLabel = nil; updateActions = nil
        changeHandlers = [:]; pageScroll = nil
        wifiQuickAdd = nil; wifiQuickIdentity = nil
        pageHost.subviews.forEach { $0.removeFromSuperview() }
        for (name, item) in navigation { item.selectedPage = name == page }
        renderedPage = page
        refreshDock()
        if page == "日志" { logsPage(); return }
        let (scroll, content) = scrolled(in: pageHost, showsScroller: page == "运行状态")
        if page == "配置设置" {
            let titleRow = pageTitle("配置设置")
            tag("修改后立即保存并生效", in: titleRow, size: 12.5, color: NetMateColors.secondary)
            layout(titleRow, scroll, gap: 8)
        } else {
            layout(nil, scroll, gap: 0)
        }
        pageScroll = scroll
        switch page {
        case "运行状态":
            // Accessible group preserving the ready marker CI looks up (`网络连接状态`).
            let group = vstack(20, in: content)
            group.setAccessibilityElement(true); group.setAccessibilityRole(.group)
            group.setAccessibilityLabel("网络连接状态"); group.setAccessibilityIdentifier("网络连接状态")
            home = group
            refreshHome()
        case "配置设置":
            settingsPage(content)
            if offset > 0 {
                content.layoutSubtreeIfNeeded()
                DispatchQueue.main.async { scroll.contentView.scroll(to: NSPoint(x: 0, y: offset)); scroll.reflectScrolledClipView(scroll.contentView) }
            }
        default:
            aboutPage(content)
        }
    }

    func homeSignatureValue() -> String {
        var s = snapshot
        for key in ["sequence", "logRevision", "notification", "revision"] { s.removeValue(forKey: key) }
        for key in ["nextHeartbeatAt", "nextRetryAt"] { s[key] = str(s[key]) != nil }
        let data = (try? JSONSerialization.data(withJSONObject: [s, config["revision"] ?? NSNull(), config.isEmpty] as [Any], options: [.sortedKeys])) ?? Data()
        return String(data: data, encoding: .utf8) ?? ""
    }

    func bandLabel(_ freq: Int) -> String {
        if freq >= 5925 { return "6GHz" }
        if (4900...5924).contains(freq) { return "5GHz" }
        if (2400...2500).contains(freq) { return "2.4GHz" }
        return "--"
    }

    // MARK: - 常驻左侧主控柱（Control Dock）
    func refreshDock() {
        let signature = homeSignatureValue()
        guard signature != dockSignature else { return }
        dockSignature = signature
        dockCountdowns = []
        dockBody.arrangedSubviews.forEach { dockBody.removeArrangedSubview($0); $0.removeFromSuperview() }

        if snapshot.isEmpty || config.isEmpty {
            dockLed.tone = "idle"
            let slab = box(.vertical, in: dockBody, padding: insets(16, 16), spacing: 6, fill: NetMateColors.dockCard, stroke: NetMateColors.dockBorder, radius: 14)
            tag("检测中…", in: slab.content, size: 20, weight: .bold)
            tag("正在连接后台服务并读取快照", in: slab.content, size: 12, color: NetMateColors.secondary)
            return
        }

        let n = snapshot["network"] as? JSON ?? [:]
        let wifi = str(n["ssid"]) != nil
        let ssid = str(n["ssid"]) ?? ""
        let heartbeatOn = flag(settingsValue["enableHeartbeat"])
        let paused = flag(settingsValue["autoAuthPaused"])
        let online = flag(snapshot["internetReachable"])
        let authenticated = flag(snapshot["authenticated"])
        let phase = snapshot["phase"] as? String ?? ""
        let rule = wifi ? currentRule(n) : nil
        let accounts = wifi ? loginAccounts(n, rule) : []
        let requiresAuth = rule.map({ flag($0["requiresAuth"]) }) ?? flag(snapshot["requiresAuth"])

        let recStates: [String: (String, Bool)] = [
            "connecting": ("正在连接…", false), "authenticating": ("正在认证…", false), "verifying": ("确认联网中…", false),
            "cooldown": ("等待下一轮重连", true), "failed": ("连接失败", true), "cancelled": ("已取消恢复", true)
        ]
        let recovering = recStates[phase]

        enum DockAction { case login, logout, retry, stopRecovery, openSettings, none }

        let tone: String
        let ssidDisplay: String
        let stateText: String
        let switchOn: Bool
        let switchBusy: Bool
        let thumbText: String
        let ghostText: String
        let dockAction: DockAction

        if let (recStatus, failed) = recovering {
            let target = str(snapshot["targetId"]).flatMap { id in list("wifiRules").first { str($0["id"]) == id }.flatMap { str($0["ssid"]) } }
            ssidDisplay = target ?? (!ssid.isEmpty ? ssid : "自动重连")
            stateText = recStatus
            if failed {
                tone = "bad"; switchOn = false; switchBusy = false; thumbText = "重试"; ghostText = "立即重试"; dockAction = .retry
            } else {
                tone = "warn"; switchOn = false; switchBusy = true; thumbText = "恢复中"; ghostText = "停止恢复"; dockAction = .stopRecovery
            }
        } else if !wifi {
            tone = "bad"; ssidDisplay = "未连接 WiFi"; stateText = "请先连入校园网或切换规则"
            switchOn = false; switchBusy = false; thumbText = "离线"; ghostText = "前往配置"; dockAction = .openSettings
        } else if rule == nil && !requiresAuth {
            let sameName = list("wifiRules").contains { str($0["ssid"]) == ssid }
            tone = "idle"; ssidDisplay = ssid; stateText = sameName ? "同名规则未匹配" : "当前 WiFi 未配置"
            switchOn = false; switchBusy = false; thumbText = "未配置"; ghostText = "添加规则"; dockAction = .openSettings
        } else if !requiresAuth {
            tone = online ? "ok" : "warn"; ssidDisplay = ssid
            stateText = online ? "直连网络 · 外网可达" : "直连网络 · 外网暂不可达"
            switchOn = online; switchBusy = false; thumbText = online ? "直连在线" : "外网受限"; ghostText = "无需认证"; dockAction = .none
        } else if accounts.isEmpty {
            tone = "warn"; ssidDisplay = ssid; stateText = "需要认证 · 尚未关联账号"
            switchOn = false; switchBusy = false; thumbText = "无账号"; ghostText = "添加账号"; dockAction = .openSettings
        } else if authenticated {
            tone = online ? "ok" : "warn"; ssidDisplay = ssid
            stateText = online ? "已认证 · 外网可达" : "已认证 · 正在探测外网"
            switchOn = true; switchBusy = false; thumbText = online ? "在线" : "已认证"; ghostText = "点击断开"; dockAction = .logout
        } else {
            tone = "bad"; ssidDisplay = ssid
            stateText = paused ? "已注销 · 自动认证已暂停" : "等待校园网门户认证"
            switchOn = false; switchBusy = false; thumbText = "未认证"; ghostText = "点击认证"; dockAction = .login
        }

        dockLed.tone = tone
        let stateColor: NSColor = tone == "ok" ? NetMateColors.ok : (tone == "warn" ? NetMateColors.warn : (tone == "bad" ? NetMateColors.bad : NetMateColors.secondary))

        // 1. Master Breaker Slab
        let slab = box(.vertical, in: dockBody, padding: insets(16, 16), spacing: 14, fill: NetMateColors.dockCard, stroke: NetMateColors.dockBorder, radius: 14)
        let top = hstack(10, in: slab.content, fill: true)
        top.alignment = .top
        let titles = vstack(3, in: top, fill: false)
        titles.setContentHuggingPriority(.init(1), for: .horizontal)
        titles.setContentCompressionResistancePriority(.init(1), for: .horizontal)
        let sLbl = tag(ssidDisplay, in: titles, size: 20, weight: .bold)
        sLbl.setContentCompressionResistancePriority(.init(1), for: .horizontal)
        let stLbl = tag(stateText, in: titles, size: 12, weight: .semibold, color: stateColor)
        stLbl.setContentCompressionResistancePriority(.init(1), for: .horizontal)

        let bars = NetMateSignalBars(frame: .zero)
        if wifi, let rssi = int(n["rssi"]) {
            let pct = max(0, min(100, (rssi + 100) * 100 / 60))
            bars.lit = pct >= 75 ? 4 : (pct >= 50 ? 3 : (pct >= 25 ? 2 : 1))
        } else {
            bars.lit = 0
        }
        top.addArrangedSubview(bars)

        let breaker = NetMateBreakerButton(frame: .zero)
        breaker.switchOn = switchOn; breaker.switchBusy = switchBusy; breaker.tone = tone
        breaker.thumbLabel = thumbText; breaker.ghostLabel = ghostText
        let accessLabel: String
        switch dockAction {
        case .login: accessLabel = "立即连接"; bind(breaker) { [weak self] in self?.request("login") }
        case .logout: accessLabel = "断开连接"; bind(breaker) { [weak self] in self?.request("logout") }
        case .retry: accessLabel = "立即重试"; bind(breaker) { [weak self] in self?.request("retry") }
        case .stopRecovery: accessLabel = "停止恢复"; bind(breaker) { [weak self] in self?.request("stop_recovery") }
        case .openSettings: accessLabel = "前往配置设置"; bind(breaker) { [weak self] in self?.go("配置设置") }
        case .none: accessLabel = "无需认证"; breaker.isEnabled = false
        }
        breaker.setAccessibilityLabel(accessLabel); breaker.setAccessibilityIdentifier(accessLabel)
        slab.content.addArrangedSubview(breaker); fillWidth(breaker, slab.content)

        if recovering != nil, let maxAttempts = int(snapshot["maxAttempts"]), maxAttempts > 0 {
            let attempt = int(snapshot["attempt"]) ?? 0
            let prog = NetMateProgressBar(frame: .zero)
            prog.fraction = CGFloat(attempt) / CGFloat(maxAttempts)
            prog.tint = NetMateColors.warn
            slab.content.addArrangedSubview(prog); fillWidth(prog, slab.content)
        }

        let footLine = NetMateBox(.horizontal, padding: NSEdgeInsets(top: 10, left: 0, bottom: 0, right: 0), spacing: 8)
        footLine.topRule = NetMateColors.line; footLine.topRuleWidth = 1
        slab.content.addArrangedSubview(footLine); fillWidth(footLine, slab.content)
        label(str(n["ipv4"]) ?? "无 IPv4", in: footLine.content, size: 11.5, color: NetMateColors.secondary, mono: true)
        spacer(in: footLine.content)
        let bStr = bandLabel(int(n["frequency"]) ?? 0)
        let speedStr = int(n["linkSpeed"]).flatMap { $0 > 0 ? "\(bStr) · \($0)M" : nil } ?? bStr
        label(speedStr, in: footLine.content, size: 11.5, color: NetMateColors.secondary, mono: true)

        // 2. Compact Account & Heartbeat Card
        let mini = box(.vertical, in: dockBody, padding: insets(13, 15), spacing: 8, fill: NetMateColors.dockCard, stroke: NetMateColors.dockBorder, radius: 12)
        let r1 = hstack(8, in: mini.content, fill: true)
        tag("认证账号", in: r1, size: 12, color: NetMateColors.secondary)
        spacer(in: r1)
        let acctName = accounts.first.flatMap { str($0["username"]) } ?? (!requiresAuth && wifi ? "直连免认证" : "未配置")
        label(acctName, in: r1, size: 12.5, weight: .bold, color: NetMateColors.text, mono: true)

        let r2 = hstack(8, in: mini.content, fill: true)
        tag("运营商", in: r2, size: 12, color: NetMateColors.secondary)
        spacer(in: r2)
        let ispTxt = accounts.first.flatMap { str($0["isp"]).map(ispLabel) } ?? (!requiresAuth && wifi ? "普通网络" : "--")
        tag(ispTxt, in: r2, size: 12.5, weight: .semibold)

        let hbGroup = vstack(5, in: mini.content, fill: true)
        let hbRow = hstack(6, in: hbGroup, fill: true)
        let interval = int(settingsValue["heartbeatIntervalSeconds"]) ?? 30
        let hbTitle = (recovering != nil && str(snapshot["nextRetryAt"]) != nil) ? "自动重试倒计时" : (heartbeatOn ? "\(interval) 秒心跳守护" : "心跳检测")
        tag(hbTitle, in: hbRow, size: 11, color: NetMateColors.faint)
        spacer(in: hbRow)
        let hbVal = label("", in: hbRow, size: 11, color: NetMateColors.faint, mono: true)
        let hbBar = NetMateProgressBar(frame: .zero)
        hbGroup.addArrangedSubview(hbBar); fillWidth(hbBar, hbGroup)

        if recovering != nil && str(snapshot["nextRetryAt"]) != nil {
            dockCountdowns.append((hbVal, hbBar, false))
        } else if !heartbeatOn {
            hbVal.stringValue = "已关闭"; hbBar.fraction = 0
        } else if !wifi || paused {
            hbVal.stringValue = "已暂停"; hbBar.fraction = 0
        } else if str(snapshot["nextHeartbeatAt"]) != nil {
            dockCountdowns.append((hbVal, hbBar, true))
        } else {
            hbVal.stringValue = online ? "守护正常" : "等待探测"; hbBar.fraction = online ? 1 : 0
        }

        // 3. Compact Pause Banner inside Dock if paused
        if paused {
            let pbox = box(.horizontal, in: dockBody, padding: insets(8, 12), spacing: 8, fill: NetMateColors.warnSoft, stroke: NetMateColors.warn, radius: 10)
            let ptxt = tag("自动认证已暂停", in: pbox.content, size: 12, weight: .semibold, color: NetMateColors.warn)
            ptxt.setContentHuggingPriority(.init(1), for: .horizontal)
            let rb = button("恢复", in: pbox.content) { [weak self] in
                guard let self else { return }
                self.mutate(self.setting("autoAuthPaused", false))
            }
            rb.quiet = true
        }

        startTicking()
    }

    // MARK: - 右侧运行状态工作区
    func refreshHome() {
        guard page == "运行状态", let home else { return }
        let signature = homeSignatureValue()
        guard signature != homeSignature else { return }
        homeSignature = signature; countdowns = []
        home.arrangedSubviews.forEach { home.removeArrangedSubview($0); $0.removeFromSuperview() }
        pauseBanner(in: home)
        if snapshot.isEmpty || config.isEmpty {
            let loading = vstack(8, in: home)
            loading.alignment = .centerX; loading.edgeInsets = insets(48, 32)
            let spinner = NSProgressIndicator(); spinner.style = .spinning; spinner.controlSize = .large; spinner.startAnimation(nil)
            loading.addArrangedSubview(spinner)
            loading.setCustomSpacing(16, after: spinner)
            text("正在检测 WiFi 连接...", in: loading, size: 18, weight: .bold, center: true)
            text("请稍候，正在检查网络连接状态", in: loading, size: 13.5, color: NetMateColors.secondary, center: true)
            return
        }
        let n = snapshot["network"] as? JSON ?? [:]
        let wifi = str(n["ssid"]) != nil
        let ssid = str(n["ssid"]) ?? ""
        let heartbeatOn = flag(settingsValue["enableHeartbeat"])
        let rule = wifi ? currentRule(n) : nil
        let accounts = wifi ? loginAccounts(n, rule) : []
        let requiresAuth = rule.map({ flag($0["requiresAuth"]) }) ?? flag(snapshot["requiresAuth"])

        if !wifi {
            let notice = box(.vertical, in: home, padding: insets(14, 16), spacing: 4, fill: NetMateColors.field, stroke: NetMateColors.line, radius: 10)
            tag("当前未连接到 WiFi", in: notice.content, size: 14.5, weight: .bold)
            text("连接到校园 WiFi 后自动触发认证与心跳守护；也可直接从下方已保存规则中切换连接。", in: notice.content, size: 12.5, color: NetMateColors.secondary)
        } else if rule == nil && !requiresAuth {
            let sameName = list("wifiRules").contains { str($0["ssid"]) == ssid }
            let notice = box(.vertical, in: home, padding: insets(14, 16), spacing: 6, fill: NetMateColors.field, stroke: NetMateColors.line, radius: 10)
            tag(sameName ? "同名 WiFi 规则未匹配" : "该 WiFi 尚未配置规则", in: notice.content, size: 14.5, weight: .bold)
            text(sameName ? "同名 WiFi 身份信息不足或规则不匹配，请在「配置设置」中补充安全类型或 BSSID。" : "当前连接的 WiFi \"\(ssid)\" 尚未配置，请前往「配置设置」添加规则。",
                 in: notice.content, size: 12.5, color: NetMateColors.secondary)
            _ = button("前往配置设置", in: notice.content) { [weak self] in self?.go("配置设置") }
        } else if requiresAuth && accounts.isEmpty {
            let notice = box(.vertical, in: home, padding: insets(14, 16), spacing: 6, fill: NetMateColors.field, stroke: NetMateColors.line, radius: 10)
            tag("需要关联校园网认证账号", in: notice.content, size: 14.5, weight: .bold)
            text("当前 WiFi 需要校园网门户认证，但尚未关联账号。请添加账号后重试。", in: notice.content, size: 12.5, color: NetMateColors.secondary)
            _ = button("添加认证账号", in: notice.content) { [weak self] in self?.go("配置设置") }
        }

        recoveryFailures(in: home)
        if wifi { metricStrip(n, in: home) }
        switcher(current: rule, in: home)
        if wifi { wifiDetails(n, in: home) } else if heartbeatOn { heartbeatPaused(in: home) }
        campusPanorama(in: home)
        startTicking()
    }

    func currentRule(_ n: JSON) -> JSON? {
        func score(_ w: JSON) -> Int { (str(w["bssid"]) == nil ? 0 : 1) + (str(w["security"]) == nil ? 0 : 1) }
        var best: JSON?
        for w in list("wifiRules") where networkMatches(n, w) {
            if best == nil || score(w) > score(best!) { best = w }
        }
        return best
    }
    func loginAccounts(_ n: JSON, _ rule: JSON?) -> [JSON] {
        let accounts = list("accounts")
        if rule == nil && list("wifiRules").contains(where: { str($0["ssid"]) == str(n["ssid"]) }) { return [] }
        if let rule {
            let linked = (rule["linkedAccountIds"] as? [String] ?? []).compactMap { id in accounts.first { str($0["id"]) == id } }
            if !linked.isEmpty { return linked }
        }
        guard let current = str(config["currentAccountId"]) else { return [] }
        return accounts.filter { str($0["id"]) == current }
    }
    func pauseBanner(in parent: NSStackView) {
        guard flag(settingsValue["autoAuthPaused"]) else { return }
        let banner = box(.horizontal, in: parent, padding: NSEdgeInsets(top: 10, left: 14, bottom: 10, right: 10), spacing: 12,
                         fill: NetMateColors.warnSoft, stroke: NetMateColors.warn, radius: 9)
        let message = tag("自动认证已暂停", in: banner.content, size: 13.5, weight: .semibold, color: NetMateColors.warn)
        message.setContentHuggingPriority(.init(1), for: .horizontal)
        button("恢复自动认证", in: banner.content) { [weak self] in
            guard let self else { return }
            self.mutate(self.setting("autoAuthPaused", false))
        }
    }
    func grade(_ value: Int, _ steps: [(Int, String, NSColor)], _ fallback: (String, NSColor)) -> (String, NSColor) {
        for (minimum, label, color) in steps where value >= minimum { return (label, color) }
        return fallback
    }
    func recoveryFailures(in parent: NSStackView) {
        let failures = snapshot["failures"] as? [JSON] ?? []
        guard !failures.isEmpty, ["failed", "cooldown"].contains(snapshot["phase"] as? String ?? "") else { return }
        let (c, _) = panel("本轮失败记录", in: parent)
        for failure in failures {
            let item = hairRow(in: c, .vertical, padding: insets(10, 0), spacing: 2)
            text(str(failure["ssid"]) ?? "", in: item.content, size: 13.5, weight: .semibold)
            text(str(failure["reason"]) ?? "", in: item.content, size: 12, color: NetMateColors.secondary)
        }
    }
    func stripCell(_ title: String, _ value: String, _ sub: String, valueColor: NSColor = NetMateColors.ink, subColor: NSColor = NetMateColors.secondary, mono: Bool = true, in strip: NetMateStrip) {
        let divided = !strip.content.arrangedSubviews.isEmpty
        let cell = NetMateBox(.vertical, padding: NSEdgeInsets(top: 13, left: divided ? 16 : 0, bottom: 13, right: 10), spacing: 2)
        if divided { cell.leftRule = NetMateColors.line }
        strip.content.addArrangedSubview(cell)
        tag(title, in: cell.content, size: 11.5, color: NetMateColors.faint)
        let v = label(value, in: cell.content, size: 19, weight: .bold, color: valueColor, mono: mono)
        v.isSelectable = true
        tag(sub, in: cell.content, size: 11.5, color: subColor)
    }
    func metricStrip(_ n: JSON, in parent: NSStackView) {
        let sec = vstack(8, in: parent, fill: true)
        let head = hstack(8, in: sec, fill: true)
        label("实时无线指标", in: head, size: 12, weight: .bold, color: NetMateColors.secondary, tracking: 0.03)
        spacer(in: head)
        label("204 并发探测", in: head, size: 11.5, color: NetMateColors.faint, mono: true)

        let strip = NetMateStrip(); sec.addArrangedSubview(strip); fillWidth(strip, sec)
        if let rssi = int(n["rssi"]) {
            let percent = max(0, min(100, (rssi + 100) * 100 / 60))
            let g = grade(percent, [(75, "优秀", NetMateColors.excellent), (50, "良好", NetMateColors.good), (25, "一般", NetMateColors.fair)], ("较差", NetMateColors.poor))
            stripCell("信号强度", "\(percent)%", "\(rssi) dBm · \(g.0)", subColor: g.1, in: strip)
        } else {
            stripCell("信号强度", "未知", "--", mono: false, in: strip)
        }
        if let s = int(n["linkSpeed"]), s > 0 {
            let g = grade(s, [(500, "优秀", NetMateColors.excellent), (200, "良好", NetMateColors.good), (100, "一般", NetMateColors.fair), (50, "较差", NetMateColors.poor)], ("很差", NetMateColors.bad))
            stripCell("协商速率", "\(s)", "Mbps · \(g.0)", subColor: g.1, in: strip)
        } else {
            stripCell("协商速率", "未知", "--", mono: false, in: strip)
        }
        let ch = str(n["channel"]).map { "CH \($0)" } ?? "--"
        let band = "\(bandLabel(int(n["frequency"]) ?? 0)) 频段"
        stripCell("无线信道", ch, band, in: strip)
        let online = flag(snapshot["internetReachable"])
        let netSub = flag(snapshot["authenticated"]) ? "门户有效" : (flag(snapshot["requiresAuth"]) ? "待认证" : "直连模式")
        stripCell("外网状态", online ? "通畅" : "不可达", netSub, valueColor: online ? NetMateColors.ok : NetMateColors.bad, mono: false, in: strip)
    }
    func kvRow(_ key: String, _ value: String, mono: Bool, in parent: NSStackView) {
        let line = hairRow(in: parent, padding: insets(4, 0), spacing: 16, minHeight: 40)
        let k = tag(key, in: line.content, size: 13.5, color: NetMateColors.secondary)
        k.setContentHuggingPriority(.required, for: .horizontal)
        k.setContentCompressionResistancePriority(.required, for: .horizontal)
        let v = NSTextField(wrappingLabelWithString: value)
        v.isSelectable = true; v.alignment = .right; v.lineBreakMode = .byCharWrapping
        v.font = mono ? .monospacedSystemFont(ofSize: 12.5, weight: .medium) : .systemFont(ofSize: 13.5, weight: .medium)
        v.textColor = NetMateColors.text
        v.setContentHuggingPriority(.init(1), for: .horizontal)
        v.setContentCompressionResistancePriority(.init(249), for: .horizontal)
        line.content.addArrangedSubview(v)
    }
    func wifiDetails(_ n: JSON, in parent: NSStackView) {
        let (c, head) = panel("接口详情", in: parent)
        iconButton("arrow.clockwise", "刷新 WiFi 信息", in: head) { [weak self] in
            self?.request("snapshot") { value in if let value = value as? JSON { self?.applyState(value) } }
        }.quiet = true
        for (key, value, mono) in [("WiFi 名称", str(n["ssid"]), false), ("IPv4 地址", str(n["ipv4"]), true), ("IPv6 地址", str(n["ipv6"]), true),
                                   ("BSSID", str(n["bssid"]), true), ("WiFi 信道", str(n["channel"]), true), ("安全类型", str(n["security"]), false)] {
            kvRow(key, value ?? "未知", mono: mono, in: c)
        }
        guard flag(settingsValue["enableHeartbeat"]) else { return }
        var notes = [String]()
        if let message = str(snapshot["message"]), !message.isEmpty { notes.append(message) }
        if flag(snapshot["monitorDegraded"]) { notes.append("系统网络事件监听不可用，已改为定时检测") }
        if !notes.isEmpty {
            let row = hairRow(in: c, .vertical, padding: insets(10, 0))
            text(notes.joined(separator: "\n"), in: row.content, size: 12, color: NetMateColors.secondary)
        }
    }
    /// Wide hand-painted campus banner shared with the GTK and Android home pages.
    func campusPanorama(in parent: NSStackView) {
        let imageName = NetMateColors.isDark(window.effectiveAppearance)
            ? "NetMateCampusPanoramaNight" : "NetMateCampusPanorama"
        guard let image = NSImage(named: imageName) else { return }
        let view = NSImageView(image: image)
        view.imageScaling = .scaleAxesIndependently
        view.imageAlignment = .alignCenter
        view.setAccessibilityElement(true)
        view.setAccessibilityRole(.image)
        view.setAccessibilityLabel("校园湖畔水彩插画")
        view.setContentHuggingPriority(.required, for: .vertical)
        view.setContentCompressionResistancePriority(.required, for: .vertical)
        // Keep the intrinsic pixel size from widening the scroll view and its window.
        // The banner is constrained to the page column by fillWidth below.
        view.setContentHuggingPriority(.defaultLow, for: .horizontal)
        view.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        view.heightAnchor.constraint(equalToConstant: 156).isActive = true
        campusPanoramaView = view
        parent.addArrangedSubview(view)
        fillWidth(view, parent)
    }
    func heartbeatPaused(in parent: NSStackView) {
        let (c, _) = panel("心跳检测 (已暂停)", in: parent)
        let row = hairRow(in: c, .vertical, padding: insets(10, 0))
        text("当前未连接 WiFi，心跳检测功能暂停。连接到 WiFi 后将自动恢复检测。", in: row.content, size: 12, color: NetMateColors.secondary)
    }
    func switcher(current: JSON?, in parent: NSStackView) {
        let rules = list("wifiRules").sorted { (int($0["priority"]) ?? 10) < (int($1["priority"]) ?? 10) }
        guard !rules.isEmpty else { return }
        let switching = ["connecting", "authenticating", "verifying"].contains(snapshot["phase"] as? String ?? "")
        let (c, head) = panel("快速切换 WiFi", in: parent)
        tag("按优先级排序", in: head, size: 12, color: NetMateColors.faint)
        for wifi in rules {
            let id = str(wifi["id"]) ?? "", ssid = str(wifi["ssid"]) ?? ""
            let priority = int(wifi["priority"]) ?? 10
            let isCurrent = current.map { str($0["id"]) == id } ?? false
            let item = hairRow(in: c, padding: insets(10, 0), spacing: 12)
            let rank = label(String(format: "%02ld", priority), in: item.content, size: 14, weight: .bold,
                             color: isCurrent ? NetMateColors.text : NetMateColors.faint, mono: true)
            rank.widthAnchor.constraint(equalToConstant: 30).isActive = true
            let info = vstack(1, in: item.content, fill: false)
            info.setContentHuggingPriority(.init(1), for: .horizontal)
            info.setContentCompressionResistancePriority(.init(1), for: .horizontal)
            let name = tag(ssid, in: info, size: 13.5, weight: .semibold)
            let sub = tag((["优先级 \(priority)"] + [str(wifi["security"]), str(wifi["bssid"])].compactMap { $0 }).joined(separator: " · "),
                          in: info, size: 12, color: NetMateColors.secondary)
            for l in [name, sub] { l.setContentCompressionResistancePriority(.init(1), for: .horizontal) }
            let slot = hstack(0, in: item.content)
            slot.widthAnchor.constraint(equalToConstant: 86).isActive = true
            let auth = flag(wifi["requiresAuth"])
            badge(auth ? "校园网认证" : "直连网络", auth ? NetMateColors.text : NetMateColors.secondary,
                  border: auth ? NetMateColors.dockBorder : NetMateColors.line, in: slot)
            let end = hstack(4, in: item.content)
            end.widthAnchor.constraint(equalToConstant: 76).isActive = true
            spacer(in: end)
            if isCurrent {
                let cur = NetMateBadge("当前连接", NetMateColors.ok, border: .clear, size: 11.5, padding: insets(3, 8), radius: 5)
                cur.fill = NetMateColors.okSoft
                end.addArrangedSubview(cur)
            } else {
                let b = button("切换", in: end, name: "切换到 \(ssid)") { [weak self] in self?.request("connect", ["id": id]) }
                b.compact = true
                b.isEnabled = !switching
            }
        }
    }
    func startTicking() {
        guard !countdowns.isEmpty || !dockCountdowns.isEmpty else { return }
        tick()
        guard ticker == nil else { return }
        ticker = Timer.scheduledTimer(withTimeInterval: 1, repeats: true) { [weak self] timer in
            guard let self, !self.countdowns.isEmpty || !self.dockCountdowns.isEmpty else { timer.invalidate(); self?.ticker = nil; return }
            self.tick()
        }
    }
    func tick() {
        func remaining(_ key: String) -> Int64? {
            guard let deadline = (snapshot[key] as? NSNumber)?.int64Value else { return nil }
            return (max(0, deadline - nowMs()) + 999) / 1000
        }
        let interval = max(1, int(settingsValue["heartbeatIntervalSeconds"]) ?? 30)
        for (label, bar, heartbeat) in dockCountdowns {
            if heartbeat {
                if let s = remaining("nextHeartbeatAt"), s > 0 {
                    label.stringValue = "\(s)s 后检测"
                    bar?.fraction = max(0.05, min(1, 1 - CGFloat(min(Int(s), interval)) / CGFloat(interval)))
                } else {
                    label.stringValue = "检测中…"
                    bar?.fraction = 1
                }
            } else {
                if let s = remaining("nextRetryAt") {
                    label.stringValue = "剩余 \(s) 秒后重试"
                    bar?.fraction = 0.25
                } else {
                    label.stringValue = "等待重试"
                    bar?.fraction = 0
                }
            }
        }
        for (view, label, heartbeat) in countdowns {
            if heartbeat {
                if let s = remaining("nextHeartbeatAt"), s > 0 { label.stringValue = "\(s)s 后检测"; view.isHidden = false } else { view.isHidden = true }
            } else {
                if let s = remaining("nextRetryAt") { label.stringValue = "剩余 \(s) 秒后重试"; view.isHidden = false } else { view.isHidden = true }
            }
        }
    }
}
