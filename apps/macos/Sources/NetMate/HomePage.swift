import AppKit
import NetMateIPC

// MARK: 渲染入口与运行状态页
extension App {
    func scrolled(in parent: NSView) -> (NSScrollView, NSStackView) {
        let content = TopAlignedStack(); content.orientation = .vertical; content.alignment = .leading; content.spacing = 24
        content.edgeInsets = NSEdgeInsets(top: 0, left: 0, bottom: 24, right: 0)
        content.translatesAutoresizingMaskIntoConstraints = false
        let scroll = NSScrollView(); scroll.hasVerticalScroller = true; scroll.drawsBackground = false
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
    /// The page column: a title row on top and the remaining height for `body`.
    func layout(_ top: NSView?, _ body: NSView, gap: CGFloat = 32) {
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
        home = nil; homeSignature = ""; countdowns = []; updateLabel = nil; updateActions = nil
        changeHandlers = [:]; pageScroll = nil
        pageHost.subviews.forEach { $0.removeFromSuperview() }
        for (name, item) in navigation { item.selectedPage = name == page }
        renderedPage = page
        if page == "日志" { logsPage(); return }
        let titleRow = pageTitle(["运行状态": "运行状态", "配置设置": "配置设置"][page] ?? "关于")
        if page == "配置设置" { tag("修改后立即保存并生效", in: titleRow, size: 13, color: NetMateColors.secondary) }
        let (scroll, content) = scrolled(in: pageHost)
        layout(titleRow, scroll, gap: 8)
        pageScroll = scroll
        switch page {
        case "运行状态":
            // A group whose accessible name is the ready marker CI looks up.
            let group = vstack(22, in: content)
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

    /// Only the fields the home cards render; countdown deadlines are read live by `tick`.
    func homeSignatureValue() -> String {
        var s = snapshot
        for key in ["sequence", "logRevision", "notification", "revision"] { s.removeValue(forKey: key) }
        for key in ["nextHeartbeatAt", "nextRetryAt"] { s[key] = str(s[key]) != nil }
        let data = (try? JSONSerialization.data(withJSONObject: [s, config["revision"] ?? NSNull(), config.isEmpty] as [Any], options: [.sortedKeys])) ?? Data()
        return String(data: data, encoding: .utf8) ?? ""
    }
    /// "2023101234" → "2023 1012 34", printed like the number on a campus card.
    func cardNumber(_ username: String) -> String {
        let chars = Array(username)
        return stride(from: 0, to: chars.count, by: 4).map { String(chars[$0..<min($0 + 4, chars.count)]) }.joined(separator: " ")
    }
    // MARK: - 运行状态页
    // 只有页面结构或关键字段变化时才重建卡片；信号、速率和倒计时则保留
    // 原控件并原地 patch，避免高频快照导致闪烁和焦点丢失。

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
            text("正在检测 WiFi 连接...", in: loading, size: 20, weight: .bold, center: true)
            text("请稍候，正在检查网络连接状态", in: loading, size: 14, color: NetMateColors.secondary, center: true)
            return
        }
        let n = snapshot["network"] as? JSON ?? [:]
        let wifi = str(n["ssid"]) != nil
        let ssid = str(n["ssid"]) ?? ""
        let heartbeatOn = flag(settingsValue["enableHeartbeat"])
        let online = flag(snapshot["internetReachable"])
        let rule = wifi ? currentRule(n) : nil
        let accounts = wifi ? loginAccounts(n, rule) : []
        let number = accounts.first.flatMap { str($0["username"]) }.map(cardNumber)
        // Each extra account in the login order shows as one more card behind the front one.
        let backs = min(2, max(0, accounts.count - 1))
        var view: Face
        if !wifi {
            var notes = [("连接到 WiFi 后才能使用网络认证功能", "")]
            if heartbeatOn { notes.append(("心跳检测已暂停", "bad")) }
            view = Face(tone: "bad", void: true, issuer: "TUST · 校园网认证", place: "无 WiFi", status: "未连接 WiFi",
                        headline: "先连上 WiFi", body: "当前设备未连接到任何 WiFi 网络，请先连接 WiFi。",
                        meta: [("WiFi", "无"), ("心跳检测", heartbeatOn ? "已暂停" : "已关闭")], notes: notes)
        } else if rule == nil && !flag(snapshot["requiresAuth"]) {
            let sameName = list("wifiRules").contains { str($0["ssid"]) == ssid }
            view = Face(tone: "idle", void: true, issuer: "TUST · 未配置", place: ssid,
                        status: sameName ? "请选择当前 WiFi 规则" : "该 WiFi 未配置",
                        headline: sameName ? "选择 WiFi 规则" : "添加这个 WiFi",
                        body: sameName ? "同名 WiFi 身份信息不足或规则不匹配，请在配置设置中选择安全类型及 BSSID 后重试。" : "当前连接的 WiFi \"\(ssid)\" 尚未配置，请前往\"配置设置\"添加此 WiFi 的配置。",
                        meta: [("WiFi", ssid), ("WiFi 规则", sameName ? "未匹配" : "未配置")],
                        notes: [("点击左侧菜单的\"配置设置\"添加 WiFi 配置", "")])
        } else if !(rule.map({ flag($0["requiresAuth"]) }) ?? flag(snapshot["requiresAuth"])) {
            view = Face(tone: online ? "ok" : "warn", void: false, issuer: "TUST · 无需认证", place: ssid, status: "无需认证",
                        headline: online ? "互联网可达" : "互联网暂不可达",
                        body: online ? "当前 WiFi 无需校园网认证，互联网可达。" : "当前 WiFi 无需校园网认证，互联网暂不可达。",
                        meta: [("WiFi", ssid), ("WiFi 规则", "无需认证"), ("互联网", online ? "可达" : "不可达")],
                        notes: [("此 WiFi 已配置为「无需认证」", "gold"), ("如家庭 WiFi、手机热点等网络", "")])
        } else if accounts.isEmpty {
            view = Face(tone: "idle", void: true, issuer: "TUST · 校园网认证", place: ssid, status: "未配置账户",
                        headline: "还差一个账号", body: "该 WiFi 需要校园网认证，但尚未关联账户。请前往\"配置设置\"添加账户并关联到此 WiFi。",
                        meta: [("WiFi 规则", "需要认证"), ("关联账户", "无")],
                        notes: [("点击左侧菜单的\"配置设置\"添加账户并关联", "")])
            view.action = { [weak self] actions in
                _ = self?.button("添加认证账号", in: actions) { [weak self] in self?.go("配置设置") }
            }
        } else {
            let authenticated = flag(snapshot["authenticated"])
            let connecting = ["connecting", "authenticating", "verifying"].contains(snapshot["phase"] as? String ?? "")
            view = Face(tone: authenticated && online ? "ok" : "warn", void: false, backs: backs, issuer: "TUST · 校园网认证", place: ssid,
                        status: authenticated ? (online ? "已认证并联网" : "已认证，互联网不可达") : "需要认证",
                        headline: authenticated ? (online ? "一切正常" : "正在检查互联网") : (connecting ? "正在认证" : "等待认证"),
                        body: authenticated ? (online ? "当前 WiFi 已通过认证且可访问互联网。" : "门户已确认认证成功，正在检查互联网连接。") : "当前 WiFi 需要校园网认证，请点击下方按钮进行认证。",
                        meta: [("运营商", ispLabel(str(accounts[0]["isp"]) ?? "")), ("关联账户", "\(accounts.count) 个"),
                               ("WiFi 规则", rule != nil ? "需要认证" : "自动识别")],
                        notes: [(rule != nil ? "此 WiFi 已配置为「需要认证」" : "根据当前网络信息识别为校园网", "gold"), ("如校园网 CMCC/CUCC/CTCC", "")])
            view.action = { [weak self] actions in
                guard let self else { return }
                if authenticated {
                    self.button("断开连接", in: actions) { [weak self] in self?.request("logout") }
                } else if connecting {
                    let b = self.button("正在认证...", in: actions) {}
                    b.primary = true; b.isEnabled = false
                } else {
                    self.button("立即连接", in: actions) { [weak self] in self?.request("login") }
                }
            }
        }
        accountCard(view, number: number, in: home)
        if wifi { metricStrip(n, in: home) }
        // Two equal, top-aligned columns: 本轮尝试 and 网络详情 | 切换 WiFi.
        let cols = hstack(32, in: home, fill: true)
        cols.distribution = .fillEqually; cols.alignment = .top
        let left = vstack(24, in: cols, fill: false)
        recoveryFailures(in: left)
        if wifi { wifiDetails(n, in: left) } else if heartbeatOn { heartbeatPaused(in: left) }
        if left.arrangedSubviews.isEmpty { cols.removeArrangedSubview(left); left.removeFromSuperview() }
        switcher(current: rule, in: cols)
        if cols.arrangedSubviews.isEmpty { home.removeArrangedSubview(cols); cols.removeFromSuperview() }
        startTicking()
    }
    /// The same rule the agent applies: the most specific matching identity wins.
    func currentRule(_ n: JSON) -> JSON? {
        func score(_ w: JSON) -> Int { (str(w["bssid"]) == nil ? 0 : 1) + (str(w["security"]) == nil ? 0 : 1) }
        var best: JSON?
        for w in list("wifiRules") where networkMatches(n, w) {
            if best == nil || score(w) > score(best!) { best = w }
        }
        return best
    }
    /// resolveLoginAccounts: linked accounts in order, else the preferred account.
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
        // `.banner`: gold outline, the message in gold text, the action on the right.
        let banner = box(.horizontal, in: parent, padding: NSEdgeInsets(top: 8, left: 14, bottom: 8, right: 8), spacing: 12,
                         fill: nil, stroke: NetMateColors.gold, radius: 8)
        let message = tag("自动认证已暂停", in: banner.content, size: 14, weight: .semibold, color: NetMateColors.goldText)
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
    /// Copy for the home account card and the column beside it; an active recovery phase
    /// replaces the status, copy, meta and actions in `accountCard`.
    struct Face {
        /// Lamp colour: `ok`, `warn`, `bad` or `idle`.
        var tone: String
        /// An empty dashed outline instead of a card face: no WiFi, no rule or no account.
        var void: Bool
        /// Cards stacked behind the front one (0–2).
        var backs = 0
        var issuer: String
        var place: String
        var status: String
        var headline: String
        var body: String
        var meta: [(String, String)]
        /// Note text and its style: `gold`, `bad` or empty.
        var notes: [(String, String)]
        var action: ((NSStackView) -> Void)? = nil
    }
    /// The top of the home page: the account card deck on the left, headline, copy, notes and
    /// actions beside it. The magnetic stripe at the card's foot is the retry progress.
    func accountCard(_ initial: Face, number: String?, in parent: NSStackView) {
        var view = initial
        let phase = snapshot["phase"] as? String ?? ""
        let states: [String: (String, Bool)] = ["connecting": ("正在连接", false), "authenticating": ("正在认证", false), "verifying": ("正在确认联网", false),
                                                "cooldown": ("等待下一轮重连", true), "failed": ("连接失败", true), "cancelled": ("已取消", true)]
        // Notes stack one per line in the narrow column beside the card.
        let notes = vstack(6); notes.alignment = .leading
        let actions = hstack(8)
        var progress: (CGFloat, Int, Int)?
        if let state = states[phase] {
            let (status, failed) = state
            let target = str(snapshot["targetId"]).flatMap { id in list("wifiRules").first { str($0["id"]) == id }.flatMap { str($0["ssid"]) } }
            let ssid = target ?? str((snapshot["network"] as? JSON)?["ssid"]) ?? ""
            let allFailed = failed && !(snapshot["failures"] as? [JSON] ?? []).isEmpty
            view.void = false
            view.tone = failed ? "bad" : "warn"
            view.status = status
            view.headline = allFailed ? "所有 WiFi 连接失败" : "WiFi 自动重连"
            var lines = [String]()
            if !ssid.isEmpty { lines.append("目标 WiFi：\(ssid)") }
            if let message = str(snapshot["message"]), !message.isEmpty { lines.append(message) }
            view.body = lines.joined(separator: "\n")
            view.meta = []
            if !ssid.isEmpty { view.place = ssid; view.meta.append(("目标 WiFi", ssid)) }
            let attempt = int(snapshot["attempt"]) ?? 0, maxAttempts = int(snapshot["maxAttempts"]) ?? 0
            if maxAttempts > 0 {
                view.meta.append(("尝试", "第 \(attempt) / \(maxAttempts) 次"))
                progress = (max(0, min(1, CGFloat(attempt) / CGFloat(maxAttempts))), attempt, maxAttempts)
            }
            view.notes = []
            let countdown = note("", "")
            countdown.isHidden = true
            notes.addArrangedSubview(countdown)
            countdowns.append((countdown as NSView, countdown.label, false))
            if failed { button("立即重试", in: actions) { [weak self] in self?.request("retry") }.primary = true }
            if phase != "failed" && phase != "cancelled" { button("停止恢复", in: actions) { [weak self] in self?.request("stop_recovery") } }
            // The home action stays reachable; while connecting it would only repeat the title.
            if failed { view.action?(actions) }
        } else {
            view.action?(actions)
        }
        let hero = hstack(40, in: parent, fill: true)
        hero.alignment = .centerY
        let deck = NetMateDeck(backs: view.void ? 0 : view.backs, shadow: !view.void)
        hero.addArrangedSubview(deck)
        let card = NetMateCardFace(void: view.void)
        deck.addFace(card)
        let face = card.content
        let c = NetMateColors.self
        let ink = view.void ? c.text : c.faceText
        let muted = view.void ? c.secondary : c.faceText2
        // `.id-top`: issuer and place in 11.5 px, tracked 0.12 em.
        let top = hstack(12, in: face, fill: true)
        let issuer = label(view.issuer, in: top, size: 11.5, color: muted, tracking: 0.12)
        issuer.setContentCompressionResistancePriority(.required, for: .horizontal)
        spacer(in: top)
        let place = label(view.place, in: top, size: 11.5, color: muted, tracking: 0.12)
        place.setContentCompressionResistancePriority(.init(1), for: .horizontal)
        face.setCustomSpacing(18, after: top)
        let chip = NetMateChip(frame: .zero); chip.void = view.void
        face.addArrangedSubview(chip)
        face.setCustomSpacing(14, after: chip)
        // The lamp's 22 px box holds the 12 px dot and its 5 px ring; 8 + 5 keeps the 13 px gap.
        let status = hstack(8, in: face, fill: true)
        let lamp = NetMateLamp(frame: .zero); lamp.tone = view.tone
        status.addArrangedSubview(lamp)
        let title = label(view.status, in: status, size: 34, weight: .bold, color: ink, tracking: 0.01)
        title.setContentCompressionResistancePriority(.init(1), for: .horizontal)
        let gap = NSView(); gap.translatesAutoresizingMaskIntoConstraints = false
        gap.setContentHuggingPriority(.init(1), for: .vertical)
        gap.setContentCompressionResistancePriority(.init(1), for: .vertical)
        face.addArrangedSubview(gap)
        let real = !view.void && number != nil
        let digits = label(real ? number ?? "" : "•••• •••• ••", in: face, size: 19, color: view.void ? c.faint : c.faceText, tracking: 0.2, mono: true)
        digits.isSelectable = real
        face.setCustomSpacing(8, after: digits)
        let meta = hstack(26, in: face)
        meta.alignment = .top
        for (key, value) in view.meta {
            let cell = vstack(0, in: meta, fill: false)
            tag(key, in: cell, size: 11, color: muted)
            let v = tag(value, in: cell, size: 13, weight: .medium, color: ink)
            v.setContentCompressionResistancePriority(.init(1), for: .horizontal)
        }
        if let progress {
            let (fraction, attempt, maxAttempts) = progress
            let stripe = NetMateStripe(); stripe.fraction = fraction
            stripe.translatesAutoresizingMaskIntoConstraints = false
            stripe.setAccessibilityElement(true); stripe.setAccessibilityRole(.progressIndicator)
            stripe.setAccessibilityLabel("尝试进度"); stripe.setAccessibilityValue("\(attempt) / \(maxAttempts)")
            card.addSubview(stripe)
            NSLayoutConstraint.activate([
                stripe.leadingAnchor.constraint(equalTo: card.leadingAnchor), stripe.trailingAnchor.constraint(equalTo: card.trailingAnchor),
                stripe.bottomAnchor.constraint(equalTo: card.bottomAnchor), stripe.heightAnchor.constraint(equalToConstant: 6)
            ])
        }
        let side = vstack(12, in: hero, fill: false)
        side.setContentHuggingPriority(.init(1), for: .horizontal)
        side.setContentCompressionResistancePriority(.init(1), for: .horizontal)
        text(view.headline, in: side, size: 21, weight: .bold)
        if !view.body.isEmpty { text(view.body, in: side, size: 14, color: c.secondary) }
        for (value, kind) in view.notes { notes.addArrangedSubview(note(value, kind)) }
        if !notes.arrangedSubviews.isEmpty { side.addArrangedSubview(notes) }
        if !actions.arrangedSubviews.isEmpty { side.addArrangedSubview(actions) }
    }
    /// WifiReconnectFailedCard: per-network reasons once every WiFi has failed.
    func recoveryFailures(in parent: NSStackView) {
        let failures = snapshot["failures"] as? [JSON] ?? []
        guard !failures.isEmpty, ["failed", "cooldown"].contains(snapshot["phase"] as? String ?? "") else { return }
        let (c, _) = panel("本轮尝试", in: parent)
        for failure in failures {
            let item = hairRow(in: c, .vertical, padding: insets(10, 0), spacing: 2)
            text(str(failure["ssid"]) ?? "", in: item.content, size: 14, weight: .semibold)
            text(str(failure["reason"]) ?? "", in: item.content, size: 12.5, color: NetMateColors.secondary)
        }
    }
    /// One strip cell: caption above a value row; cells after the first carry a left hairline.
    func stripCell(_ title: String, in strip: NetMateStrip) -> NSStackView {
        let divided = !strip.content.arrangedSubviews.isEmpty
        let cell = NetMateBox(.vertical, padding: NSEdgeInsets(top: 9, left: divided ? 16 : 0, bottom: 0, right: 8), spacing: 2)
        if divided { cell.leftRule = NetMateColors.line }
        strip.content.addArrangedSubview(cell)
        let caption = tag(title, in: cell.content, size: 11.5, color: NetMateColors.secondary)
        caption.setContentCompressionResistancePriority(.init(1), for: .horizontal)
        let value = hstack(6, in: cell.content)
        value.alignment = .firstBaseline
        return value
    }
    /// Only the grade word carries the colour unless `color` says otherwise; the number stays in ink.
    func stripValue(_ value: String, color: NSColor = NetMateColors.ink, grade: (String, NSColor)? = nil, in row: NSStackView) {
        let v = tag(value, in: row, size: 18, weight: .bold, color: color)
        v.isSelectable = true
        v.setContentCompressionResistancePriority(.init(2), for: .horizontal)
        if let grade { tag(grade.0, in: row, size: 11.5, color: grade.1) }
    }
    /// Signal, speed, band, internet and heartbeat under one ink rule; the countdown label is the
    /// only view the one-second tick touches.
    func metricStrip(_ n: JSON, in parent: NSStackView) {
        let strip = NetMateStrip(); parent.addArrangedSubview(strip); fillWidth(strip, parent)
        var cell = stripCell("信号强度", in: strip)
        if let rssi = int(n["rssi"]) {
            let percent = max(0, min(100, (rssi + 100) * 100 / 60))
            stripValue("\(percent)%", grade: grade(percent, [(75, "优秀", NetMateColors.excellent), (50, "良好", NetMateColors.good), (25, "一般", NetMateColors.fair)], ("较差", NetMateColors.poor)), in: cell)
        } else { stripValue("未知", in: cell) }
        cell = stripCell("连接速度", in: strip)
        if let s = int(n["linkSpeed"]), s > 0 {
            stripValue("\(s) Mbps", grade: grade(s, [(500, "优秀", NetMateColors.excellent), (200, "良好", NetMateColors.good), (100, "一般", NetMateColors.fair), (50, "较差", NetMateColors.poor)], ("很差", NetMateColors.bad)), in: cell)
        } else { stripValue("未知", in: cell) }
        let f = int(n["frequency"]) ?? 0
        stripValue(f >= 5925 ? "6GHz" : (4900...5924).contains(f) ? "5GHz" : (2400...2500).contains(f) ? "2.4GHz" : "未知", in: stripCell("频段", in: strip))
        let online = flag(snapshot["internetReachable"])
        stripValue(online ? "可达" : "不可达", color: online ? NetMateColors.ok : NetMateColors.bad, in: stripCell("互联网", in: strip))
        guard flag(settingsValue["enableHeartbeat"]) else {
            stripValue("已关闭", color: NetMateColors.secondary, in: stripCell("心跳检测", in: strip)); return
        }
        cell = stripCell("心跳检测 · 每 \(int(settingsValue["heartbeatIntervalSeconds"]) ?? 30) 秒", in: strip)
        stripValue(online ? "正常" : "异常", color: online ? NetMateColors.ok : NetMateColors.bad, in: cell)
        let countdown = tag("", in: cell, size: 11.5, color: NetMateColors.secondary)
        countdown.font = .monospacedDigitSystemFont(ofSize: 11.5, weight: .regular)
        countdown.isHidden = true
        countdowns.append((countdown as NSView, countdown, true))
    }
    /// A `.kv` row: key on the left, the value right-aligned and char-wrapped.
    func kvRow(_ key: String, _ value: String, mono: Bool, in parent: NSStackView) {
        let line = hairRow(in: parent, padding: insets(4, 0), spacing: 16, minHeight: 42)
        let k = tag(key, in: line.content, size: 14, color: NetMateColors.secondary)
        k.setContentHuggingPriority(.required, for: .horizontal)
        k.setContentCompressionResistancePriority(.required, for: .horizontal)
        let v = NSTextField(wrappingLabelWithString: value)
        v.isSelectable = true; v.alignment = .right; v.lineBreakMode = .byCharWrapping
        v.font = mono ? .monospacedSystemFont(ofSize: 13, weight: .medium) : .systemFont(ofSize: 14, weight: .medium)
        v.textColor = NetMateColors.text
        v.setContentHuggingPriority(.init(1), for: .horizontal)
        v.setContentCompressionResistancePriority(.init(249), for: .horizontal)
        line.content.addArrangedSubview(v)
    }
    /// 网络详情: key/value rows with right-aligned values.
    func wifiDetails(_ n: JSON, in parent: NSStackView) {
        let (c, head) = panel("网络详情", in: parent)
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
            text(notes.joined(separator: "\n"), in: row.content, size: 12.5, color: NetMateColors.secondary)
        }
    }
    /// Left column while no WiFi is connected and heartbeat is enabled.
    func heartbeatPaused(in parent: NSStackView) {
        let (c, _) = panel("心跳检测 (已暂停)", in: parent)
        let row = hairRow(in: c, .vertical, padding: insets(10, 0))
        text("当前未连接 WiFi，心跳检测功能暂停。连接到 WiFi 后将自动恢复检测。", in: row.content, size: 12.5, color: NetMateColors.secondary)
    }
    /// WifiSwitcherCard: configured networks ordered by priority, in fixed columns so badges and
    /// actions line up: rank 44 | name and subtitle | badge 92 | action 70.
    func switcher(current: JSON?, in cols: NSStackView) {
        let rules = list("wifiRules").sorted { (int($0["priority"]) ?? 10) < (int($1["priority"]) ?? 10) }
        guard !rules.isEmpty else { return }
        let switching = ["connecting", "authenticating", "verifying"].contains(snapshot["phase"] as? String ?? "")
        let column = vstack(0, in: cols, fill: false)
        let (c, head) = panel("切换 WiFi", in: column)
        tag("按优先级排序", in: head, size: 12.5, color: NetMateColors.secondary)
        for wifi in rules {
            let id = str(wifi["id"]) ?? "", ssid = str(wifi["ssid"]) ?? ""
            let priority = int(wifi["priority"]) ?? 10
            let isCurrent = current.map { str($0["id"]) == id } ?? false
            let item = hairRow(in: c, padding: insets(10, 0), spacing: 12)
            let rank = label(String(format: "%02ld", priority), in: item.content, size: 21, weight: .bold,
                             color: isCurrent ? NetMateColors.gold : NetMateColors.faint, mono: true)
            rank.widthAnchor.constraint(equalToConstant: 44).isActive = true
            let info = vstack(1, in: item.content, fill: false)
            info.setContentHuggingPriority(.init(1), for: .horizontal)
            info.setContentCompressionResistancePriority(.init(1), for: .horizontal)
            let name = tag(ssid, in: info, size: 14, weight: .semibold)
            let sub = tag((["优先级 \(priority)"] + [str(wifi["security"]), str(wifi["bssid"])].compactMap { $0 }).joined(separator: " · "),
                          in: info, size: 12.5, color: NetMateColors.secondary)
            for l in [name, sub] { l.setContentCompressionResistancePriority(.init(1), for: .horizontal) }
            let slot = hstack(0, in: item.content)
            slot.widthAnchor.constraint(equalToConstant: 92).isActive = true
            let auth = flag(wifi["requiresAuth"])
            badge(auth ? "校园网认证" : "普通热点", auth ? NetMateColors.goldText : NetMateColors.secondary,
                  border: auth ? NetMateColors.gold : NetMateColors.line, in: slot)
            let end = hstack(4, in: item.content)
            end.widthAnchor.constraint(equalToConstant: 70).isActive = true
            spacer(in: end)
            if isCurrent {
                icon("checkmark", size: 12, color: NetMateColors.ok, in: end)
                tag("当前", in: end, size: 13, weight: .semibold, color: NetMateColors.ok)
            } else {
                let b = button("切换", in: end, name: "切换到 \(ssid)") { [weak self] in self?.request("connect", ["id": id]) }
                b.compact = true
                b.isEnabled = !switching
            }
        }
    }
    func startTicking() {
        guard !countdowns.isEmpty else { return }
        tick()
        guard ticker == nil else { return }
        ticker = Timer.scheduledTimer(withTimeInterval: 1, repeats: true) { [weak self] timer in
            guard let self, !self.countdowns.isEmpty, self.page == "运行状态" else { timer.invalidate(); self?.ticker = nil; return }
            self.tick()
        }
    }
    func tick() {
        func remaining(_ key: String) -> Int64? {
            guard let deadline = (snapshot[key] as? NSNumber)?.int64Value else { return nil }
            return (max(0, deadline - nowMs()) + 999) / 1000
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
