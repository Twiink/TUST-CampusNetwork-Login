import AppKit
import NetMateIPC

private let defaultPortalURL = "http://10.10.102.50:801"
private let ispValues = ["campus", "cmcc", "cucc", "ctcc"]

/// Preserve the strongest AP as the representative and keep the other addresses for rule matching.
private func scanGroups(_ networks: [JSON]) -> [[JSON]] {
    struct Identity: Hashable {
        var ssid: String
        var security: String?
    }
    var groups = [[JSON]]()
    var indices = [Identity: Int]()
    for network in networks.sorted(by: { (int($0["rssi"]) ?? Int.min) > (int($1["rssi"]) ?? Int.min) }) {
        guard let ssid = str(network["ssid"]), !ssid.isEmpty else { continue }
        let key = Identity(ssid: ssid, security: str(network["security"]).map(normalizedSecurity))
        if let index = indices[key] { groups[index].append(network) }
        else { indices[key] = groups.count; groups.append([network]) }
    }
    return groups
}

extension App {
    func numberField(_ value: String, _ name: String, placeholder: String = "") -> NSTextField {
        let field = inputField(value, placeholder: placeholder, name: name)
        field.font = .monospacedDigitSystemFont(ofSize: 13.5, weight: .regular)
        field.alignment = .center
        return field
    }

    private func numberRow(_ key: String, _ title: String, detail: String, unit: String,
                           range: ClosedRange<Int>, value: Int, in parent: NSStackView) {
        let line = hairRow(in: parent, padding: insets(10, 0), spacing: 8, minHeight: 62)
        let copy = vstack(2, in: line.content, fill: false)
        copy.setContentHuggingPriority(.init(1), for: .horizontal)
        text(title, in: copy, size: 14, weight: .medium)
        text(detail, in: copy, size: 12, color: NetMateColors.secondary)
        let field = numberField("\(value)", title, placeholder: "\(range.lowerBound)–\(range.upperBound)")
        field.widthAnchor.constraint(equalToConstant: 64).isActive = true
        line.content.addArrangedSubview(field)
        let suffix = tag(unit, in: line.content, size: 12, color: NetMateColors.secondary)
        suffix.widthAnchor.constraint(equalToConstant: 28).isActive = true

        let save: (Int) -> Void = { [weak self] number in
            guard let self, self.saving || int(self.settingsValue[key]) != number else { return }
            self.mutate(self.setting(key, number))
        }
        onChange(field) { [weak self] raw in
            guard let self else { return }
            self.debounces.removeValue(forKey: key)?.invalidate()
            guard let number = Int(raw.trimmingCharacters(in: .whitespaces)), range.contains(number) else { return }
            self.debounces[key] = Timer.scheduledTimer(withTimeInterval: 0.6, repeats: false) { [weak self] _ in
                self?.debounces[key] = nil
                save(number)
            }
        }
        bind(field) { [weak self, weak field] in
            guard let self, let field else { return }
            self.debounces.removeValue(forKey: key)?.invalidate()
            if let number = Int(field.stringValue.trimmingCharacters(in: .whitespaces)), range.contains(number) {
                save(number)
            } else {
                field.stringValue = "\(int(self.settingsValue[key]) ?? value)"
            }
        }
    }

    private func settingsCard(_ title: String, in parent: NSStackView) -> NetMateBox {
        let card = box(.vertical, in: parent, padding: insets(12, 16), spacing: 8,
                       fill: NetMateColors.ground, stroke: NetMateColors.line, radius: 12)
        if !title.isEmpty { tag(title, in: card.content, size: 16, weight: .bold) }
        return card
    }

    func settingsPage(_ content: NSStackView) {
        guard !config.isEmpty else { text("加载中…", in: content); return }
        let settings = settingsValue
        pauseBanner(in: content)
        setupGuide(in: content)
        accounts(in: content)
        wifis(in: content)

        let general = settingsCard("通用设置", in: content).content
        let flags = [
            ("autoLaunch", "开机自动启动", "登录系统时自动启动 NetMate"),
            ("enableHeartbeat", "启用心跳检测", "按间隔探测网络连通性"),
            ("autoReconnect", "断线自动重连", "认证失效时自动重登"),
            ("startupAutoConnect", "启动时自动连接", "未连 WiFi 时按优先级连接"),
            ("keepCurrentConnection", "保持当前连接", "启动时保留已连接的其他 WiFi"),
            ("autoUpdate", "自动检查更新", "启动后自动检查新版本"),
        ]
        let toggles = flags.map { key, title, detail in
            let cell = vstack(0)
            setRow(title, detail, flag(settings[key]), in: cell) { [weak self] value in
                guard let self else { return }
                self.mutate(self.setting(key, value))
            }
            return cell
        }
        grid(toggles, columns: 2, in: general, spacing: 16)

        let timing = settingsCard("检测与重连参数", in: content).content
        var fields: [(String, String, String, String, ClosedRange<Int>)] = []
        if flag(settings["enableHeartbeat"]) {
            fields.append(("heartbeatIntervalSeconds", "心跳检测间隔", "5–300 秒", "秒", 5...300))
            fields.append(("heartbeatFailureThreshold", "连续失败阈值", "达到阈值后重新认证", "次", 1...10))
        }
        fields.append(("wifiReconnectRetries", "单网络尝试次数", "单个 WiFi 最多尝试 1–10 次", "次", 1...10))
        fields.append(("wifiReconnectCooldownMinutes", "重连冷却时长", "0 分钟表示不冷却", "分钟", 0...1440))
        let numbers = fields.map { key, title, detail, unit, range in
            let cell = vstack(0)
            numberRow(key, title, detail: detail, unit: unit, range: range,
                      value: int(settings[key]) ?? range.lowerBound, in: cell)
            return cell
        }
        grid(numbers, columns: 2, in: timing, spacing: 16)

        let notices = settingsCard("通知设置", in: content).content
        let current = settings["notificationSettings"] as? JSON ?? [:]
        let options = [("wifiDisconnected", "WiFi 断开"), ("reconnectSuccess", "自动重连成功"),
                       ("reconnectFailed", "自动重连全部失败"), ("authRecovered", "认证恢复成功")]
        let switches = options.map { key, title in
            let cell = vstack(0)
            setRow(title, "", (current[key] as? Bool) != false, in: cell) { [weak self] value in
                self?.mutate { config in
                    var settings = config["settings"] as? JSON ?? [:]
                    var notices = settings["notificationSettings"] as? JSON ?? [:]
                    notices[key] = value
                    settings["notificationSettings"] = notices
                    config["settings"] = settings
                }
            }
            return cell
        }
        grid(switches, columns: 2, in: notices, spacing: 16)
    }

    private func setupGuide(in parent: NSStackView) {
        let hasAccount = !list("accounts").isEmpty
        let hasWifi = !list("wifiRules").isEmpty
        guard !hasAccount || !hasWifi else { return }
        let guide = settingsCard("首次配置", in: parent).content
        let steps = hstack(16, in: guide, fill: true)
        steps.distribution = .fillEqually
        for (done, title, action) in [
            (hasAccount, hasAccount ? "校园网账号已就绪" : "添加校园网账号", { [weak self] in self?.accountEditor() }),
            (hasWifi, hasWifi ? "守护 WiFi 已添加" : "添加需要守护的 WiFi", { [weak self] in
                guard let self else { return }
                self.wifiEditor(network: self.snapshot["network"] as? JSON)
            }),
        ] as [(Bool, String, () -> Void)] {
            let row = hstack(8, in: steps)
            text(title, in: row, size: 13, weight: .medium)
            spacer(in: row)
            if !done { button("去添加", in: row, name: title, action) }
        }
    }

    private func accounts(in parent: NSStackView) {
        let panel = settingsCard("", in: parent)
        panel.setAccessibilityElement(true)
        panel.setAccessibilityRole(.group)
        panel.setAccessibilityLabel("账号配置")
        panel.setAccessibilityIdentifier("账号配置")
        let card = panel.content
        let head = hstack(8, in: card, fill: true)
        tag("校园网账号", in: head, size: 16, weight: .bold)
        spacer(in: head)
        button("添加账号", in: head) { [weak self] in self?.accountEditor() }

        let accounts = list("accounts")
        if accounts.isEmpty {
            text("添加学号和密码后，连接校园网时可自动认证。", in: card, size: 13, color: NetMateColors.secondary)
        }
        for account in accounts {
            let id = str(account["id"])
            let current = id != nil && id == str(config["currentAccountId"])
            let username = str(account["username"]) ?? ""
            let item = hairRow(in: card, padding: insets(8, 0))
            let info = vstack(2, in: item.content, fill: false)
            info.setContentHuggingPriority(.init(1), for: .horizontal)
            tag(username, in: info, size: 14, weight: .semibold)
            let details = [ispLabel(str(account["isp"]) ?? ""), str(account["serverUrl"]) ?? ""]
            text(details.filter { !$0.isEmpty }.joined(separator: " · "), in: info, size: 12, color: NetMateColors.secondary)
            if current {
                tag("默认账号", in: item.content, size: 12.5, weight: .semibold, color: NetMateColors.ok)
            } else {
                button("设为默认", in: item.content) { [weak self] in
                    self?.mutate { config in config["currentAccountId"] = id.map { $0 as Any } ?? NSNull() }
                }
            }
            button("编辑", in: item.content, name: "编辑账号 \(username)") { [weak self] in self?.accountEditor(account) }
            iconButton("trash", "删除账号 \(username)", in: item.content) { [weak self] in
                self?.removeAccount(id)
            }.destructive = true
        }
    }

    private func removeAccount(_ id: String?) {
        mutate { config in
            config["accounts"] = (config["accounts"] as? [JSON] ?? []).filter { str($0["id"]) != id }
            if str(config["currentAccountId"]) == id { config["currentAccountId"] = NSNull() }
            config["wifiRules"] = (config["wifiRules"] as? [JSON] ?? []).map { rule -> JSON in
                var rule = rule
                rule["linkedAccountIds"] = (rule["linkedAccountIds"] as? [String] ?? []).filter { $0 != id }
                return rule
            }
        }
    }

    private func wifis(in parent: NSStackView) {
        let card = settingsCard("", in: parent).content
        let head = hstack(8, in: card, fill: true)
        tag("WiFi 网络", in: head, size: 16, weight: .bold)
        spacer(in: head)
        let scanControl = button(scanning ? "扫描中…" : "扫描附近 WiFi", in: head) { [weak self] in self?.scanNearby() }
        scanControl.isEnabled = !scanning
        scanButton = scanControl
        button("添加 WiFi", in: head) { [weak self] in self?.wifiEditor() }

        let quick = hstack(8, in: card, fill: true)
        wifiQuickAdd = quick
        renderWifiQuickAdd()
        if let scan { nearby(scanGroups(scan), in: card) }

        let rules = list("wifiRules").sorted { (int($0["priority"]) ?? 10) < (int($1["priority"]) ?? 10) }
        if rules.isEmpty { text("暂无已配置的 WiFi 网络", in: card, size: 13, color: NetMateColors.secondary) }
        let accounts = list("accounts")
        for wifi in rules {
            let item = hairRow(in: card, padding: insets(8, 0), spacing: 8)
            let ssid = str(wifi["ssid"]) ?? ""
            let id = str(wifi["id"]) ?? ""
            let auth = flag(wifi["requiresAuth"])
            let info = vstack(2, in: item.content, fill: false)
            info.setContentHuggingPriority(.init(1), for: .horizontal)
            tag(ssid, in: info, size: 14, weight: .semibold).setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
            let details = [auth ? "需要认证" : "免认证", "优先级 \(int(wifi["priority"]) ?? 10)", str(wifi["security"])]
            text(details.compactMap { $0 }.joined(separator: " · "), in: info, size: 12, color: NetMateColors.secondary)
            if auth {
                let names = (wifi["linkedAccountIds"] as? [String] ?? []).compactMap { id in
                    accounts.first { str($0["id"]) == id }.flatMap { str($0["username"]) }
                }
                text(names.isEmpty ? "未关联账号" : "关联账号：\(names.joined(separator: "、"))", in: info, size: 12,
                     color: names.isEmpty ? NetMateColors.errorText : NetMateColors.secondary)
            }

            tag("自动重连", in: item.content, size: 12, color: NetMateColors.secondary)
            let toggle = NSSwitch()
            toggle.state = flag(wifi["autoConnect"]) ? .on : .off
            toggle.setAccessibilityLabel("\(ssid) 断开后自动重连")
            bind(toggle) { [weak self, weak toggle] in
                let enabled = toggle?.state == .on
                self?.mutate { config in
                    config["wifiRules"] = (config["wifiRules"] as? [JSON] ?? []).map { item -> JSON in
                        var item = item
                        if str(item["id"]) == id { item["autoConnect"] = enabled }
                        return item
                    }
                }
            }
            item.content.addArrangedSubview(toggle)
            button("连接", in: item.content, name: "连接 \(ssid)") { [weak self] in self?.request("connect", ["id": id]) }
            button("编辑", in: item.content, name: "编辑 WiFi \(ssid)") { [weak self] in self?.wifiEditor(wifi) }
            iconButton("trash", "删除 WiFi \(ssid)", in: item.content) { [weak self] in
                self?.removeWifi(id)
            }.destructive = true
        }
    }

    func renderWifiQuickAdd() {
        guard let row = wifiQuickAdd else { return }
        let network = snapshot["network"] as? JSON ?? [:]
        let ssid = str(network["ssid"]) ?? ""
        let identity = [ssid, str(network["security"]) ?? "", str(network["bssid"]) ?? ""]
        guard wifiQuickIdentity != identity else { return }
        wifiQuickIdentity = identity
        row.arrangedSubviews.forEach { $0.removeFromSuperview() }
        let canAdd = !ssid.isEmpty && currentRule(network) == nil
        row.isHidden = !canAdd
        if canAdd {
            text("当前已连接「\(ssid)」，尚未加入守护列表", in: row, size: 13, color: NetMateColors.secondary)
            spacer(in: row)
            button("一键添加此 WiFi", in: row) { [weak self] in self?.wifiEditor(network: network) }
        }
    }

    private func scanNearby() {
        guard !scanning else { return }
        scanning = true
        scanButton?.title = "扫描中…"
        scanButton?.isEnabled = false
        request("scan", nil, { [weak self] value in
            guard let self else { return }
            self.scan = value as? [JSON] ?? []
            self.scanning = false
            if self.page == "配置设置" { self.render() }
        }, failed: { [weak self] _ in
            self?.scanning = false
            self?.scanButton?.title = "扫描附近 WiFi"
            self?.scanButton?.isEnabled = true
        })
    }

    private func nearby(_ groups: [[JSON]], in parent: NSStackView) {
        let panel = box(.vertical, in: parent, padding: insets(8, 10), spacing: 4,
                        fill: NetMateColors.field, stroke: NetMateColors.line).content
        let header = hstack(8, in: panel, fill: true)
        tag(groups.isEmpty ? "未发现附近 WiFi" : "附近 WiFi（共 \(groups.count) 个）", in: header, size: 13, weight: .semibold)
        spacer(in: header)
        button("收起", in: header) { [weak self] in
            self?.scan = nil
            self?.render()
        }
        if groups.isEmpty {
            text("请确认无线网络已开启，或手动添加 WiFi。", in: panel, size: 12, color: NetMateColors.secondary)
        }
        for group in groups {
            guard let network = group.first, let ssid = str(network["ssid"]) else { continue }
            let saved = group.lazy.compactMap { self.currentRule($0) }.first
            let row = hairRow(in: panel, padding: insets(5, 0))
            let copy = vstack(2, in: row.content, fill: false)
            copy.setContentHuggingPriority(.init(1), for: .horizontal)
            tag(ssid, in: copy, size: 14, weight: .semibold)
            let signal = int(network["rssi"]).map { "信号 \(max(0, min(100, ($0 + 100) * 100 / 60)))%" }
            let details = [signal, str(network["security"]), group.count > 1 ? "\(group.count) 个接入点" : nil,
                           saved != nil ? "已添加" : nil]
            text(details.compactMap { $0 }.joined(separator: " · "), in: copy, size: 12, color: NetMateColors.secondary)
            button(saved == nil ? "添加" : "编辑", in: row.content, name: "\(saved == nil ? "添加" : "编辑")网络 \(ssid)") { [weak self] in
                self?.wifiEditor(saved, network: network)
            }
        }
    }

    func makeSheet(_ title: String, height: CGFloat = 620) -> (NSWindow, NSStackView) {
        let usableHeight = (window.screen?.visibleFrame.height ?? height + 80) - 80
        let rect = NSRect(x: 0, y: 0, width: 500, height: min(height, max(300, usableHeight)))
        let sheet = NSWindow(contentRect: rect, styleMask: [.titled, .closable], backing: .buffered, defer: false)
        sheet.isReleasedWhenClosed = false
        sheet.title = title
        sheet.delegate = self
        let background = NetMateBackground()
        sheet.contentView = background
        let (scroll, content) = scrolled(in: background, showsScroller: false)
        content.edgeInsets = insets(0, 0)
        let form = box(.vertical, in: content, padding: insets(24, 28), fill: nil).content
        NSLayoutConstraint.activate([
            scroll.leadingAnchor.constraint(equalTo: background.leadingAnchor), scroll.trailingAnchor.constraint(equalTo: background.trailingAnchor),
            scroll.topAnchor.constraint(equalTo: background.topAnchor), scroll.bottomAnchor.constraint(equalTo: background.bottomAnchor),
        ])
        cardTitle(title, in: form)
        window.beginSheet(sheet)
        return (sheet, form)
    }

    private func advancedFields(in parent: NSStackView, expanded: Bool = false) -> NSStackView {
        let fields = vstack(8)
        fields.isHidden = !expanded
        button("高级选项", in: parent) { [weak fields] in
            guard let fields else { return }
            fields.isHidden.toggle()
        }
        parent.addArrangedSubview(fields)
        fillWidth(fields, parent)
        return fields
    }

    private func passwordEdit(_ field: NSTextField, _ clear: NSButton?) -> JSON {
        if clear?.state == .on { return ["action": "clear"] }
        if field.stringValue.isEmpty { return ["action": "keep"] }
        return ["action": "replace", "value": field.stringValue]
    }

    private func putItem(_ field: String, _ item: JSON) {
        mutate { config in
            var items = config[field] as? [JSON] ?? []
            if let i = items.firstIndex(where: { str($0["id"]) == str(item["id"]) }) {
                items[i] = item
            } else {
                items.append(item)
                if field == "accounts" && str(config["currentAccountId"]) == nil { config["currentAccountId"] = item["id"] }
            }
            config[field] = items
        }
    }

    private func removeWifi(_ id: String) {
        mutate { config in
            config["wifiRules"] = (config["wifiRules"] as? [JSON] ?? []).filter { str($0["id"]) != id }
        }
    }

    func accountEditor(_ previous: JSON? = nil) {
        let adding = previous == nil
        let old = previous ?? [:]
        let (sheet, form) = makeSheet(adding ? "添加校园网账号" : "编辑校园网账号", height: 460)
        let user = entry("学号 / 用户名", str(old["username"]) ?? "", in: form)
        let secret = entry(adding ? "密码" : "密码（留空保留）", "", secure: true, in: form)
        let group = formGroup("运营商", in: form)
        let isp = dropdown(ispValues.map(ispLabel), name: "运营商", selected: ispValues.firstIndex(of: str(old["isp"]) ?? "") ?? 0)
        group.addArrangedSubview(isp)
        fillWidth(isp, group)
        let advanced = advancedFields(in: form)
        let name = adding ? nil : entry("显示名称", str(old["name"]) ?? "", in: advanced)
        let server = entry("登录服务器地址", str(old["serverUrl"]) ?? defaultPortalURL, in: advanced)
        let clear = adding ? nil : check("清空已保存密码", false, in: advanced)

        let status = text("", in: form, size: 13, color: NetMateColors.errorText)
        status.isHidden = true
        let actions = hstack(8, in: form, fill: true)
        spacer(in: actions)
        button("取消", in: actions) { [weak self, weak sheet] in
            if let sheet { self?.closeSheet(sheet) }
        }.keyEquivalent = "\u{1b}"
        let id = str(old["id"]) ?? UUID().uuidString
        let save = button(adding ? "保存并添加" : "保存", in: actions) { [weak self, weak sheet] in
            guard let self, let sheet else { return }
            sheet.makeFirstResponder(nil)
            let username = user.stringValue.trimmingCharacters(in: .whitespaces)
            if username.isEmpty || (adding && secret.stringValue.isEmpty) {
                status.stringValue = "请输入学号 / 用户名和密码"
                status.isHidden = false
                return
            }
            if self.list("accounts").contains(where: { str($0["id"]) != id && str($0["username"]) == username }) {
                status.stringValue = "该用户名已存在"
                status.isHidden = false
                return
            }
            let url = server.stringValue.trimmingCharacters(in: .whitespaces)
            let display = name?.stringValue.trimmingCharacters(in: .whitespaces) ?? ""
            self.putItem("accounts", [
                "id": id, "name": display.isEmpty ? username : display, "username": username,
                "serverUrl": url.isEmpty ? defaultPortalURL : url, "isp": ispValues[max(0, isp.indexOfSelectedItem)],
                "passwordEdit": self.passwordEdit(secret, clear),
            ])
            self.closeSheet(sheet)
        }
        save.primary = true
        save.keyEquivalent = "\r"
        sheet.makeFirstResponder(user)
    }

    func wifiEditor(_ previous: JSON? = nil, network: JSON? = nil) {
        let adding = previous == nil
        let old = previous ?? [:]
        let (sheet, form) = makeSheet(adding ? "添加 WiFi 网络" : "编辑 WiFi 网络", height: adding ? 520 : 580)
        let ssid = entry("WiFi 名称 (SSID)", str((previous ?? network)?["ssid"]) ?? "", in: form)
        let authEnabled = adding || flag(old["requiresAuth"])
        let auth = check("需要校园网认证", authEnabled, in: form)
        let accounts = list("accounts")
        let group = formGroup("关联认证账号", in: form)
        group.isHidden = !authEnabled
        bind(auth) { [weak auth, weak group] in group?.isHidden = auth?.state != .on }
        var selected: NetMateSelect?
        var accountsToTry: [(String, NSButton, NSTextField)] = []
        if accounts.isEmpty {
            text("还没有可用的校园网账号", in: group, size: 13, color: NetMateColors.secondary)
        } else if adding {
            let titles = accounts.map { "\(str($0["username"]) ?? "") · \(ispLabel(str($0["isp"]) ?? ""))" }
            let index = accounts.firstIndex { str($0["id"]) == str(config["currentAccountId"]) } ?? 0
            let select = dropdown(titles, name: "关联认证账号", selected: index)
            group.addArrangedSubview(select)
            fillWidth(select, group)
            selected = select
        } else {
            let ids = old["linkedAccountIds"] as? [String] ?? []
            text("勾选参与认证的账号，右侧填尝试顺序", in: group, size: 12, color: NetMateColors.secondary)
            for account in accounts {
                guard let id = str(account["id"]) else { continue }
                let row = hstack(8, in: group, fill: true)
                let title = str(account["username"]) ?? "账号"
                let on = check(title, ids.contains(id), in: row)
                spacer(in: row)
                let order = numberField("\((ids.firstIndex(of: id) ?? 99) + 1)", "\(title) 尝试顺序", placeholder: "1–100")
                order.widthAnchor.constraint(equalToConstant: 64).isActive = true
                row.addArrangedSubview(order)
                accountsToTry.append((id, on, order))
            }
        }

        let auto = check("断开后自动重连", adding || flag(old["autoConnect"]), in: form)
        let initialSecurity = str((previous ?? network)?["security"]) ?? ""
        let encrypted = network != nil && !["", "open"].contains(normalizedSecurity(initialSecurity))
        let advanced = adding ? advancedFields(in: form, expanded: encrypted) : nil
        let priorityGroup = formGroup("优先级（1–99，越小越优先）", in: advanced ?? form)
        let priority = numberField("\(int(old["priority"]) ?? 10)", "WiFi 优先级", placeholder: "1–99")
        priorityGroup.addArrangedSubview(priority)
        priority.widthAnchor.constraint(equalToConstant: 72).isActive = true
        let options = advanced ?? advancedFields(in: form)
        let security = entry("安全类型（留空自动识别）", initialSecurity, in: options)
        let bssid = entry("BSSID（可选，限定接入点）", str(old["bssid"]) ?? "", in: options)
        let secret = entry(adding ? "WiFi 密码（开放网络可留空）" : "WiFi 密码（留空保留）", "", secure: true, in: options)
        let clear = adding ? nil : check("清空已保存密码", false, in: options)

        let status = text("", in: form, size: 13, color: NetMateColors.errorText)
        status.isHidden = true
        let actions = hstack(8, in: form, fill: true)
        spacer(in: actions)
        button("取消", in: actions) { [weak self, weak sheet] in
            if let sheet { self?.closeSheet(sheet) }
        }.keyEquivalent = "\u{1b}"
        let id = str(old["id"]) ?? UUID().uuidString
        let save = button(adding ? "添加 WiFi" : "保存", in: actions) { [weak self, weak sheet] in
            guard let self, let sheet else { return }
            sheet.makeFirstResponder(nil)
            let name = ssid.stringValue.trimmingCharacters(in: .whitespaces)
            let typed = security.stringValue.trimmingCharacters(in: .whitespaces)
            let ap = bssid.stringValue.trimmingCharacters(in: .whitespaces)
            let resolved = adding && !secret.stringValue.isEmpty && ["", "open"].contains(normalizedSecurity(typed)) ? "WPA2" : typed
            let needsAuth = auth.state == .on
            let chosen: [String]
            if let selected, accounts.indices.contains(selected.indexOfSelectedItem) {
                chosen = [str(accounts[selected.indexOfSelectedItem]["id"])].compactMap { $0 }
            } else {
                chosen = accountsToTry.filter { $0.1.state == .on }
                    .sorted { (Int($0.2.stringValue) ?? 100) < (Int($1.2.stringValue) ?? 100) }.map { $0.0 }
            }
            let duplicate = adding && self.list("wifiRules").contains { rule in
                str(rule["ssid"]) == name && ((typed.isEmpty && ap.isEmpty) ||
                    (normalizedSecurity(str(rule["security"]) ?? "") == normalizedSecurity(resolved) &&
                     (str(rule["bssid"]) ?? "").lowercased() == ap.lowercased()))
            }
            func showError(_ message: String) {
                status.stringValue = message
                status.isHidden = false
            }
            guard !name.isEmpty else { showError("请输入 WiFi 名称"); return }
            guard let rank = Int(priority.stringValue), (1...99).contains(rank) else { showError("优先级需为 1–99"); return }
            guard !duplicate else { showError("该 WiFi 已在守护列表中"); return }
            guard !adding || !needsAuth || !chosen.isEmpty else { showError("需要校园网认证的 WiFi 请先添加账号"); return }
            self.putItem("wifiRules", [
                "id": id, "ssid": name, "priority": rank, "autoConnect": auto.state == .on, "requiresAuth": needsAuth,
                "security": resolved.isEmpty ? NSNull() : resolved as Any, "bssid": ap.isEmpty ? NSNull() : ap as Any,
                "linkedAccountIds": needsAuth ? chosen : [], "passwordEdit": self.passwordEdit(secret, clear),
            ])
            self.closeSheet(sheet)
        }
        save.primary = true
        save.keyEquivalent = "\r"
        sheet.makeFirstResponder(ssid)
    }
}
