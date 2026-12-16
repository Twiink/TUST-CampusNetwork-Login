import AppKit
import NetMateIPC

// MARK: 运行日志
extension App {
    /// Toolbar fields share the 34 px control height and are centred in their row.
    func logControlHeight(_ view: NSView) { view.heightAnchor.constraint(equalToConstant: 34).isActive = true }
    func reloadLogs() { cursor = nil; cursors = []; loadLogs() }
    // MARK: - 运行日志页
    // 列表按游标分页；筛选条件、日志 generation 或页面重建时才清空模型，
    // “加载更多”只追加行，避免已选中的日志行和滚动位置被重置。

    func logsPage() {
        let heading = pageTitle("运行日志")
        let subtitle = tag("保留最近 7 天，点击记录查看详情", in: heading, size: 13, color: NetMateColors.secondary)
        subtitle.setContentCompressionResistancePriority(.init(1), for: .horizontal)
        spacer(in: heading)
        // The prototype's refresh button carries the accessible name 搜索 / 刷新.
        button("刷新", in: heading, name: "搜索 / 刷新") { [weak self] in self?.reloadLogs() }
        let panel = NetMateBox(.vertical, padding: insets(10, 12), spacing: 0)
        panel.fill = NetMateColors.ground
        panel.stroke = NetMateColors.line
        panel.radius = 12
        pageHost.addSubview(panel)
        layout(heading, panel, gap: 8)
        let c = panel.content
        // Toolbar: keyword, source, recent hours, 筛选; no caption labels, names live in tooltips.
        let toolbar = hstack(12, in: c, fill: true)
        toolbar.alignment = .centerY
        toolbar.edgeInsets = NSEdgeInsets(top: 4, left: 0, bottom: 10, right: 0)
        // A plain text field so XCUITest lists it under `textFields`; Return applies the filter.
        let keyword = inputField(str(query["keyword"]) ?? "", placeholder: "搜索消息或详情", name: "搜索全部保留历史")
        keyword.setContentHuggingPriority(.init(1), for: .horizontal)
        toolbar.addArrangedSubview(keyword); logControlHeight(keyword)
        let source = inputField(str(query["source"]) ?? "", placeholder: "全部来源", name: "来源")
        source.widthAnchor.constraint(equalToConstant: 124).isActive = true
        source.toolTip = "来源"
        toolbar.addArrangedSubview(source); logControlHeight(source)
        let hoursValue = (query["startTime"] as? NSNumber).map { max(1, min(168, Int((nowMs() - $0.int64Value) / 3_600_000))) }
        let hours = numberField(hoursValue.map { String($0) } ?? "", "最近小时", placeholder: "最近小时")
        hours.widthAnchor.constraint(equalToConstant: 96).isActive = true
        hours.toolTip = "最近小时（留空或 0 表示全部，最多 168）"
        toolbar.addArrangedSubview(hours); logControlHeight(hours)
        let apply: () -> Void = { [weak self, weak keyword, weak source, weak hours] in
            guard let self, let keyword, let source, let hours else { return }
            self.query["keyword"] = keyword.stringValue
            self.query["source"] = source.stringValue.trimmingCharacters(in: .whitespaces)
            let h = min(max(Int(hours.stringValue.trimmingCharacters(in: .whitespaces)) ?? 0, 0), 168)
            hours.stringValue = h > 0 ? String(h) : ""
            if h > 0 { self.query["startTime"] = nowMs() - Int64(h) * 3_600_000 } else { self.query.removeValue(forKey: "startTime") }
            self.reloadLogs()
        }
        bind(keyword, apply)
        bind(source, apply)
        bind(hours, apply)
        button("筛选", in: toolbar, apply)
        // `.seg` level filter and the count.
        let controls = hstack(12, in: c, fill: true)
        controls.edgeInsets = NSEdgeInsets(top: 0, left: 0, bottom: 12, right: 0)
        let current = str(query["level"]) ?? ""
        let levels = vstack(0, in: controls, fill: false)
        choices(["", "info", "success", "warn", "error", "debug"].map { ($0, $0.isEmpty ? "全部" : levelLabel($0)) },
                selected: current == "all" ? "" : current, chip: true, columns: 0, in: levels) { [weak self] value in
            self?.query["level"] = value; self?.reloadLogs()
        }
        spacer(in: controls)
        let count = tag("", in: controls, size: 12.5, color: NetMateColors.secondary)
        count.maximumNumberOfLines = 1; count.cell?.wraps = false
        count.setContentCompressionResistancePriority(.defaultLow, for: .horizontal)
        logCount = count
        let top = NetMateRule(NetMateColors.ink, thickness: 1.5); c.addArrangedSubview(top); fillWidth(top, c)
        // The list: one four-column row per entry, split by hairlines.
        let table = NSTableView()
        let column = NSTableColumn(identifier: NSUserInterfaceItemIdentifier("entry")); column.title = "日志"
        column.resizingMask = .autoresizingMask
        table.addTableColumn(column); table.headerView = nil
        table.columnAutoresizingStyle = .uniformColumnAutoresizingStyle
        table.delegate = self; table.dataSource = self; table.rowHeight = 34
        table.backgroundColor = .clear; table.gridStyleMask = .solidHorizontalGridLineMask
        table.gridColor = NetMateColors.rule; table.intercellSpacing = NSSize(width: 0, height: 1)
        table.selectionHighlightStyle = .regular; table.style = .plain
        table.target = self; table.action = #selector(logDetails)
        table.setAccessibilityLabel("日志列表")
        let scroll = NSScrollView(); scroll.drawsBackground = false
        scroll.documentView = table; scroll.translatesAutoresizingMaskIntoConstraints = false
        scroll.setContentHuggingPriority(.init(1), for: .vertical)
        scroll.setContentCompressionResistancePriority(.init(1), for: .vertical)
        c.addArrangedSubview(scroll); fillWidth(scroll, c)
        scroll.heightAnchor.constraint(greaterThanOrEqualToConstant: 160).isActive = true
        let empty = NSTextField(wrappingLabelWithString: "正在读取日志…")
        empty.alignment = .center; empty.textColor = NetMateColors.caption; empty.font = .systemFont(ofSize: 14)
        empty.translatesAutoresizingMaskIntoConstraints = false
        scroll.addSubview(empty)
        NSLayoutConstraint.activate([empty.centerXAnchor.constraint(equalTo: scroll.centerXAnchor), empty.centerYAnchor.constraint(equalTo: scroll.centerYAnchor)])
        logEmpty = empty
        self.table = table
        table.sizeLastColumnToFit()
        // Footer: paging, then the scope and format selects, export and clear.
        let footer = hstack(8, in: c, fill: true)
        footer.alignment = .centerY
        footer.edgeInsets = NSEdgeInsets(top: 12, left: 0, bottom: 0, right: 0)
        previousLogsButton = button("上一页", in: footer) { [weak self] in
            guard let self, !self.cursors.isEmpty else { return }
            self.cursor = self.cursors.removeLast(); self.loadLogs()
        }
        nextLogsButton = button("下一页", in: footer) { [weak self] in
            guard let self, let next = self.nextCursor else { return }
            self.cursors.append(self.cursor); self.cursor = next; self.loadLogs()
        }
        spacer(in: footer)
        // NetMateSelect's 40 px frame is the 34 px face plus its 3 px open-state ring.
        let scope = dropdown(["全部保留日志", "当前筛选结果"], name: "导出范围", upward: true)
        scope.widthAnchor.constraint(equalToConstant: 124).isActive = true
        scope.toolTip = "导出范围"; footer.addArrangedSubview(scope)
        let format = dropdown(["可读文本 LOG", "结构化 JSON"], name: "格式", upward: true)
        format.widthAnchor.constraint(equalToConstant: 120).isActive = true
        format.toolTip = "格式"; footer.addArrangedSubview(format)
        button("导出日志", in: footer) { [weak self] in
            guard let self else { return }
            self.request("export_logs", ["query": scope.indexOfSelectedItem == 1 ? self.query : JSON(),
                                         "format": format.indexOfSelectedItem == 1 ? "json" : "text"] as JSON) { [weak self] value in
                guard let path = (value as? JSON)?["path"] as? String else { return }
                self?.feedback.stringValue = "日志已导出：\(path)"
                NSWorkspace.shared.activateFileViewerSelecting([URL(fileURLWithPath: path)])
            }
        }
        button("清除日志", in: footer) { [weak self] in
            guard let self else { return }
            let alert = NSAlert(); alert.messageText = "清除日志"; alert.informativeText = "清空全部保留日志？此操作无法撤销。"
            alert.addButton(withTitle: "确认清空"); alert.addButton(withTitle: "取消")
            alert.buttons.first?.hasDestructiveAction = true
            alert.beginSheetModal(for: self.window) { [weak self] response in
                guard let self, response == .alertFirstButtonReturn else { return }
                self.request("clear_logs") { [weak self] generation in
                    guard let self else { return }
                    self.logGeneration = int(generation) ?? (self.logGeneration + 1)
                    self.cursor = nil; self.nextCursor = nil
                    self.entries = []; self.table?.reloadData()
                    self.reloadLogs()
                }
            }
        }
        logStatus(nil)
        loadLogs()
    }
    func loadLogs() {
        previousLogsButton?.isEnabled = false
        nextLogsButton?.isEnabled = false
        logRequest += 1
        let token = logRequest
        var q = query
        q["cursor"] = cursor.map { $0 as Any } ?? NSNull()
        q["limit"] = 200
        request("logs", q, { [weak self] value in
            guard let self, self.page == "日志", self.logRequest == token, let result = value as? JSON,
                  let generation = int(result["generation"]), generation >= self.logGeneration else { return }
            self.logGeneration = generation
            self.entries = result["entries"] as? [JSON] ?? []
            self.nextCursor = flag(result["hasMore"]) ? result["nextCursor"] as? String : nil
            self.table?.reloadData()
            self.logStatus(int(result["total"]) ?? 0)
        }, failed: { [weak self] _ in
            guard let self, self.page == "日志", self.logRequest == token else { return }
            self.previousLogsButton?.isEnabled = !self.cursors.isEmpty
            self.logEmpty?.isHidden = false
            self.logEmpty?.stringValue = "日志读取失败"
        })
    }
    func logStatus(_ total: Int?) {
        previousLogsButton?.isEnabled = !cursors.isEmpty
        nextLogsButton?.isEnabled = nextCursor != nil
        let loaded = entries.count
        if let total { logCount?.stringValue = "共 \(max(total, loaded)) 条，已加载 \(loaded) 条" }
        let level = str(query["level"]) ?? ""
        let filtered = !(str(query["keyword"]) ?? "").isEmpty || !(str(query["source"]) ?? "").isEmpty || query["startTime"] != nil || !(level.isEmpty || level == "all")
        logEmpty?.isHidden = loaded > 0
        if total != nil { logEmpty?.stringValue = filtered ? "没有匹配的日志" : "暂无日志记录\n记录会在连接、认证或设置变更后显示" }
    }
    func numberOfRows(in tableView: NSTableView) -> Int { entries.count }
    func tableView(_ tableView: NSTableView, viewFor column: NSTableColumn?, row: Int) -> NSView? {
        let cell = (tableView.makeView(withIdentifier: NetMateLogCell.reuse, owner: nil) as? NetMateLogCell) ?? NetMateLogCell()
        let entry = entries[row]
        let kind = str(entry["level"]) ?? ""
        cell.time.stringValue = formatTime(entry["timestamp"])
        cell.level.stringValue = levelLabel(kind)
        cell.level.textColor = NetMateColors.level(kind)
        cell.level.font = .systemFont(ofSize: 12, weight: kind == "debug" ? .regular : .bold)
        cell.source.stringValue = str(entry["source"]) ?? "应用"
        cell.message.stringValue = (str(entry["message"]) ?? "").replacingOccurrences(of: "\n", with: " ")
        cell.setAccessibilityLabel("\(cell.time.stringValue) \(levelLabel(kind)) \(cell.source.stringValue) \(cell.message.stringValue)")
        return cell
    }
    @objc func logDetails() {
        guard let table, table.clickedRow >= 0, table.clickedRow < entries.count else { return }
        let entry = entries[table.clickedRow]
        table.deselectAll(nil)
        let (sheet, b) = makeSheet("日志详情", height: 560)
        let kind = str(entry["level"]) ?? ""
        let color = NetMateColors.level(kind)
        b.addArrangedSubview(NetMateBadge(levelLabel(kind), color, border: kind == "info" || kind == "debug" ? NetMateColors.line : color))
        text(formatTime(entry["timestamp"]), in: b, color: NetMateColors.secondary, mono: true)
        text(str(entry["source"]) ?? "应用", in: b, color: NetMateColors.secondary)
        var detail = str(entry["message"]) ?? ""
        if let data = entry["data"], !(data is NSNull) {
            if JSONSerialization.isValidJSONObject(data), let encoded = try? JSONSerialization.data(withJSONObject: data, options: [.prettyPrinted, .sortedKeys]) {
                detail += "\n\n" + (String(data: encoded, encoding: .utf8) ?? "")
            } else {
                detail += "\n\n\(data)"
            }
        }
        let body = box(.vertical, in: b, padding: insets(12, 12), fill: NetMateColors.field, stroke: NetMateColors.line, radius: 8)
        text(detail, in: body.content, size: 13, mono: true)
        let actions = hstack(8, in: b)
        button("复制详情", in: actions) {
            NSPasteboard.general.clearContents(); NSPasteboard.general.setString(detail, forType: .string)
        }
        button("关闭", in: actions) { [weak self] in self?.closeSheet(sheet) }
    }
}
