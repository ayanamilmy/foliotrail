import AppKit

/// Native AppKit file pane supporting Details (`NSTableView` with tabular figures) and Grid views,
/// active vs dimmed inactive selection, 50% cut dimming, inline stem-only rename, and flattened context menu.
@MainActor
final class PaneViewController: NSViewController, NSTableViewDataSource, NSTableViewDelegate, NSTextFieldDelegate {
    let paneId: String
    private let bridge: EngineBridge

    private let rootView = NSView()
    private let paneTabStrip = NSStackView()
    private var tabStripHeightConstraint: NSLayoutConstraint?

    private let tableScroll = NSScrollView()
    private let tableView = FolioTableView()

    private let gridScroll = NSScrollView()
    private let gridCanvas = GridCanvasView()

    private let emptyLabel = NSTextField(labelWithString: "")

    // Inline rename floating bar anchored cleanly above the active pane (`F2` stem-only + `Tab` chain).
    private let renameBar = NSView()
    private let renameField = NSTextField()
    private let renameHint = NSTextField(labelWithString: "Enter: Save  •  Tab: Next  •  Esc: Cancel")
    private var renameBarHeightConstraint: NSLayoutConstraint?
    private var lastRenameOriginal: String?

    private var pane: PaneDTO?
    private var tokens: ThemeTokensDTO?
    private var currentRowHeight: CGFloat = 32
    private var isDualPane: Bool = false

    init(paneId: String, bridge: EngineBridge) {
        self.paneId = paneId
        self.bridge = bridge
        super.init(nibName: nil, bundle: nil)
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { nil }

    override func loadView() {
        rootView.wantsLayer = true
        self.view = rootView

        setupPaneTabStrip()
        setupRenameBar()
        setupTableView()
        setupGridView()
        setupEmptyLabel()

        let tabH = paneTabStrip.heightAnchor.constraint(equalToConstant: 0)
        tabStripHeightConstraint = tabH

        let renH = renameBar.heightAnchor.constraint(equalToConstant: 0)
        renameBarHeightConstraint = renH

        NSLayoutConstraint.activate([
            paneTabStrip.leadingAnchor.constraint(equalTo: rootView.leadingAnchor),
            paneTabStrip.trailingAnchor.constraint(equalTo: rootView.trailingAnchor),
            paneTabStrip.topAnchor.constraint(equalTo: rootView.topAnchor),
            tabH,

            renameBar.leadingAnchor.constraint(equalTo: rootView.leadingAnchor),
            renameBar.trailingAnchor.constraint(equalTo: rootView.trailingAnchor),
            renameBar.topAnchor.constraint(equalTo: paneTabStrip.bottomAnchor),
            renH,

            tableScroll.leadingAnchor.constraint(equalTo: rootView.leadingAnchor),
            tableScroll.trailingAnchor.constraint(equalTo: rootView.trailingAnchor),
            tableScroll.topAnchor.constraint(equalTo: renameBar.bottomAnchor),
            tableScroll.bottomAnchor.constraint(equalTo: rootView.bottomAnchor),

            gridScroll.leadingAnchor.constraint(equalTo: rootView.leadingAnchor),
            gridScroll.trailingAnchor.constraint(equalTo: rootView.trailingAnchor),
            gridScroll.topAnchor.constraint(equalTo: renameBar.bottomAnchor),
            gridScroll.bottomAnchor.constraint(equalTo: rootView.bottomAnchor),

            emptyLabel.centerXAnchor.constraint(equalTo: tableScroll.centerXAnchor),
            emptyLabel.centerYAnchor.constraint(equalTo: tableScroll.centerYAnchor),
        ])
    }

    private func setupPaneTabStrip() {
        paneTabStrip.orientation = .horizontal
        paneTabStrip.alignment = .centerY
        paneTabStrip.spacing = 4
        paneTabStrip.edgeInsets = NSEdgeInsets(top: 2, left: 8, bottom: 2, right: 8)
        paneTabStrip.wantsLayer = true
        paneTabStrip.translatesAutoresizingMaskIntoConstraints = false
        rootView.addSubview(paneTabStrip)
    }

    private func setupRenameBar() {
        renameBar.wantsLayer = true
        renameBar.isHidden = true
        renameBar.translatesAutoresizingMaskIntoConstraints = false

        let badge = NSTextField(labelWithString: "Rename:")
        badge.font = NSFont.systemFont(ofSize: 12, weight: .semibold)
        badge.translatesAutoresizingMaskIntoConstraints = false

        renameField.font = NSFont.systemFont(ofSize: 12.5)
        renameField.isBezeled = true
        renameField.bezelStyle = .roundedBezel
        renameField.delegate = self
        renameField.translatesAutoresizingMaskIntoConstraints = false

        renameHint.font = NSFont.systemFont(ofSize: 11)
        renameHint.translatesAutoresizingMaskIntoConstraints = false

        renameBar.addSubview(badge)
        renameBar.addSubview(renameField)
        renameBar.addSubview(renameHint)

        NSLayoutConstraint.activate([
            badge.leadingAnchor.constraint(equalTo: renameBar.leadingAnchor, constant: 12),
            badge.centerYAnchor.constraint(equalTo: renameBar.centerYAnchor),

            renameField.leadingAnchor.constraint(equalTo: badge.trailingAnchor, constant: 8),
            renameField.centerYAnchor.constraint(equalTo: renameBar.centerYAnchor),
            renameField.widthAnchor.constraint(greaterThanOrEqualToConstant: 240),

            renameHint.leadingAnchor.constraint(equalTo: renameField.trailingAnchor, constant: 12),
            renameHint.trailingAnchor.constraint(lessThanOrEqualTo: renameBar.trailingAnchor, constant: -12),
            renameHint.centerYAnchor.constraint(equalTo: renameBar.centerYAnchor),
        ])
        rootView.addSubview(renameBar)
    }

    private func setupTableView() {
        tableScroll.hasVerticalScroller = true
        tableScroll.autohidesScrollers = true
        tableScroll.borderType = .noBorder
        tableScroll.drawsBackground = true
        tableScroll.translatesAutoresizingMaskIntoConstraints = false

        tableView.style = .plain
        tableView.usesAlternatingRowBackgroundColors = false
        tableView.selectionHighlightStyle = .none
        tableView.intercellSpacing = NSSize(width: 8, height: 0)
        tableView.rowHeight = currentRowHeight
        tableView.allowsMultipleSelection = true
        tableView.dataSource = self
        tableView.delegate = self
        tableView.target = self
        tableView.doubleAction = #selector(handleDoubleClick(_:))
        tableView.menu = buildContextMenu()

        tableView.onRowClick = { [weak self] row, flags in
            guard let self else { return }
            let ctrl = flags.contains(.command) || flags.contains(.control)
            let shift = flags.contains(.shift)
            self.bridge.dispatch([
                "type": "ClickRow",
                "pane": self.paneId,
                "row": row,
                "ctrl": ctrl,
                "shift": shift,
            ])
        }
        tableView.onMiddleClick = { [weak self] row in
            guard let self else { return }
            self.bridge.dispatch([
                "type": "MiddleClickRow",
                "pane": self.paneId,
                "row": row,
            ])
        }
        tableView.onEmptyClick = { [weak self] in
            guard let self else { return }
            self.bridge.dispatch(["type": "ActivatePane", "pane": self.paneId])
        }

        let columns: [(id: String, title: String, width: CGFloat, minW: CGFloat, align: NSTextAlignment)] = [
            ("name", "Name", 340, 160, .left),
            ("modified", "Date modified", 148, 120, .left),
            ("extension", "Type", 104, 72, .left),
            ("size", "Size", 96, 72, .right),
        ]
        for col in columns {
            let tc = NSTableColumn(identifier: NSUserInterfaceItemIdentifier(col.id))
            tc.title = col.title
            tc.width = col.width
            tc.minWidth = col.minW
            tc.headerCell.alignment = col.align
            tableView.addTableColumn(tc)
        }

        tableScroll.documentView = tableView
        rootView.addSubview(tableScroll)
    }

    private func setupGridView() {
        gridScroll.hasVerticalScroller = true
        gridScroll.autohidesScrollers = true
        gridScroll.borderType = .noBorder
        gridScroll.drawsBackground = true
        gridScroll.isHidden = true
        gridScroll.translatesAutoresizingMaskIntoConstraints = false

        gridCanvas.onClickRow = { [weak self] row, flags in
            guard let self else { return }
            let ctrl = flags.contains(.command) || flags.contains(.control)
            let shift = flags.contains(.shift)
            self.bridge.dispatch([
                "type": "ClickRow",
                "pane": self.paneId,
                "row": row,
                "ctrl": ctrl,
                "shift": shift,
            ])
        }
        gridCanvas.onDoubleClickRow = { [weak self] row in
            guard let self else { return }
            self.bridge.dispatch([
                "type": "DoubleClickRow",
                "pane": self.paneId,
                "row": row,
            ])
        }
        gridCanvas.menu = buildContextMenu()

        gridScroll.documentView = gridCanvas
        rootView.addSubview(gridScroll)
    }

    private func setupEmptyLabel() {
        emptyLabel.font = NSFont.systemFont(ofSize: 13)
        emptyLabel.alignment = .center
        emptyLabel.isHidden = true
        emptyLabel.translatesAutoresizingMaskIntoConstraints = false
        rootView.addSubview(emptyLabel)
    }

    func update(
        pane: PaneDTO,
        tokens: ThemeTokensDTO,
        rowHeight: CGFloat,
        viewMode: String,
        isDualPane: Bool,
        inlineRename: InlineRenameDTO?
    ) {
        self.pane = pane
        self.tokens = tokens
        self.currentRowHeight = rowHeight
        self.isDualPane = isDualPane

        rootView.layer?.backgroundColor = tokens.surface_canvas.nsColor.cgColor
        tableScroll.backgroundColor = tokens.surface_canvas.nsColor
        tableView.backgroundColor = tokens.surface_canvas.nsColor
        gridScroll.backgroundColor = tokens.surface_canvas.nsColor

        // Active pane subtle top accent border in dual-pane mode.
        rootView.layer?.borderWidth = isDualPane ? 1 : 0
        rootView.layer?.borderColor = (pane.active ? tokens.accent_primary.withAlpha(0.55) : tokens.border_subtle.nsColor).cgColor

        updateTabStrip(pane: pane, tokens: tokens, visible: isDualPane)
        updateInlineRename(rename: inlineRename, tokens: tokens)

        // Update sort indicators in column headers.
        let arrow = pane.sort_asc ? " ▲" : " ▼"
        for col in tableView.tableColumns {
            let base: String
            switch col.identifier.rawValue {
            case "name": base = "Name"
            case "modified": base = "Date modified"
            case "extension": base = "Type"
            case "size": base = "Size"
            default: base = col.title
            }
            col.title = (col.identifier.rawValue == pane.sort_key) ? (base + arrow) : base
        }

        let isGrid = (viewMode != "details")
        tableScroll.isHidden = isGrid
        gridScroll.isHidden = !isGrid

        if pane.rows.isEmpty {
            emptyLabel.isHidden = false
            emptyLabel.textColor = pane.error != nil ? tokens.status_danger.nsColor : tokens.text_muted.nsColor
            if let err = pane.error {
                emptyLabel.stringValue = err
            } else if pane.loading {
                emptyLabel.stringValue = "Loading directory..."
            } else if !pane.filter_query.isEmpty {
                emptyLabel.stringValue = "No items match \"\(pane.filter_query)\""
            } else {
                emptyLabel.stringValue = "This folder is empty"
            }
        } else {
            emptyLabel.isHidden = true
        }

        if isGrid {
            gridCanvas.update(pane: pane, tokens: tokens, availableWidth: max(gridScroll.bounds.width, 320))
        } else {
            tableView.rowHeight = rowHeight
            tableView.reloadData()
        }
    }

    private func updateTabStrip(pane: PaneDTO, tokens: ThemeTokensDTO, visible: Bool) {
        paneTabStrip.isHidden = !visible
        tabStripHeightConstraint?.constant = visible ? 32 : 0
        paneTabStrip.layer?.backgroundColor = tokens.surface_backdrop.nsColor.cgColor

        for v in paneTabStrip.arrangedSubviews {
            paneTabStrip.removeArrangedSubview(v)
            v.removeFromSuperview()
        }
        guard visible else { return }

        for tab in pane.tabs {
            let btn = NSButton(title: tab.title, target: self, action: #selector(handleSelectTab(_:)))
            btn.tag = Int(tab.id)
            btn.isBordered = false
            btn.wantsLayer = true
            btn.layer?.cornerRadius = tokens.radius_sm
            btn.layer?.backgroundColor = (tab.active ? tokens.surface_elevated.nsColor : NSColor.clear).cgColor
            btn.font = NSFont.systemFont(ofSize: 11.5, weight: tab.active ? .medium : .regular)
            btn.contentTintColor = tab.active ? tokens.text_primary.nsColor : tokens.text_secondary.nsColor
            btn.translatesAutoresizingMaskIntoConstraints = false
            btn.heightAnchor.constraint(equalToConstant: 24).isActive = true
            btn.widthAnchor.constraint(lessThanOrEqualToConstant: 140).isActive = true
            paneTabStrip.addArrangedSubview(btn)
        }

        let addBtn = NSButton(title: "+", target: self, action: #selector(handleNewPaneTab))
        addBtn.isBordered = false
        addBtn.font = NSFont.systemFont(ofSize: 14, weight: .medium)
        addBtn.contentTintColor = tokens.text_secondary.nsColor
        paneTabStrip.addArrangedSubview(addBtn)
    }

    private func updateInlineRename(rename: InlineRenameDTO?, tokens: ThemeTokensDTO) {
        guard let rename, rename.pane == paneId else {
            renameBar.isHidden = true
            renameBarHeightConstraint?.constant = 0
            lastRenameOriginal = nil
            return
        }
        renameBar.isHidden = false
        renameBarHeightConstraint?.constant = 38
        renameBar.layer?.backgroundColor = tokens.surface_elevated.nsColor.cgColor
        renameHint.textColor = tokens.text_muted.nsColor

        if lastRenameOriginal != rename.original_name {
            lastRenameOriginal = rename.original_name
            renameField.stringValue = rename.text
            view.window?.makeFirstResponder(renameField)
            if let editor = renameField.currentEditor() {
                let len = max(0, rename.selection_end - rename.selection_start)
                editor.selectedRange = NSRange(location: rename.selection_start, length: len)
            }
        }
    }

    // MARK: - NSTableViewDataSource / NSTableViewDelegate

    func numberOfRows(in tableView: NSTableView) -> Int {
        pane?.rows.count ?? 0
    }

    func tableView(_ tableView: NSTableView, viewFor tableColumn: NSTableColumn?, row: Int) -> NSView? {
        guard let pane, let tokens, row >= 0, row < pane.rows.count, let colId = tableColumn?.identifier.rawValue else {
            return nil
        }
        let item = pane.rows[row]
        let cellId = NSUserInterfaceItemIdentifier("cell_\(colId)")
        let cell: NSTableCellView
        if let reused = tableView.makeView(withIdentifier: cellId, owner: self) as? NSTableCellView {
            cell = reused
        } else {
            cell = NSTableCellView()
            cell.identifier = cellId
            let tf = NSTextField(labelWithString: "")
            tf.lineBreakMode = .byTruncatingMiddle
            tf.translatesAutoresizingMaskIntoConstraints = false
            cell.textField = tf
            cell.addSubview(tf)

            if colId == "name" {
                let iv = NSImageView()
                iv.translatesAutoresizingMaskIntoConstraints = false
                cell.imageView = iv
                cell.addSubview(iv)
                NSLayoutConstraint.activate([
                    iv.leadingAnchor.constraint(equalTo: cell.leadingAnchor, constant: 6),
                    iv.centerYAnchor.constraint(equalTo: cell.centerYAnchor),
                    iv.widthAnchor.constraint(equalToConstant: 16),
                    iv.heightAnchor.constraint(equalToConstant: 16),
                    tf.leadingAnchor.constraint(equalTo: iv.trailingAnchor, constant: 8),
                    tf.trailingAnchor.constraint(equalTo: cell.trailingAnchor, constant: -6),
                    tf.centerYAnchor.constraint(equalTo: cell.centerYAnchor),
                ])
            } else {
                NSLayoutConstraint.activate([
                    tf.leadingAnchor.constraint(equalTo: cell.leadingAnchor, constant: 4),
                    tf.trailingAnchor.constraint(equalTo: cell.trailingAnchor, constant: -8),
                    tf.centerYAnchor.constraint(equalTo: cell.centerYAnchor),
                ])
            }
        }

        // Cut-state 50% dimming (`OPS-01`).
        cell.alphaValue = item.is_cut ? 0.5 : 1.0

        switch colId {
        case "name":
            cell.textField?.stringValue = item.name
            cell.textField?.font = NSFont.systemFont(ofSize: 13, weight: .regular)
            cell.textField?.textColor = tokens.text_primary.nsColor
            cell.textField?.alignment = .left
            let sym = FolioFormatters.sfSymbol(for: item, tokens: tokens)
            if let img = NSImage(systemSymbolName: sym.name, accessibilityDescription: nil) {
                let cfg = NSImage.SymbolConfiguration(pointSize: 13.5, weight: .regular)
                cell.imageView?.image = img.withSymbolConfiguration(cfg)
                cell.imageView?.contentTintColor = sym.color
            }
        case "modified":
            cell.textField?.stringValue = FolioFormatters.formatTimestamp(ns: item.modified_ns)
            // Strict tabular figures (`tnum`) per DESIGN_SYSTEM.md.
            cell.textField?.font = NSFont.monospacedDigitSystemFont(ofSize: 12, weight: .regular)
            cell.textField?.textColor = tokens.text_secondary.nsColor
            cell.textField?.alignment = .left
        case "extension":
            cell.textField?.stringValue = FolioFormatters.typeDescription(for: item)
            cell.textField?.font = NSFont.systemFont(ofSize: 12, weight: .regular)
            cell.textField?.textColor = tokens.text_secondary.nsColor
            cell.textField?.alignment = .left
        case "size":
            if item.is_dir {
                if let dirBytes = item.computed_folder_size {
                    cell.textField?.stringValue = FolioFormatters.formatBytes(dirBytes)
                    cell.textField?.textColor = tokens.text_secondary.nsColor
                } else {
                    cell.textField?.stringValue = "—"
                    cell.textField?.textColor = tokens.text_muted.nsColor
                }
            } else {
                cell.textField?.stringValue = FolioFormatters.formatBytes(item.size)
                cell.textField?.textColor = tokens.text_secondary.nsColor
            }
            cell.textField?.font = NSFont.monospacedDigitSystemFont(ofSize: 12, weight: .regular)
            cell.textField?.alignment = .right
        default:
            break
        }
        return cell
    }

    func tableView(_ tableView: NSTableView, rowViewForRow row: Int) -> NSTableRowView? {
        guard let pane, let tokens, row >= 0, row < pane.rows.count else { return nil }
        let item = pane.rows[row]
        let rv = FolioRowView()
        rv.rowSelected = item.selected
        rv.rowFocused = item.focused && pane.active
        rv.paneActive = pane.active
        rv.tokens = tokens
        return rv
    }

    func tableView(_ tableView: NSTableView, didClick tableColumn: NSTableColumn) {
        let key = tableColumn.identifier.rawValue
        bridge.dispatch(["type": "SetSort", "pane": paneId, "key": key])
    }

    // MARK: - Actions & Context Menu

    @objc private func handleDoubleClick(_ sender: Any) {
        let row = tableView.clickedRow
        guard row >= 0 else { return }
        bridge.dispatch(["type": "DoubleClickRow", "pane": paneId, "row": row])
    }

    @objc private func handleSelectTab(_ sender: NSButton) {
        bridge.dispatch(["type": "SelectTab", "pane": paneId, "tab_id": UInt64(sender.tag)])
    }

    @objc private func handleNewPaneTab() {
        let path = pane?.path ?? "/"
        bridge.dispatch(["type": "NewTab", "pane": paneId, "path": path])
    }

    private func buildContextMenu() -> NSMenu {
        let menu = NSMenu(title: "Context")
        let items: [(String, Selector, String)] = [
            ("Open", #selector(ctxOpen), ""),
            ("Open in New Tab", #selector(ctxOpenNewTab), ""),
            ("Open in Terminal", #selector(ctxOpenTerminal), ""),
            ("-", #selector(ctxOpen), ""),
            ("New Folder", #selector(ctxNewFolder), ""),
            ("Cut", #selector(ctxCut), ""),
            ("Copy", #selector(ctxCopy), ""),
            ("Paste", #selector(ctxPaste), ""),
            ("Rename", #selector(ctxRename), ""),
            ("Move to Trash", #selector(ctxTrash), ""),
            ("-", #selector(ctxOpen), ""),
            ("Copy Path", #selector(ctxCopyPath), ""),
            ("Toggle Preview Pane", #selector(ctxPreview), ""),
            ("Get Info", #selector(ctxProperties), ""),
        ]
        for (title, sel, key) in items {
            if title == "-" {
                menu.addItem(.separator())
            } else {
                let mi = NSMenuItem(title: title, action: sel, keyEquivalent: key)
                mi.target = self
                menu.addItem(mi)
            }
        }
        return menu
    }

    @objc private func ctxOpen() {
        bridge.dispatch(["type": "ActivateFocusedRow", "pane": paneId])
    }

    @objc private func ctxOpenNewTab() {
        guard let pane, let focused = pane.rows.first(where: { $0.focused || $0.selected }) else { return }
        let full = joinPath(pane.path, focused.name)
        bridge.dispatch(["type": "NewTab", "pane": paneId, "path": full])
    }

    @objc private func ctxOpenTerminal() {
        bridge.dispatch(["type": "LaunchTerminal", "pane": paneId])
    }

    @objc private func ctxNewFolder() {
        bridge.dispatch(["type": "CreateNewFolder", "pane": paneId])
    }

    @objc private func ctxCut() {
        bridge.dispatch(["type": "CutSelection", "pane": paneId])
    }

    @objc private func ctxCopy() {
        bridge.dispatch(["type": "CopySelection", "pane": paneId])
    }

    @objc private func ctxPaste() {
        bridge.dispatch(["type": "PasteIntoPane", "pane": paneId])
    }

    @objc private func ctxRename() {
        bridge.dispatch(["type": "StartInlineRename", "pane": paneId])
    }

    @objc private func ctxTrash() {
        bridge.dispatch(["type": "TrashSelection", "pane": paneId])
    }

    @objc private func ctxCopyPath() {
        guard let pane else { return }
        let selected = pane.rows.filter { $0.selected }
        let paths: [String] = selected.isEmpty
            ? [pane.path]
            : selected.map { joinPath(pane.path, $0.name) }
        NSPasteboard.general.clearContents()
        NSPasteboard.general.setString(paths.joined(separator: "\n"), forType: .string)
    }

    @objc private func ctxPreview() {
        bridge.dispatch(["type": "TogglePreviewPane"])
    }

    @objc private func ctxProperties() {
        bridge.dispatch(["type": "OpenProperties", "pane": paneId])
    }

    private func joinPath(_ dir: String, _ name: String) -> String {
        if dir.hasSuffix("/") { return dir + name }
        return dir + "/" + name
    }

    // MARK: - Inline Rename Text Field Delegate (`F2` + `Tab`/`Shift+Tab` Chained Rename)

    func controlTextDidChange(_ obj: Notification) {
        guard obj.object as? NSTextField === renameField else { return }
        let text = renameField.stringValue
        bridge.dispatch([
            "type": "UpdateRenameText",
            "text": text,
            "cursor_char": text.count,
        ])
    }

    func control(_ control: NSControl, textView: NSTextView, doCommandBy commandSelector: Selector) -> Bool {
        if commandSelector == #selector(NSResponder.insertNewline(_:)) {
            bridge.dispatch(["type": "CommitInlineRename"])
            return true
        }
        if commandSelector == #selector(NSResponder.cancelOperation(_:)) {
            bridge.dispatch(["type": "CancelInlineRename"])
            return true
        }
        if commandSelector == #selector(NSResponder.insertTab(_:)) {
            bridge.dispatch(["type": "ChainInlineRename", "forward": true])
            return true
        }
        if commandSelector == #selector(NSResponder.insertBacktab(_:)) {
            bridge.dispatch(["type": "ChainInlineRename", "forward": false])
            return true
        }
        return false
    }
}

private final class FolioTableView: NSTableView {
    var onRowClick: ((Int, NSEvent.ModifierFlags) -> Void)?
    var onMiddleClick: ((Int) -> Void)?
    var onEmptyClick: (() -> Void)?

    override func mouseDown(with event: NSEvent) {
        let pt = convert(event.locationInWindow, from: nil)
        let row = self.row(at: pt)
        if row >= 0 {
            onRowClick?(row, event.modifierFlags)
            if event.clickCount == 2, let target = self.target, let action = self.doubleAction {
                NSApp.sendAction(action, to: target, from: self)
            }
        } else {
            onEmptyClick?()
        }
    }

    override func otherMouseDown(with event: NSEvent) {
        if event.buttonNumber == 2 {
            let pt = convert(event.locationInWindow, from: nil)
            let row = self.row(at: pt)
            if row >= 0 {
                onMiddleClick?(row)
                return
            }
        }
        super.otherMouseDown(with: event)
    }

    override func rightMouseDown(with event: NSEvent) {
        let pt = convert(event.locationInWindow, from: nil)
        let row = self.row(at: pt)
        if row >= 0 {
            onRowClick?(row, [])
        } else {
            onEmptyClick?()
        }
        super.rightMouseDown(with: event)
    }
}

private final class FolioRowView: NSTableRowView {
    var rowSelected: Bool = false
    var rowFocused: Bool = false
    var paneActive: Bool = true
    var tokens: ThemeTokensDTO?

    override func drawBackground(in dirtyRect: NSRect) {
        guard let tokens else { return }
        if rowSelected {
            let fill = paneActive ? tokens.surface_selected.nsColor : tokens.surface_selected_unfocused.nsColor
            fill.setFill()
            let inset = bounds.insetBy(dx: 4, dy: 1)
            NSBezierPath(roundedRect: inset, xRadius: tokens.radius_sm, yRadius: tokens.radius_sm).fill()
            if paneActive {
                tokens.accent_primary.nsColor.setFill()
                NSRect(x: inset.minX, y: inset.minY + 4, width: 3, height: max(inset.height - 8, 4)).fill()
            }
        }
        if rowFocused && !rowSelected {
            tokens.border_strong.nsColor.setStroke()
            let path = NSBezierPath(roundedRect: bounds.insetBy(dx: 4.5, dy: 1.5), xRadius: tokens.radius_sm, yRadius: tokens.radius_sm)
            path.lineWidth = 1
            path.stroke()
        }
    }
}

/// Lightweight responsive icon Grid view (`VIEW-01`) rendered strictly from `ThemeTokensDTO`.
@MainActor
private final class GridCanvasView: NSView {
    override var isFlipped: Bool { true }

    var onClickRow: ((Int, NSEvent.ModifierFlags) -> Void)?
    var onDoubleClickRow: ((Int) -> Void)?

    private var pane: PaneDTO?
    private var tokens: ThemeTokensDTO?
    private let cardW: CGFloat = 116
    private let cardH: CGFloat = 104
    private let gap: CGFloat = 10

    func update(pane: PaneDTO, tokens: ThemeTokensDTO, availableWidth: CGFloat) {
        self.pane = pane
        self.tokens = tokens
        let cols = max(1, Int((availableWidth - 16) / (cardW + gap)))
        let rowsCount = (pane.rows.count + cols - 1) / cols
        let totalH = max(CGFloat(rowsCount) * (cardH + gap) + 20, 240)
        setFrameSize(NSSize(width: availableWidth, height: totalH))
        needsDisplay = true
    }

    override func draw(_ dirtyRect: NSRect) {
        guard let pane, let tokens else { return }
        tokens.surface_canvas.nsColor.setFill()
        dirtyRect.fill()

        let cols = max(1, Int((bounds.width - 16) / (cardW + gap)))
        for (idx, item) in pane.rows.enumerated() {
            let r = idx / cols
            let c = idx % cols
            let rect = NSRect(
                x: 12 + CGFloat(c) * (cardW + gap),
                y: 12 + CGFloat(r) * (cardH + gap),
                width: cardW,
                height: cardH
            )
            if !rect.intersects(dirtyRect) { continue }

            NSGraphicsContext.current?.cgContext.saveGState()
            if item.is_cut {
                NSGraphicsContext.current?.cgContext.setAlpha(0.5)
            }

            if item.selected {
                let fill = pane.active ? tokens.surface_selected.nsColor : tokens.surface_selected_unfocused.nsColor
                fill.setFill()
                NSBezierPath(roundedRect: rect, xRadius: tokens.radius_md, yRadius: tokens.radius_md).fill()
            }

            let sym = FolioFormatters.sfSymbol(for: item, tokens: tokens)
            if let img = NSImage(systemSymbolName: sym.name, accessibilityDescription: nil) {
                let cfg = NSImage.SymbolConfiguration(pointSize: 30, weight: .regular)
                    .applying(.init(paletteColors: [sym.color]))
                if let tinted = img.withSymbolConfiguration(cfg) {
                    let iconRect = NSRect(x: rect.midX - 20, y: rect.minY + 14, width: 40, height: 36)
                    tinted.draw(in: iconRect)
                }
            }

            let para = NSMutableParagraphStyle()
            para.alignment = .center
            para.lineBreakMode = .byTruncatingMiddle
            let attrs: [NSAttributedString.Key: Any] = [
                .font: NSFont.systemFont(ofSize: 12),
                .foregroundColor: tokens.text_primary.nsColor,
                .paragraphStyle: para,
            ]
            let labelRect = NSRect(x: rect.minX + 6, y: rect.minY + 58, width: rect.width - 12, height: 36)
            (item.name as NSString).draw(in: labelRect, withAttributes: attrs)

            NSGraphicsContext.current?.cgContext.restoreGState()
        }
    }

    override func mouseDown(with event: NSEvent) {
        guard let pane else { return }
        let pt = convert(event.locationInWindow, from: nil)
        let cols = max(1, Int((bounds.width - 16) / (cardW + gap)))
        let col = Int((pt.x - 12) / (cardW + gap))
        let row = Int((pt.y - 12) / (cardH + gap))
        guard col >= 0, col < cols, row >= 0 else { return }
        let idx = row * cols + col
        guard idx >= 0, idx < pane.rows.count else { return }
        onClickRow?(idx, event.modifierFlags)
        if event.clickCount == 2 {
            onDoubleClickRow?(idx)
        }
    }
}
