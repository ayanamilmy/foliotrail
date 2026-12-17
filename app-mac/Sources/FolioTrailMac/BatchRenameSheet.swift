import AppKit

/// Visual Batch Rename modal sheet (`OPS-02`):
/// Supports Find & Replace (with Regex & Case toggles), Prefix / Suffix,
/// Sequential Numbering, and Case Transforms with live Before -> After preview and conflict detection.
/// Commits atomically via Rust two-phase WAL `BatchRename` so `⌘Z` undoes all items in one keystroke.
@MainActor
final class BatchRenameSheetController: NSWindowController, NSTableViewDataSource, NSTableViewDelegate, NSTextFieldDelegate {
    private struct PreviewRow {
        let original: String
        let renamed: String
        let conflict: Bool
        let changed: Bool
    }

    private let items: [RowDTO]
    private let baseDir: String
    private let tokens: ThemeTokensDTO
    private let onCommit: ([(String, String)]) -> Void

    private let findField = NSTextField()
    private let replaceField = NSTextField()
    private let regexCheck = NSButton(checkboxWithTitle: L10n.t("正则", "Regex"), target: nil, action: nil)
    private let caseCheck = NSButton(checkboxWithTitle: L10n.t("区分大小写", "Match Case"), target: nil, action: nil)
    private let prefixField = NSTextField()
    private let suffixField = NSTextField()
    private let numberCheck = NSButton(checkboxWithTitle: L10n.t("添加序号", "Add Sequence"), target: nil, action: nil)
    private let startField = NSTextField(string: "1")
    private let padPopup = NSPopUpButton()
    private let casePopup = NSPopUpButton()

    private let tableView = NSTableView()
    private let statusLabel = NSTextField(labelWithString: "")
    private let applyBtn = NSButton(title: L10n.t("应用重命名", "Rename"), target: nil, action: nil)

    private var previewRows: [PreviewRow] = []

    init(
        items: [RowDTO],
        baseDir: String,
        tokens: ThemeTokensDTO,
        onCommit: @escaping ([(String, String)]) -> Void
    ) {
        self.items = items
        self.baseDir = baseDir
        self.tokens = tokens
        self.onCommit = onCommit

        let panel = NSPanel(
            contentRect: NSRect(x: 0, y: 0, width: 660, height: 500),
            styleMask: [.titled, .closable, .resizable],
            backing: .buffered,
            defer: false
        )
        panel.title = L10n.t(
            "批量重命名（\(items.count) 个项目）— 支持 ⌘Z 原子撤销",
            "Batch Rename (\(items.count) items) — Atomic ⌘Z Undo"
        )
        panel.appearance = NSAppearance(named: tokens.dark ? .darkAqua : .aqua)
        super.init(window: panel)
        buildUI()
        recomputePreview()
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { nil }

    private func buildUI() {
        guard let content = window?.contentView else { return }
        content.wantsLayer = true

        let grid = NSGridView(views: [
            [makeLabel(L10n.t("查找：", "Find:")), findField, regexCheck, caseCheck],
            [makeLabel(L10n.t("替换：", "Replace:")), replaceField, makeLabel(L10n.t("大小写：", "Case:")), casePopup],
            [makeLabel(L10n.t("前缀：", "Prefix:")), prefixField, makeLabel(L10n.t("后缀：", "Suffix:")), suffixField],
            [numberCheck, makeRow([makeLabel(L10n.t("起始：", "Start:")), startField, makeLabel(L10n.t("位数：", "Digits:")), padPopup]), NSGridCell.emptyContentView, NSGridCell.emptyContentView],
        ])
        grid.rowSpacing = 8
        grid.columnSpacing = 10
        grid.translatesAutoresizingMaskIntoConstraints = false

        findField.placeholderString = L10n.t("输入文本或正则表达式…", "Text or regex pattern...")
        replaceField.placeholderString = L10n.t("替换为…", "Replacement...")
        prefixField.placeholderString = L10n.t("可选前缀…", "Optional prefix...")
        suffixField.placeholderString = L10n.t("可选后缀（位于扩展名前）…", "Optional suffix (before ext)...")
        startField.widthAnchor.constraint(equalToConstant: 52).isActive = true

        padPopup.addItems(withTitles: [
            L10n.t("1 位 (1, 2)", "1 (1, 2)"),
            L10n.t("2 位 (01, 02)", "2 (01, 02)"),
            L10n.t("3 位 (001, 002)", "3 (001, 002)"),
            L10n.t("4 位 (0001)", "4 (0001)"),
        ])
        padPopup.selectItem(at: 2)

        casePopup.addItems(withTitles: [
            L10n.t("保持原样", "Keep Case"),
            L10n.t("全部小写 (lowercase)", "lowercase"),
            L10n.t("全部大写 (UPPERCASE)", "UPPERCASE"),
            L10n.t("首字母大写 (Title Case)", "Title Case"),
            L10n.t("短横线 (kebab-case)", "kebab-case"),
            L10n.t("下划线 (snake_case)", "snake_case"),
        ])

        for tf in [findField, replaceField, prefixField, suffixField, startField] {
            tf.delegate = self
            tf.font = NSFont.systemFont(ofSize: 12.5)
        }
        for ctrl in [regexCheck, caseCheck, numberCheck, padPopup, casePopup] as [NSControl] {
            ctrl.target = self
            ctrl.action = #selector(ruleChanged)
        }

        let scroll = NSScrollView()
        scroll.hasVerticalScroller = true
        scroll.borderType = .bezelBorder
        scroll.translatesAutoresizingMaskIntoConstraints = false

        let origCol = NSTableColumn(identifier: NSUserInterfaceItemIdentifier("orig"))
        origCol.title = L10n.t("原文件名", "Original Name")
        origCol.width = 290
        let newCol = NSTableColumn(identifier: NSUserInterfaceItemIdentifier("new"))
        newCol.title = L10n.t("新文件名（实时预览）", "New Name (Live Preview)")
        newCol.width = 320
        tableView.addTableColumn(origCol)
        tableView.addTableColumn(newCol)
        tableView.dataSource = self
        tableView.delegate = self
        tableView.rowHeight = 24
        tableView.usesAlternatingRowBackgroundColors = true
        scroll.documentView = tableView

        statusLabel.font = NSFont.systemFont(ofSize: 12)
        statusLabel.translatesAutoresizingMaskIntoConstraints = false

        let cancelBtn = NSButton(title: L10n.t("取消", "Cancel"), target: self, action: #selector(handleCancel))
        cancelBtn.keyEquivalent = "\u{1b}"
        cancelBtn.translatesAutoresizingMaskIntoConstraints = false

        applyBtn.bezelStyle = .rounded
        applyBtn.keyEquivalent = "\r"
        applyBtn.target = self
        applyBtn.action = #selector(handleApply)
        applyBtn.translatesAutoresizingMaskIntoConstraints = false

        for sub in [grid, scroll, statusLabel, cancelBtn, applyBtn] {
            content.addSubview(sub)
        }

        NSLayoutConstraint.activate([
            grid.topAnchor.constraint(equalTo: content.topAnchor, constant: 16),
            grid.leadingAnchor.constraint(equalTo: content.leadingAnchor, constant: 16),
            grid.trailingAnchor.constraint(equalTo: content.trailingAnchor, constant: -16),

            scroll.topAnchor.constraint(equalTo: grid.bottomAnchor, constant: 14),
            scroll.leadingAnchor.constraint(equalTo: content.leadingAnchor, constant: 16),
            scroll.trailingAnchor.constraint(equalTo: content.trailingAnchor, constant: -16),
            scroll.bottomAnchor.constraint(equalTo: applyBtn.topAnchor, constant: -14),

            statusLabel.leadingAnchor.constraint(equalTo: content.leadingAnchor, constant: 16),
            statusLabel.centerYAnchor.constraint(equalTo: applyBtn.centerYAnchor),

            applyBtn.trailingAnchor.constraint(equalTo: content.trailingAnchor, constant: -16),
            applyBtn.bottomAnchor.constraint(equalTo: content.bottomAnchor, constant: -14),

            cancelBtn.trailingAnchor.constraint(equalTo: applyBtn.leadingAnchor, constant: -8),
            cancelBtn.centerYAnchor.constraint(equalTo: applyBtn.centerYAnchor),
        ])
    }

    private func makeLabel(_ text: String) -> NSTextField {
        let l = NSTextField(labelWithString: text)
        l.font = NSFont.systemFont(ofSize: 12, weight: .medium)
        return l
    }

    private func makeRow(_ views: [NSView]) -> NSStackView {
        let s = NSStackView(views: views)
        s.orientation = .horizontal
        s.spacing = 6
        s.alignment = .centerY
        return s
    }

    func controlTextDidChange(_ obj: Notification) {
        recomputePreview()
    }

    @objc private func ruleChanged() {
        recomputePreview()
    }

    private func recomputePreview() {
        let find = findField.stringValue
        let replace = replaceField.stringValue
        let useRegex = (regexCheck.state == .on)
        let matchCase = (caseCheck.state == .on)
        let prefix = prefixField.stringValue
        let suffix = suffixField.stringValue
        let addSeq = (numberCheck.state == .on)
        let startNum = Int(startField.stringValue) ?? 1
        let padDigits = padPopup.indexOfSelectedItem + 1
        let caseIdx = casePopup.indexOfSelectedItem

        var rawResults: [String] = []
        rawResults.reserveCapacity(items.count)

        for (idx, item) in items.enumerated() {
            let (origStem, ext) = splitStemExt(item.name, isDir: item.is_dir)
            var stem = origStem

            if !find.isEmpty {
                if useRegex {
                    let opts: NSRegularExpression.Options = matchCase ? [] : [.caseInsensitive]
                    if let re = try? NSRegularExpression(pattern: find, options: opts) {
                        let range = NSRange(location: 0, length: (stem as NSString).length)
                        stem = re.stringByReplacingMatches(in: stem, range: range, withTemplate: replace)
                    }
                } else {
                    let opts: String.CompareOptions = matchCase ? [] : [.caseInsensitive]
                    stem = stem.replacingOccurrences(of: find, with: replace, options: opts)
                }
            }

            switch caseIdx {
            case 1: stem = stem.lowercased()
            case 2: stem = stem.uppercased()
            case 3: stem = stem.capitalized
            case 4: stem = normalizeCaseWords(stem).joined(separator: "-")
            case 5: stem = normalizeCaseWords(stem).joined(separator: "_")
            default: break
            }

            stem = prefix + stem + suffix
            if addSeq {
                let numStr = String(format: "%0*d", padDigits, startNum + idx)
                stem = stem.isEmpty ? numStr : "\(stem)_\(numStr)"
            }

            let finalName = ext.isEmpty ? stem : "\(stem).\(ext)"
            rawResults.append(finalName)
        }

        var counts: [String: Int] = [:]
        for name in rawResults {
            counts[name.lowercased(), default: 0] += 1
        }

        var conflictCount = 0
        var changedCount = 0
        previewRows = zip(items, rawResults).map { item, renamed in
            let invalid = renamed.trimmingCharacters(in: .whitespaces).isEmpty || renamed.contains("/")
            let dup = (counts[renamed.lowercased()] ?? 0) > 1
            let conflict = invalid || dup
            if conflict { conflictCount += 1 }
            let changed = (renamed != item.name)
            if changed { changedCount += 1 }
            return PreviewRow(original: item.name, renamed: renamed, conflict: conflict, changed: changed)
        }

        tableView.reloadData()

        if conflictCount > 0 {
            statusLabel.textColor = tokens.status_danger.nsColor
            statusLabel.stringValue = L10n.t(
                "⚠ 检测到 \(conflictCount) 处命名冲突 — 请先解决重复或非法名称",
                "⚠ \(conflictCount) conflict(s) detected — resolve duplicates before renaming"
            )
            applyBtn.isEnabled = false
        } else if changedCount == 0 {
            statusLabel.textColor = tokens.text_secondary.nsColor
            statusLabel.stringValue = L10n.t("尚无文件名变更", "No filename changes yet")
            applyBtn.isEnabled = false
        } else {
            statusLabel.textColor = tokens.status_success.nsColor
            statusLabel.stringValue = L10n.t(
                "准备重命名 \(changedCount) / \(items.count) 个项目",
                "Ready to rename \(changedCount) of \(items.count) item(s)"
            )
            applyBtn.isEnabled = true
        }
    }

    private func splitStemExt(_ name: String, isDir: Bool) -> (String, String) {
        if isDir { return (name, "") }
        guard let dot = name.lastIndex(of: "."), dot != name.startIndex else {
            return (name, "")
        }
        let stem = String(name[..<dot])
        let ext = String(name[name.index(after: dot)...])
        return (stem, ext)
    }

    private func normalizeCaseWords(_ s: String) -> [String] {
        s.lowercased()
            .replacingOccurrences(of: "_", with: " ")
            .replacingOccurrences(of: "-", with: " ")
            .split(whereSeparator: { $0.isWhitespace })
            .map(String.init)
    }

    func numberOfRows(in tableView: NSTableView) -> Int {
        previewRows.count
    }

    func tableView(_ tableView: NSTableView, viewFor tableColumn: NSTableColumn?, row: Int) -> NSView? {
        guard row >= 0, row < previewRows.count, let colId = tableColumn?.identifier.rawValue else { return nil }
        let pr = previewRows[row]
        let tf = NSTextField(labelWithString: colId == "orig" ? pr.original : pr.renamed)
        tf.lineBreakMode = .byTruncatingMiddle
        tf.font = NSFont.monospacedSystemFont(ofSize: 11.5, weight: (colId == "new" && pr.changed) ? .semibold : .regular)
        if colId == "new" {
            if pr.conflict {
                tf.textColor = tokens.status_danger.nsColor
            } else if pr.changed {
                tf.textColor = tokens.accent_primary.nsColor
            } else {
                tf.textColor = tokens.text_muted.nsColor
            }
        } else {
            tf.textColor = tokens.text_secondary.nsColor
        }
        return tf
    }

    @objc private func handleCancel() {
        closeSheet()
    }

    @objc private func handleApply() {
        let dir = baseDir.hasSuffix("/") ? baseDir : (baseDir + "/")
        let pairs: [(String, String)] = previewRows
            .filter { $0.changed && !$0.conflict }
            .map { (dir + $0.original, dir + $0.renamed) }
        closeSheet()
        if !pairs.isEmpty {
            onCommit(pairs)
        }
    }

    private func closeSheet() {
        if let parent = window?.sheetParent, let w = window {
            parent.endSheet(w)
        } else {
            window?.close()
        }
    }
}
