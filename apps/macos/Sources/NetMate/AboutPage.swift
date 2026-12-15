import AppKit
import NetMateIPC

// MARK: 关于
extension App {
    /// Prototype layout: a version card beside the name, then 核心功能 | 更新检查 and 项目信息.
    // MARK: - 关于页
    // 版本、更新状态和项目信息来自快照；下载期间由 pollUpdate 轮询，
    // 安装动作必须交给后台校验和 OS，不在窗口进程内直接替换 App。

    func aboutPage(_ content: NSStackView) {
        let version = Bundle.main.infoDictionary?["CFBundleShortVersionString"] as? String ?? "2.0.0"
        let hero = hstack(36, in: content, fill: true)
        let card = NetMateCardFace(void: false)
        card.translatesAutoresizingMaskIntoConstraints = false
        hero.addArrangedSubview(card)
        NSLayoutConstraint.activate([card.widthAnchor.constraint(equalToConstant: 320), card.heightAnchor.constraint(equalToConstant: 200)])
        let face = card.content
        let top = hstack(12, in: face, fill: true)
        label("NETMATE", in: top, size: 11.5, color: NetMateColors.faceText2, tracking: 0.12)
        spacer(in: top)
        label("v\(version)", in: top, size: 11.5, color: NetMateColors.faceText2, mono: true)
        face.setCustomSpacing(18, after: top)
        let chip = NetMateChip(frame: .zero)
        face.addArrangedSubview(chip)
        face.setCustomSpacing(14, after: chip)
        label("NetMate", in: face, size: 30, weight: .bold, color: NetMateColors.faceText, tracking: 0.01)
        let gap = NSView(); gap.translatesAutoresizingMaskIntoConstraints = false
        gap.setContentHuggingPriority(.init(1), for: .vertical)
        gap.setContentCompressionResistancePriority(.init(1), for: .vertical)
        face.addArrangedSubview(gap)
        label("TUST CAMPUS NETWORK", in: face, size: 14, color: NetMateColors.faceText, tracking: 0.2, mono: true)
        let names = vstack(8, in: hero, fill: false)
        names.setContentHuggingPriority(.init(1), for: .horizontal)
        tag("NetMate", in: names, size: 30, weight: .bold, color: NetMateColors.heading)
        tag("智能 WiFi 管理工具", in: names, size: 14, color: NetMateColors.secondary)
        badge("版本 \(version)", NetMateColors.goldText, border: NetMateColors.gold, in: names)
        // Two equal columns: 核心功能 | 更新检查 and 项目信息.
        let columns = hstack(32, in: content, fill: true)
        columns.distribution = .fillEqually; columns.alignment = .top
        let left = vstack(0, in: columns, fill: false)
        let features = section("核心功能", in: left).content
        for item in ["WiFi 自动重连（三阶段优先级切换）", "校园网认证自动登录", "多账户管理", "网络状态监控", "心跳检测与断线重连"] {
            let line = hairRow(in: features, padding: insets(4, 0), spacing: 10, minHeight: 40)
            icon("checkmark", size: 13, color: NetMateColors.ok, in: line.content)
            tag(item, in: line.content, size: 14)
        }
        let side = vstack(24, in: columns, fill: false)
        let updates = section("更新检查", in: side).content
        let updateRow = hairRow(in: updates, padding: insets(4, 0), spacing: 12, minHeight: 42)
        let status = text("", in: updateRow.content, size: 14, color: NetMateColors.secondary)
        status.setContentHuggingPriority(.init(1), for: .horizontal)
        let actions = hstack(8, in: updateRow.content)
        updateLabel = status; updateActions = actions
        updateView()
        let links = section("项目信息", in: side).content
        let linkRow = hairRow(in: links, padding: insets(4, 0), spacing: 24, minHeight: 42)
        for (title, url) in [("GitHub 仓库", "https://github.com/Twiink/TUST-CampusNetwork-Login"),
                             ("问题反馈", "https://github.com/Twiink/TUST-CampusNetwork-Login/issues")] {
            let link = NSButton(title: title, target: nil, action: nil)
            link.isBordered = false
            link.attributedTitle = NSAttributedString(string: title, attributes: [.foregroundColor: NetMateColors.goldText, .font: NSFont.systemFont(ofSize: 14, weight: .semibold)])
            link.setAccessibilityLabel(title); link.toolTip = url
            bind(link) { if let target = URL(string: url) { _ = NSWorkspace.shared.open(target) } }
            linkRow.content.addArrangedSubview(link)
        }
        let quitRow = hairRow(in: links, padding: insets(4, 0), spacing: 12, minHeight: 42)
        let copyright = text("© 2026 NetMate. All rights reserved.", in: quitRow.content, size: 12.5, color: NetMateColors.secondary)
        copyright.setContentHuggingPriority(.init(1), for: .horizontal)
        button("退出 NetMate", in: quitRow.content) { [weak self] in self?.request("quit") }.destructive = true
    }
    /// About page update row; the agent's update state decides which actions are offered.
    func updateView() {
        guard let label = updateLabel, let actions = updateActions else { return }
        actions.arrangedSubviews.forEach { actions.removeArrangedSubview($0); $0.removeFromSuperview() }
        let phase = update["state"] as? String ?? ""
        let available = str((update["release"] as? JSON)?["version"])
        let checking = flag(update["checking"])
        var message: String
        if checking { message = "正在检查更新..." }
        else if let error = str(update["error"]) { message = "更新失败：\(error)" }
        else {
            switch phase {
            case "downloading":
                if let r = (update["received"] as? NSNumber)?.int64Value, let t = (update["total"] as? NSNumber)?.int64Value, t > 0 { message = "正在下载更新 \(r * 100 / t)%" }
                else { message = "正在下载更新..." }
            case "downloaded": message = "更新已下载，可以安装"
            case "failed": message = "下载失败，请重试"
            default:
                if let available { message = "发现新版本 \(available)" }
                else if flag(update["latest"]) { message = "当前已是最新版本" }
                else { message = "点击检查是否有新版本" }
            }
        }
        label.stringValue = message
        func add(_ title: String, _ op: String) -> NetMateButton {
            button(title, in: actions) { [weak self] in self?.updateCommand(op) }
        }
        switch phase {
        case "downloading": _ = add("查看下载进度", "update_status"); _ = add("取消下载", "update_cancel")
        case "downloaded": _ = add("立即安装", "update_install")
        default: if available != nil { _ = add("下载更新", "update_download") }
        }
        add("检查更新", "update_check").isEnabled = !checking && phase != "downloading"
    }
    func updateCommand(_ op: String) {
        if op == "update_check" { update["checking"] = true; updateView() }
        request(op, nil, { [weak self] value in
            guard let self else { return }
            switch op {
            case "update_check":
                self.update = ["release": value, "latest": value is NSNull, "checking": false]
            case "update_download", "update_status":
                for (key, field) in value as? JSON ?? [:] { self.update[key] = field }
            case "update_cancel":
                self.update["state"] = "idle"; self.feedback.stringValue = "已取消下载"
            default:
                self.feedback.stringValue = "正在安装更新…"
            }
            if self.page == "关于" && op != "update_install" { self.updateView(); self.pollUpdate() }
        }, failed: { [weak self] message in
            guard let self, op == "update_check" else { return }
            self.update["checking"] = false; self.update["error"] = message
            if self.page == "关于" { self.updateView() }
        })
    }
    /// Polls the download while the About page shows it, as the old update panel did.
    func pollUpdate() {
        DispatchQueue.main.asyncAfter(deadline: .now() + 1) { [weak self] in
            guard let self, self.page == "关于", self.update["state"] as? String == "downloading" else { return }
            self.updateCommand("update_status")
        }
    }
}
