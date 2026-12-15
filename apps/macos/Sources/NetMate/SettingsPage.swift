import AppKit
import NetMateIPC

// MARK: 配置设置
extension App {
    /// `.set` with a number: the label on the left, field and stepper on the right; it saves
    /// 600 ms after the last change.
    func numberRow(_ key: String, _ title: String, _ range: ClosedRange<Int>, _ value: Int, in parent: NSStackView) {
        let line = hairRow(in: parent, padding: insets(10, 0), spacing: 24, minHeight: 46)
        let name = text(title, in: line.content, size: 14, weight: .medium)
        name.setContentHuggingPriority(.init(1), for: .horizontal)
        let field = inputField("\(value)", name: title)
        field.font = .monospacedDigitSystemFont(ofSize: 13.5, weight: .regular)
        field.alignment = .right
        field.widthAnchor.constraint(equalToConstant: 72).isActive = true
        let stepper = NSStepper(); stepper.minValue = Double(range.lowerBound); stepper.maxValue = Double(range.upperBound)
        stepper.increment = 1; stepper.valueWraps = false; stepper.integerValue = value
        stepper.setAccessibilityLabel(title)
        line.content.addArrangedSubview(field); line.content.addArrangedSubview(stepper)
        line.content.setCustomSpacing(4, after: field)
        let schedule: (Int) -> Void = { [weak self] number in
            guard let self else { return }
            self.debounces[key]?.invalidate()
            self.debounces[key] = Timer.scheduledTimer(withTimeInterval: 0.6, repeats: false) { [weak self] _ in
                guard let self else { return }
                self.debounces[key] = nil
                self.mutate(self.setting(key, number))
            }
        }
        onChange(field) { text in
            guard let number = Int(text.trimmingCharacters(in: .whitespaces)) else { return }
            let clamped = min(max(number, range.lowerBound), range.upperBound)
            stepper.integerValue = clamped; schedule(clamped)
        }
        bind(stepper) { [weak stepper, weak field] in
            guard let stepper else { return }
            field?.stringValue = "\(stepper.integerValue)"; schedule(stepper.integerValue)
        }
    }
    // MARK: - 配置设置页
    // 设置页编辑的是本地 config 草稿：输入立即反映到界面，经过防抖后
    // 才调用 save_config。因此保存失败时必须回读后台配置，不能假装已生效。

    func settingsPage(_ content: NSStackView) {
        guard !config.isEmpty else { text("加载中...", in: content); return }
        let settings = settingsValue
        pauseBanner(in: content)
        accounts(in: content)
        wifis(in: content)
        // Two columns as in the prototype: 通用设置 | 附近 WiFi and 通知设置.
        let cols = hstack(32, in: content, fill: true)
        cols.distribution = .fillEqually; cols.alignment = .top
        let left = vstack(24, in: cols, fill: false)
        let right = vstack(24, in: cols, fill: false)
        let general = section("通用设置", in: left).content
        for (key, title, desc) in [
            ("autoLaunch", "开机自动启动", ""),
            ("enableHeartbeat", "启用心跳检测", "按间隔检测网络；关闭后仅在 WiFi 变化时检测，另有 30 秒兜底检查"),
            ("autoReconnect", "断线自动重连", "认证失效时自动登录；WiFi 断开时按优先级重连已开启自动连接的 WiFi"),
            ("startupAutoConnect", "启动时自动连接", "启动时若未连接 WiFi，按优先级连接已配置的 WiFi"),
            ("keepCurrentConnection", "保持当前连接", "启动时已连接其他 WiFi 则不切换；关闭后切换到附近最高优先级的已配置 WiFi"),
            ("autoUpdate", "自动检查更新", "启动后自动检查新版本")
        ] {
            setRow(title, desc, flag(settings[key]), in: general) { [weak self] value in
                guard let self else { return }
                self.mutate(self.setting(key, value))
            }
        }
        var fields = [(String, String, ClosedRange<Int>)]()
        if flag(settings["enableHeartbeat"]) {
            fields.append(("heartbeatIntervalSeconds", "心跳检测间隔 (秒)", 5...300))
            fields.append(("heartbeatFailureThreshold", "连续失败阈值 (次，已在线后连续检测失败达到该次数才重新认证)", 1...10))
        }
        fields.append(("wifiReconnectRetries", "每个 WiFi 最多尝试次数（含首次）", 1...10))
        fields.append(("wifiReconnectCooldownMinutes", "冷却期时长 (分钟，全部 WiFi 失败后暂停重连；0 为不冷却)", 0...1440))
        for (key, title, range) in fields { numberRow(key, title, range, int(settings[key]) ?? range.lowerBound, in: general) }
        nearby(in: right)
        let notices = section("通知设置", in: right).content
        let current = settings["notificationSettings"] as? JSON ?? [:]
        for (key, title) in [("wifiDisconnected", "WiFi 断开"), ("reconnectSuccess", "自动重连成功"), ("reconnectFailed", "自动重连全部失败"), ("authRecovered", "认证恢复成功")] {
            setRow(title, "", (current[key] as? Bool) != false, in: notices) { [weak self] value in
                self?.mutate { c in
                    var s = c["settings"] as? JSON ?? [:]
                    var n = s["notificationSettings"] as? JSON ?? [:]
                    n[key] = value; s["notificationSettings"] = n; c["settings"] = s
                }
            }
        }
    }
    /// `.sec-note`: a small secondary line on its own hairline.
    func sectionNote(_ value: String, in parent: NSStackView) {
        let row = hairRow(in: parent, .vertical, padding: insets(10, 0))
        text(value, in: row.content, size: 12.5, color: NetMateColors.secondary)
    }
    func nearby(in content: NSStackView) {
        let (c, head) = panel("附近 WiFi", in: content)
        sectionNote("扫描附近网络，选择后添加配置或编辑已保存的网络。", in: c)
        let b = button(scanning ? "扫描中…" : "扫描附近 WiFi", in: head) { [weak self] in
            guard let self, !self.scanning else { return }
            self.scanning = true
            if let b = self.scanButton { b.title = "扫描中…"; b.isEnabled = false; b.invalidateIntrinsicContentSize() }
            self.request("scan", nil, { [weak self] value in
                guard let self else { return }
                self.scan = value as? [JSON] ?? []; self.scanning = false
                if self.page == "配置设置" { self.render() }
            }, failed: { [weak self] _ in
                guard let self else { return }
                self.scanning = false
                if let b = self.scanButton { b.title = "扫描附近 WiFi"; b.isEnabled = true; b.invalidateIntrinsicContentSize() }
            })
        }
        b.quiet = true
        b.isEnabled = !scanning; scanButton = b
        guard let networks = scan else { return }
        if networks.isEmpty { sectionNote("未发现网络，请确认 WiFi 已开启，或手动填写 WiFi 名称。", in: c); return }
        for n in networks {
            let saved = currentRule(n)
            let item = hairRow(in: c, padding: insets(9, 0), spacing: 12)
            var parts = [str(n["ssid"]) ?? ""]
            if let rssi = int(n["rssi"]) { parts.append("\(max(0, min(100, (rssi + 100) * 100 / 60)))%") }
            if let s = str(n["security"]) { parts.append(s) }
            if let b = str(n["bssid"]) { parts.append(b) }
            if saved != nil { parts.append("已保存") }
            let l = text(parts.joined(separator: " · "), in: item.content, size: 14)
            l.setContentHuggingPriority(.init(1), for: .horizontal)
            spacer(in: item.content)
            let ssid = str(n["ssid"]) ?? ""
            if let saved {
                let id = str(saved["id"])
                button("编辑", in: item.content, name: "编辑网络 \(ssid)") { [weak self] in
                    guard let self, let rule = self.list("wifiRules").first(where: { str($0["id"]) == id }) else { return }
                    self.wifiEditor(rule)
                }
            } else {
                button("选择", in: item.content, name: "选择网络 \(ssid)") { [weak self] in
                    guard let self else { return }
                    self.drafts["wifi.ssid"] = str(n["ssid"]) ?? ""
                    self.drafts["wifi.security"] = str(n["security"]) ?? ""
                    self.drafts["wifi.bssid"] = str(n["bssid"]) ?? ""
                    self.render()
                }
            }
        }
    }
    /// `.form-heading`: 12.5 px semibold, tracked, 16 above.
    func formHeading(_ title: String, in parent: NSStackView) {
        if let last = parent.arrangedSubviews.last { parent.setCustomSpacing(16, after: last) }
        let h = label(title, in: parent, size: 12.5, weight: .semibold, color: NetMateColors.secondary, tracking: 0.06)
        parent.setCustomSpacing(14, after: h)
    }
    func accounts(in content: NSStackView) {
        let panel = section("", in: content)
        // CI finds this page through the section's accessible name.
        panel.setAccessibilityElement(true); panel.setAccessibilityRole(.group)
        panel.setAccessibilityLabel("账号配置"); panel.setAccessibilityIdentifier("账号配置")
        let c = panel.content
        let head = sectionHead("账号管理", in: c)
        tag("按顺序依次认证", in: head, size: 12.5, color: NetMateColors.secondary)
        let accounts = list("accounts")
        if accounts.isEmpty { emptyBox("person.crop.circle", "暂无账号，请添加账号以使用登录功能", in: c) }
        for account in accounts {
            let item = hairRow(in: c, padding: insets(12, 0), spacing: 14)
            let id = str(account["id"])
            let isCurrent = id != nil && id == str(config["currentAccountId"])
            // A small card face: gold chip for the account in use, greyed out for the others.
            let mini = NetMateMiniCard(frame: .zero); mini.on = isCurrent
            item.content.addArrangedSubview(mini)
            let info = vstack(2, in: item.content, fill: false)
            info.setContentHuggingPriority(.init(1), for: .horizontal)
            info.setContentCompressionResistancePriority(.init(1), for: .horizontal)
            let username = str(account["username"]) ?? ""
            label(username, in: info, size: 14, weight: .semibold, color: NetMateColors.text, tracking: 0.06, mono: true)
            let sub = ([ispLabel(str(account["isp"]) ?? "")] + [str(account["serverUrl"])].compactMap { $0 }.filter { !$0.isEmpty }).joined(separator: " · ")
            tag(sub, in: info, size: 12.5, color: NetMateColors.secondary).setContentCompressionResistancePriority(.init(1), for: .horizontal)
            let actions = hstack(6, in: item.content)
            if isCurrent {
                let inuse = tag("使用中", in: actions, size: 12.5, weight: .semibold, color: NetMateColors.ok)
                actions.setCustomSpacing(12, after: inuse)
            } else {
                button("使用此账号", in: actions) { [weak self] in
                    self?.mutate { c in c["currentAccountId"] = id.map { $0 as Any } ?? NSNull() }
                }
            }
            button("编辑", in: actions, name: "编辑账号 \(username)") { [weak self] in self?.accountEditor(account) }
            iconButton("trash", "删除账号 \(username)", in: actions) { [weak self] in self?.removeAccount(id) }.destructive = true
        }
        formHeading("添加新账号", in: c)
        // Fields side by side as in the prototype: 用户名 | 密码 | 运营商, then server and the button.
        let fields = hstack(10, in: c, fill: true)
        fields.distribution = .fillEqually; fields.alignment = .top
        let user = draftEntry("account.username", "用户名", "用户名", "请输入学号/用户名", in: fields)
        let password = draftEntry("account.password", "密码", "密码", "请输入密码", secure: true, in: fields)
        let isp = formGroup("运营商", in: fields)
        let ispValues = ["campus", "cmcc", "cucc", "ctcc"]
        let ispSelect = dropdown(ispValues.map(ispLabel), name: "运营商", selected: ispValues.firstIndex(of: draft("account.isp", "campus")) ?? 0) { [weak self] index in
            self?.drafts["account.isp"] = ispValues[index]
        }
        isp.addArrangedSubview(ispSelect); fillWidth(ispSelect, isp)
        c.setCustomSpacing(10, after: fields)
        if drafts["account.server"] == nil { drafts["account.server"] = "http://10.10.102.50:801" }
        let submit = hstack(10, in: c, fill: true)
        submit.alignment = .bottom
        let server = draftEntry("account.server", "登录服务器地址", "登录服务器地址", "", in: submit)
        server.superview?.setContentHuggingPriority(.init(1), for: .horizontal)
        button("保存并添加账号", in: submit) { [weak self] in
            guard let self else { return }
            let username = user.stringValue.trimmingCharacters(in: .whitespaces)
            let secret = password.stringValue
            var error: String?
            if username.isEmpty || secret.isEmpty { error = "请输入用户名和密码" }
            else if self.list("accounts").contains(where: { str($0["username"]) == username }) { error = "该用户名已存在" }
            if let error { self.drafts["account.error"] = error; self.render(); return }
            self.drafts.removeValue(forKey: "account.error")
            let id = "account-\(nowMs())"
            let account: JSON = ["id": id, "name": username, "username": username,
                                 "serverUrl": server.stringValue.trimmingCharacters(in: .whitespaces),
                                 "isp": self.draft("account.isp", "campus"),
                                 "passwordEdit": ["action": "replace", "value": secret]]
            self.clearOnSave.append("account.")
            self.mutate { c in
                var list = c["accounts"] as? [JSON] ?? []; list.append(account); c["accounts"] = list
                if str(c["currentAccountId"]) == nil { c["currentAccountId"] = id }
            }
        }
        if let error = drafts["account.error"] {
            c.setCustomSpacing(10, after: submit)
            text(error, in: c, size: 13, color: NetMateColors.errorText)
        }
    }
    func removeAccount(_ id: String?) {
        mutate { c in
            c["accounts"] = (c["accounts"] as? [JSON] ?? []).filter { str($0["id"]) != id }
            if str(c["currentAccountId"]) == id { c["currentAccountId"] = NSNull() }
            c["wifiRules"] = (c["wifiRules"] as? [JSON] ?? []).map { rule -> JSON in
                var rule = rule
                rule["linkedAccountIds"] = (rule["linkedAccountIds"] as? [String] ?? []).filter { $0 != id }
                return rule
            }
        }
    }
    func sameIdentity(_ rule: JSON, _ ssid: String, _ security: String?, _ bssid: String?) -> Bool {
        guard str(rule["ssid"]) == ssid else { return false }
        if security == nil && bssid == nil { return true }
        return str(rule["security"]).map(normalizedSecurity) == security.map(normalizedSecurity)
            && str(rule["bssid"])?.lowercased() == bssid?.lowercased()
    }
    func wifis(in content: NSStackView) {
        let c = section("WiFi 配置", in: content).content
        sectionNote("配置WiFi网络及其连接选项。新添加的WiFi默认启用自动重连，WiFi断开后会自动尝试重新连接。点击刷新图标按钮可切换自动重连状态。", in: c)
        let accounts = list("accounts")
        let rules = list("wifiRules")
        if rules.isEmpty { emptyBox("wifi", "暂无 WiFi 配置", in: c) }
        for wifi in rules {
            let item = hairRow(in: c, padding: insets(11, 0), spacing: 12)
            let ssid = str(wifi["ssid"]) ?? ""
            let auth = flag(wifi["requiresAuth"]), auto = flag(wifi["autoConnect"])
            let priority = int(wifi["priority"]) ?? 10
            let rank = label(String(format: "%02ld", priority), in: item.content, size: 21, weight: .bold, color: NetMateColors.gold, mono: true)
            rank.widthAnchor.constraint(equalToConstant: 44).isActive = true
            rank.toolTip = "优先级 \(priority)"
            let info = vstack(2, in: item.content, fill: false)
            info.setContentHuggingPriority(.init(1), for: .horizontal)
            info.setContentCompressionResistancePriority(.init(1), for: .horizontal)
            tag(ssid, in: info, size: 14, weight: .semibold).setContentCompressionResistancePriority(.init(1), for: .horizontal)
            var sub = [String]()
            if auth {
                let linked = (wifi["linkedAccountIds"] as? [String] ?? []).compactMap { id in accounts.first { str($0["id"]) == id } }
                    .map { "\(str($0["username"]) ?? "") (\(ispLabel(str($0["isp"]) ?? "")) - \(str($0["serverUrl"]) ?? ""))" }
                if linked.isEmpty { text("未关联账号（账号可能已删除）", in: info, size: 12.5, color: NetMateColors.errorText) }
                else { sub.append("关联账号: \(linked.joined(separator: "，"))") }
            }
            sub.append(auto ? "断开后自动重连" : "手动连接")
            text(sub.joined(separator: " · "), in: info, size: 12.5, color: NetMateColors.secondary)
            if auth { badge("需要认证", NetMateColors.goldText, border: NetMateColors.gold, in: item.content) }
            else { badge("无需认证", NetMateColors.secondary, border: NetMateColors.line, in: item.content) }
            let actions = hstack(8, in: item.content)
            let id = str(wifi["id"]) ?? ""
            let toggle = iconButton("arrow.clockwise", auto ? "禁用 \(ssid) 自动重连" : "启用 \(ssid) 自动重连", in: actions) { [weak self] in
                self?.mutate { c in
                    c["wifiRules"] = (c["wifiRules"] as? [JSON] ?? []).map { w -> JSON in
                        var w = w; if str(w["id"]) == id { w["autoConnect"] = !flag(w["autoConnect"]) }; return w
                    }
                }
            }
            toggle.tint = auto ? NetMateColors.ok : NetMateColors.secondary
            button("连接", in: actions, name: "连接 \(ssid)") { [weak self] in self?.request("connect", ["id": id]) }
            button("编辑", in: actions, name: "编辑 WiFi \(ssid)") { [weak self] in self?.wifiEditor(wifi) }
            iconButton("trash", "删除 WiFi \(ssid)", in: actions) { [weak self] in
                self?.mutate { c in c["wifiRules"] = (c["wifiRules"] as? [JSON] ?? []).filter { str($0["id"]) != id } }
            }.destructive = true
        }
        formHeading("添加 WiFi", in: c)
        let ssid = draftEntry("wifi.ssid", "WiFi 名称 (SSID)", "WiFi 名称", "请输入 WiFi 名称", in: c)
        let security = draftEntry("wifi.security", "安全类型（留空自动识别）", "安全类型", "WPA2 / WPA3 / WPA2-WPA3 / Open", in: c)
        let bssid = draftEntry("wifi.bssid", "BSSID（可选，限定接入点）", "BSSID", "aa:bb:cc:dd:ee:ff", in: c)
        let password = draftEntry("wifi.password", "WiFi 密码", "WiFi 密码", "请输入 WiFi 密码（可选）", secure: true, in: c)
        let auth = draft("wifi.auth", "1") == "1"
        for (key, title, desc, value) in [("wifi.auth", "需要校园网认证", "关闭则视为家庭/热点网络", auth),
                                          ("wifi.auto", "断开后自动重连", "关闭后需手动连接此 WiFi", draft("wifi.auto", "1") == "1")] {
            checkRow(title, desc, value, in: c) { [weak self] on in
                guard let self else { return }
                self.drafts[key] = on ? "1" : "0"
                if key == "wifi.auth" { self.drafts.removeValue(forKey: "wifi.account"); self.render() }
            }
        }
        if auth {
            let group = formGroup("关联账号", in: c)
            if accounts.isEmpty {
                let warning = box(.vertical, in: group, padding: insets(8, 12), fill: nil, stroke: NetMateColors.warn, radius: 8)
                text("请先在上方「账号管理」添加账号", in: warning.content, size: 13.5, color: NetMateColors.warn)
            } else {
                let tiles = NSHashTable<NetMateTile>.weakObjects()
                let selected = draft("wifi.account")
                for account in accounts {
                    let id = str(account["id"]) ?? "", name = str(account["username"]) ?? ""
                    let tile = NetMateTile(); tile.selected = selected == id
                    tile.setAccessibilityLabel("选择账号 \(name)")
                    tag(name, in: tile.content, size: 14, weight: .semibold)
                    tag("\(ispLabel(str(account["isp"]) ?? "")) · \(str(account["serverUrl"]) ?? "")", in: tile.content, size: 12, color: NetMateColors.secondary)
                    tile.onPress = { [weak self, weak tile] in
                        self?.drafts["wifi.account"] = id
                        for other in tiles.allObjects { other.selected = other === tile }
                    }
                    tiles.add(tile)
                    group.addArrangedSubview(tile); fillWidth(tile, group)
                }
            }
        }
        let group = formGroup("优先级", in: c)
        let line = hstack(4, in: group)
        let priority = inputField(draft("wifi.priority", "10"), name: "WiFi 优先级")
        priority.font = .monospacedDigitSystemFont(ofSize: 13.5, weight: .regular)
        priority.widthAnchor.constraint(equalToConstant: 140).isActive = true
        let stepper = NSStepper(); stepper.minValue = 1; stepper.maxValue = 99; stepper.increment = 1
        stepper.integerValue = Int(draft("wifi.priority", "10")) ?? 10
        stepper.setAccessibilityLabel("WiFi 优先级")
        line.addArrangedSubview(priority); line.addArrangedSubview(stepper)
        onChange(priority) { [weak self, weak stepper] value in
            self?.drafts["wifi.priority"] = value
            if let n = Int(value) { stepper?.integerValue = n }
        }
        bind(stepper) { [weak self, weak stepper, weak priority] in
            guard let stepper else { return }
            priority?.stringValue = "\(stepper.integerValue)"; self?.drafts["wifi.priority"] = "\(stepper.integerValue)"
        }
        text("数字越小优先级越高（1=最高，99=最低，默认=10）", in: group, size: 12.5, color: NetMateColors.secondary)
        if let error = drafts["wifi.error"] {
            let message = text(error, in: c, size: 13, color: NetMateColors.errorText)
            c.setCustomSpacing(10, after: message)
        }
        let add = button("添加 WiFi", in: c) { [weak self] in
            guard let self else { return }
            let name = ssid.stringValue.trimmingCharacters(in: .whitespaces)
            let secret = password.stringValue
            let typed = security.stringValue.trimmingCharacters(in: .whitespaces)
            let resolved: String? = !secret.isEmpty && (typed.isEmpty || typed.lowercased() == "open") ? "WPA2" : (typed.isEmpty ? nil : typed)
            let typedBssid = bssid.stringValue.trimmingCharacters(in: .whitespaces)
            let ap: String? = typedBssid.isEmpty ? nil : typedBssid
            let auth = self.draft("wifi.auth", "1") == "1"
            let account = self.draft("wifi.account")
            // Without a typed security or BSSID any rule with the same name counts as a duplicate.
            let loose = typed.isEmpty && ap == nil
            let exists = self.list("wifiRules").contains { loose ? self.sameIdentity($0, name, nil, nil) : self.sameIdentity($0, name, resolved, ap) }
            var error: String?
            if name.isEmpty { error = "请输入 WiFi 名称" }
            else if exists { error = "该 WiFi 配置已存在" }
            else if auth && account.isEmpty { error = "需要认证的 WiFi 必须选择关联账号" }
            if let error { self.drafts["wifi.error"] = error; self.render(); return }
            self.drafts.removeValue(forKey: "wifi.error")
            let rule: JSON = [
                "id": "wifi-\(nowMs())", "ssid": name,
                "passwordEdit": secret.isEmpty ? ["action": "clear"] : ["action": "replace", "value": secret],
                "security": resolved.map { $0 as Any } ?? NSNull(), "bssid": ap.map { $0 as Any } ?? NSNull(),
                "priority": min(max(Int(self.draft("wifi.priority", "10")) ?? 10, 1), 99),
                "autoConnect": self.draft("wifi.auto", "1") == "1", "requiresAuth": auth,
                "linkedAccountIds": auth ? [account] : [String]()
            ]
            self.clearOnSave.append("wifi.")
            self.mutate { c in var list = c["wifiRules"] as? [JSON] ?? []; list.append(rule); c["wifiRules"] = list }
        }
        add.isEnabled = !(auth && accounts.isEmpty)
    }
}

// MARK: 配置编辑弹窗
extension App {
    func makeSheet(_ title: String, height: CGFloat = 620) -> (NSWindow, NSStackView) {
        let sheet = NSWindow(contentRect: NSRect(x: 0, y: 0, width: 520, height: height), styleMask: [.titled, .closable], backing: .buffered, defer: false)
        // The app holds the sheet; AppKit must not release it on close as well.
        sheet.isReleasedWhenClosed = false
        sheet.title = title; sheet.delegate = self
        let background = NetMateBackground()
        sheet.contentView = background
        let (scroll, box) = scrolled(in: background)
        box.spacing = 8
        box.edgeInsets = NSEdgeInsets(top: 28, left: 32, bottom: 28, right: 32)
        NSLayoutConstraint.activate([
            scroll.leadingAnchor.constraint(equalTo: background.leadingAnchor), scroll.trailingAnchor.constraint(equalTo: background.trailingAnchor),
            scroll.topAnchor.constraint(equalTo: background.topAnchor), scroll.bottomAnchor.constraint(equalTo: background.bottomAnchor)
        ])
        cardTitle(title, in: box)
        window.beginSheet(sheet)
        return (sheet, box)
    }
    func passwordEdit(_ field: NSTextField, _ clear: NSButton) -> JSON {
        if clear.state == .on { return ["action": "clear"] }
        if field.stringValue.isEmpty { return ["action": "keep"] }
        return ["action": "replace", "value": field.stringValue]
    }
    func putItem(_ field: String, _ item: JSON) {
        mutate { c in
            var items = c[field] as? [JSON] ?? []
            if let i = items.firstIndex(where: { str($0["id"]) == str(item["id"]) }) { items[i] = item } else { items.append(item) }
            c[field] = items
        }
    }
    func accountEditor(_ old: JSON) {
        let (sheet, b) = makeSheet("编辑账号")
        let name = entry("显示名称", str(old["name"]) ?? "", in: b)
        let user = entry("用户名", str(old["username"]) ?? "", in: b)
        let pw = entry("密码（留空保留）", "", secure: true, in: b)
        let clear = check("清空已保存密码", false, in: b)
        let server = entry("登录服务器地址", str(old["serverUrl"]) ?? "", in: b)
        let group = formGroup("运营商", in: b)
        let values = ["campus", "cmcc", "cucc", "ctcc"]
        let isp = dropdown(values.map(ispLabel), name: "运营商", selected: values.firstIndex(of: str(old["isp"]) ?? "") ?? 0)
        group.addArrangedSubview(isp); fillWidth(isp, group)
        let actions = hstack(8, in: b)
        let id = old["id"] ?? NSNull()
        button("保存", in: actions) { [weak self] in
            guard let self else { return }
            self.putItem("accounts", ["id": id, "name": name.stringValue, "username": user.stringValue.trimmingCharacters(in: .whitespaces),
                                      "serverUrl": server.stringValue.trimmingCharacters(in: .whitespaces),
                                      "isp": values[max(0, isp.indexOfSelectedItem)], "passwordEdit": self.passwordEdit(pw, clear)])
            self.closeSheet(sheet)
        }
        button("删除账号", in: actions) { [weak self] in self?.removeAccount(str(id)); self?.closeSheet(sheet) }
        button("取消", in: actions) { [weak self] in self?.closeSheet(sheet) }
    }
    func wifiEditor(_ old: JSON) {
        let (sheet, b) = makeSheet("编辑 WiFi", height: 680)
        let ssid = entry("WiFi 名称 (SSID)", str(old["ssid"]) ?? "", in: b)
        let pw = entry("WiFi 密码（留空保留）", "", secure: true, in: b)
        let clear = check("清空密码（开放网络）", false, in: b)
        let sec = entry("安全类型（留空自动识别）", str(old["security"]) ?? "", in: b)
        let bssid = entry("BSSID（可选，限定接入点）", str(old["bssid"]) ?? "", in: b)
        let priority = entry("优先级", "\(int(old["priority"]) ?? 10)", in: b)
        priority.setAccessibilityLabel("WiFi 优先级")
        let auto = check("断开后自动重连", flag(old["autoConnect"]), in: b)
        let auth = check("需要校园网认证", flag(old["requiresAuth"]), in: b)
        let group = formGroup("关联账号（按下面顺序尝试；可调整序号）", in: b)
        let ids = old["linkedAccountIds"] as? [String] ?? []
        var linked = [(String, NSButton, NSTextField)]()
        for account in list("accounts") {
            let id = str(account["id"]) ?? ""
            let line = hstack(12, in: group, fill: true)
            let title = str(account["name"]).flatMap { $0.isEmpty ? nil : $0 } ?? str(account["username"]) ?? "账号"
            let checked = check(title, ids.contains(id), in: line)
            checked.setContentHuggingPriority(.init(1), for: .horizontal)
            let order = inputField("\((ids.firstIndex(of: id) ?? 99) + 1)", name: "\(title) 尝试顺序")
            order.widthAnchor.constraint(equalToConstant: 80).isActive = true
            line.addArrangedSubview(order)
            linked.append((id, checked, order))
        }
        let actions = hstack(8, in: b)
        let id = old["id"] ?? NSNull()
        button("保存", in: actions) { [weak self] in
            guard let self else { return }
            let order = linked.filter { $0.1.state == .on }.sorted { $0.2.integerValue < $1.2.integerValue }.map { $0.0 }
            let security = sec.stringValue.trimmingCharacters(in: .whitespaces)
            let ap = bssid.stringValue.trimmingCharacters(in: .whitespaces)
            self.putItem("wifiRules", [
                "id": id, "ssid": ssid.stringValue.trimmingCharacters(in: .whitespaces), "passwordEdit": self.passwordEdit(pw, clear),
                "security": security.isEmpty ? NSNull() : security as Any, "bssid": ap.isEmpty ? NSNull() : ap as Any,
                "priority": min(max(priority.integerValue, 1), 99), "autoConnect": auto.state == .on,
                "requiresAuth": auth.state == .on, "linkedAccountIds": order
            ])
            self.closeSheet(sheet)
        }
        button("删除网络", in: actions) { [weak self] in
            self?.mutate { c in c["wifiRules"] = (c["wifiRules"] as? [JSON] ?? []).filter { str($0["id"]) != str(id) } }
            self?.closeSheet(sheet)
        }
        button("取消", in: actions) { [weak self] in self?.closeSheet(sheet) }
    }
}
