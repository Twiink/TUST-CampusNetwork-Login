import AppKit
import NetMateIPC

// MARK: 关于
extension App {
    func aboutPage(_ content: NSStackView) {
        let version = Bundle.main.infoDictionary?["CFBundleShortVersionString"] as? String ?? "2.1.2"
        let hero = vstack(8, in: content)
        hero.alignment = .centerX
        let mark = NSImageView(image: NSApp.applicationIconImage)
        mark.imageScaling = .scaleProportionallyUpOrDown
        hero.addArrangedSubview(mark)
        mark.widthAnchor.constraint(equalToConstant: 56).isActive = true
        mark.heightAnchor.constraint(equalToConstant: 56).isActive = true
        let title = hstack(10, in: hero)
        tag("NetMate", in: title, size: 28, weight: .bold, color: NetMateColors.heading)
        badge("v\(version)", NetMateColors.text, border: NetMateColors.dockBorder, in: title)
        text("天津科技大学校园网自动认证与跨平台 WiFi 守护工具", in: hero, size: 13, color: NetMateColors.secondary, center: true)
        text("macOS 原生客户端 · AppKit · 本地守护架构", in: hero, size: 12, color: NetMateColors.secondary, center: true)

        let group = box(.vertical, in: content, padding: insets(6, 16), spacing: 0, fill: NetMateColors.ground,
                        stroke: NetMateColors.line, radius: 12).content
        let updateRow = hairRow(in: group, padding: insets(10, 0), minHeight: 54)
        let copy = vstack(2, in: updateRow.content, fill: false)
        copy.setContentHuggingPriority(.init(1), for: .horizontal)
        tag("软件更新", in: copy, size: 14, weight: .semibold)
        let status = text("", in: copy, size: 12.5, color: NetMateColors.secondary)
        let actions = hstack(8, in: updateRow.content)
        updateLabel = status
        updateActions = actions
        updateView()

        let repository = "https://github.com/Twiink/TUST-CampusNetwork-Login"
        for (name, desc, title, url) in [
            ("开源仓库", "GitHub · TUST-CampusNetwork-Login", "访问仓库", repository),
            ("问题反馈", "提交问题报告或功能建议", "前往反馈", repository + "/issues"),
        ] {
            let row = hairRow(in: group, padding: insets(10, 0), minHeight: 54)
            let copy = vstack(2, in: row.content, fill: false)
            copy.setContentHuggingPriority(.init(1), for: .horizontal)
            tag(name, in: copy, size: 14, weight: .semibold)
            text(desc, in: copy, size: 12.5, color: NetMateColors.secondary)
            button(title, in: row.content) {
                if let link = URL(string: url) { _ = NSWorkspace.shared.open(link) }
            }.toolTip = url
        }

        let capabilities = [
            ("三阶段自动重连", "断线按优先级依次重连，失败后进入冷却期"),
            ("校园网无感认证", "识别门户网络并按账号顺序自动登录"),
            ("心跳检测与守护", "定时检查网络连通性，掉线后恢复连接"),
            ("实时指标与日志", "查看信号、速率与最近 7 天的运行记录"),
        ]
        let cards = capabilities.map { title, description in
            let card = NetMateBox(.vertical, padding: insets(10, 14), spacing: 4, topAligned: true)
            card.fill = NetMateColors.field
            card.stroke = NetMateColors.line
            card.heightAnchor.constraint(greaterThanOrEqualToConstant: 64).isActive = true
            tag(title, in: card.content, size: 14, weight: .semibold)
            text(description, in: card.content, size: 12, color: NetMateColors.secondary)
            return card
        }
        grid(cards, columns: 2, in: content)
        let footer = hstack(12, in: content, fill: true)
        tag("© 2026 NetMate", in: footer, size: 12.5, color: NetMateColors.secondary)
        spacer(in: footer)
        button("退出 NetMate", in: footer) { [weak self] in self?.request("quit") }.destructive = true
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
