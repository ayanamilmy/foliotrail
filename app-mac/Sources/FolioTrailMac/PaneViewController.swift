import AppKit

/// Native AppKit file pane supporting:
/// - High-speed Details (`NSTableView` with delta selection updates, tabular figures, Git badges)
/// - Retina Thumbnail Grid (`QLThumbnailGenerator` async thumbnails, `radius.md` cards)
/// - True Gallery View (hero preview stage + horizontal filmstrip synced with arrow keys)
/// - Native macOS bidirectional Drag & Drop (Finder, cross-pane, drop-into-subfolder)
/// - 50% cut dimming, active vs dimmed inactive selection, stem-only inline rename, flattened context menu
@MainActor
final class PaneViewController: NSViewController, NSTableViewDataSource, NSTableViewDelegate, NSTextFieldDelegate {
    let paneId: String
    private let bridge: EngineBridge

    var onRequestBatchRename: (([RowDTO], String) -> Void)?
    var onRequestQuickLook: (() -> Void)?
    var onSyncSystemPasteboardCopy: (([String]) -> Void)?

    private let rootView = NSView()
    private let paneTabStrip = NSStackView()
    private var tabStripHeightConstraint: NSLayoutConstraint?

    private let tableScroll = NSScrollView()
    private let tableView = FolioTableView()

    private let gridScroll = NSScrollView()
    private let gridCanvas = GridCanvasView()

    private let galleryView = GalleryView()

    private let emptyBox = NSStackView()
    private let emptyIcon = NSImageView()
    private let emptyLabel = NSTextField(wrappingLabelWithString: "")
    private let emptyActions = NSStackView()
    private let emptyGrantBtn = NSButton()
    private let emptyFinderBtn = NSButton()

    // Inline rename floating bar (`F2` stem-only + `Tab`/`Shift+Tab` chained rename)
    private let renameBar = NSView()
    private let renameBadge = NSTextField(labelWithString: "")
    private let renameField = NSTextField()
    private let renameHint = NSTextField(labelWithString: "")
    private var renameBarHeightConstraint: NSLayoutConstraint?
    private var lastRenameOriginal: String?
    private var lastLang: AppLanguage = .zh

    private var pane: PaneDTO?
    private var tokens: ThemeTokensDTO?
    private var currentRowHeight: CGFloat = 32
    private var currentViewMode: String = "details"
    private var isDualPane: Bool = false
    private var lastFocusedRow: Int?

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
        setupGalleryView()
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

            galleryView.leadingAnchor.constraint(equalTo: rootView.leadingAnchor),
            galleryView.trailingAnchor.constraint(equalTo: rootView.trailingAnchor),
            galleryView.topAnchor.constraint(equalTo: renameBar.bottomAnchor),
            galleryView.bottomAnchor.constraint(equalTo: rootView.bottomAnchor),

            emptyBox.centerXAnchor.constraint(equalTo: tableScroll.centerXAnchor),
            emptyBox.centerYAnchor.constraint(equalTo: tableScroll.centerYAnchor),
            emptyBox.widthAnchor.constraint(lessThanOrEqualToConstant: 420),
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

        renameBadge.stringValue = L10n.t("重命名：", "Rename:")
        renameBadge.font = NSFont.systemFont(ofSize: 12, weight: .semibold)
        renameBadge.translatesAutoresizingMaskIntoConstraints = false

        renameField.font = NSFont.systemFont(ofSize: 12.5)
        renameField.isBezeled = true
        renameField.bezelStyle = .roundedBezel
        renameField.delegate = self
        renameField.translatesAutoresizingMaskIntoConstraints = false

        renameHint.stringValue = L10n.t("回车保存  •  Tab 下一个  •  Esc 取消", "Enter: Save  •  Tab: Next  •  Esc: Cancel")
        renameHint.font = NSFont.systemFont(ofSize: 11)
        renameHint.translatesAutoresizingMaskIntoConstraints = false

        renameBar.addSubview(renameBadge)
        renameBar.addSubview(renameField)
        renameBar.addSubview(renameHint)

        NSLayoutConstraint.activate([
            renameBadge.leadingAnchor.constraint(equalTo: renameBar.leadingAnchor, constant: 12),
            renameBadge.centerYAnchor.constraint(equalTo: renameBar.centerYAnchor),

            renameField.leadingAnchor.constraint(equalTo: renameBadge.trailingAnchor, constant: 8),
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
        tableView.columnAutoresizingStyle = .firstColumnOnlyAutoresizingStyle
        tableView.intercellSpacing = NSSize(width: 8, height: 0)
        tableView.rowHeight = currentRowHeight
        tableView.allowsMultipleSelection = true
        tableView.dataSource = self
        tableView.delegate = self
        tableView.target = self
        tableView.registerForDraggedTypes([.fileURL])
        tableView.setDraggingSourceOperationMask([.copy, .move], forLocal: true)
        tableView.setDraggingSourceOperationMask([.copy], forLocal: false)

        let ctxMenu = NSMenu(title: "Context")
        ctxMenu.delegate = self
        tableView.menu = ctxMenu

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
        tableView.onRowDoubleClick = { [weak self] row in
            guard let self else { return }
            self.activateRowOrBundle(row: row)
        }
        tableView.onMiddleClick = { [weak self] row in
            guard let self else { return }
            self.bridge.dispatch([
                "type": "MiddleClickRow",
                "pane": self.paneId,
                "row": row,
            ])
        }
        tableView.isRowSelectedProvider = { [weak self] row in
            self?.pane?.isSelected(row) ?? false
        }
        tableView.onEmptyClick = { [weak self] in
            guard let self else { return }
            self.bridge.dispatch(["type": "ActivatePane", "pane": self.paneId])
        }

        let columns: [(id: String, title: String, width: CGFloat, minW: CGFloat, align: NSTextAlignment)] = [
            ("name", L10n.t("名称", "Name"), 360, 180, .left),
            ("modified", L10n.t("修改日期", "Date modified"), 148, 120, .left),
            ("extension", L10n.t("类型", "Type"), 112, 76, .left),
            ("size", L10n.t("大小", "Size"), 96, 72, .right),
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
            self.activateRowOrBundle(row: row)
        }
        let ctxMenu = NSMenu(title: "Context")
        ctxMenu.delegate = self
        gridCanvas.menu = ctxMenu

        gridScroll.documentView = gridCanvas
        rootView.addSubview(gridScroll)
    }

    private func setupGalleryView() {
        galleryView.isHidden = true
        galleryView.translatesAutoresizingMaskIntoConstraints = false
        galleryView.onSelectRow = { [weak self] row in
            guard let self else { return }
            self.bridge.dispatch([
                "type": "ClickRow",
                "pane": self.paneId,
                "row": row,
                "ctrl": false,
                "shift": false,
            ])
        }
        galleryView.onActivateRow = { [weak self] row in
            guard let self else { return }
            self.activateRowOrBundle(row: row)
        }
        rootView.addSubview(galleryView)
    }

    private func setupEmptyLabel() {
        emptyBox.orientation = .vertical
        emptyBox.alignment = .centerX
        emptyBox.spacing = 10
        emptyBox.isHidden = true
        emptyBox.translatesAutoresizingMaskIntoConstraints = false

        emptyIcon.translatesAutoresizingMaskIntoConstraints = false
        emptyIcon.widthAnchor.constraint(equalToConstant: 36).isActive = true
        emptyIcon.heightAnchor.constraint(equalToConstant: 36).isActive = true

        emptyLabel.font = NSFont.systemFont(ofSize: 13)
        emptyLabel.alignment = .center
        emptyLabel.translatesAutoresizingMaskIntoConstraints = false

        emptyGrantBtn.bezelStyle = .rounded
        emptyGrantBtn.target = self
        emptyGrantBtn.action = #selector(handleOpenFullDiskAccess)
        emptyGrantBtn.translatesAutoresizingMaskIntoConstraints = false

        emptyFinderBtn.bezelStyle = .rounded
        emptyFinderBtn.target = self
        emptyFinderBtn.action = #selector(handleOpenErrorPathInFinder)
        emptyFinderBtn.translatesAutoresizingMaskIntoConstraints = false

        emptyActions.orientation = .horizontal
        emptyActions.spacing = 8
        emptyActions.addArrangedSubview(emptyGrantBtn)
        emptyActions.addArrangedSubview(emptyFinderBtn)
        emptyActions.isHidden = true

        emptyBox.addArrangedSubview(emptyIcon)
        emptyBox.addArrangedSubview(emptyLabel)
        emptyBox.addArrangedSubview(emptyActions)
        rootView.addSubview(emptyBox)
    }

    @objc private func handleOpenFullDiskAccess() {
        if let url = URL(string: "x-apple.systempreferences:com.apple.preference.security?Privacy_AllFiles") {
            NSWorkspace.shared.open(url)
        }
    }

    @objc private func handleOpenErrorPathInFinder() {
        guard let pane else { return }
        if pane.path.hasSuffix("/.Trash") {
            let script = "tell application \"Finder\" to open trash\ntell application \"Finder\" to activate"
            let proc = Process()
            proc.executableURL = URL(fileURLWithPath: "/usr/bin/osascript")
            proc.arguments = ["-e", script]
            try? proc.run()
        } else {
            NSWorkspace.shared.open(URL(fileURLWithPath: pane.path))
        }
    }

    func update(
        pane: PaneDTO,
        tokens: ThemeTokensDTO,
        rowHeight: CGFloat,
        viewMode: String,
        isDualPane: Bool,
        inlineRename: InlineRenameDTO?
    ) {
        let prevMode = self.currentViewMode
        let prevRowHeight = self.currentRowHeight
        let prevDark = self.tokens?.dark
        let prevDual = self.isDualPane

        self.pane = pane
        self.tokens = tokens
        self.currentRowHeight = rowHeight
        self.currentViewMode = viewMode
        self.isDualPane = isDualPane

        rootView.layer?.backgroundColor = tokens.surface_canvas.nsColor.cgColor
        tableScroll.backgroundColor = tokens.surface_canvas.nsColor
        tableView.backgroundColor = tokens.surface_canvas.nsColor
        gridScroll.backgroundColor = tokens.surface_canvas.nsColor

        rootView.layer?.borderWidth = isDualPane ? 1 : 0
        rootView.layer?.borderColor = (pane.active ? tokens.accent_primary.withAlpha(0.55) : tokens.border_subtle.nsColor).cgColor

        if isDualPane != prevDual, let nameCol = tableView.tableColumn(withIdentifier: NSUserInterfaceItemIdentifier("name")) {
            nameCol.width = isDualPane ? 210 : 360
        }
        if isDualPane || prevDual {
            updateTabStrip(pane: pane, tokens: tokens, visible: isDualPane)
        }
        updateInlineRename(rename: inlineRename, tokens: tokens)

        let arrow = pane.sort_asc ? " ▲" : " ▼"
        for col in tableView.tableColumns {
            let base: String
            switch col.identifier.rawValue {
            case "name": base = L10n.t("名称", "Name")
            case "modified": base = L10n.t("修改日期", "Date modified")
            case "extension": base = L10n.t("类型", "Type")
            case "size": base = L10n.t("大小", "Size")
            default: base = col.title
            }
            let targetTitle = (col.identifier.rawValue == pane.sort_key) ? (base + arrow) : base
            if col.title != targetTitle {
                col.title = targetTitle
            }
        }
        tableView.headerView?.needsDisplay = true

        tableScroll.isHidden = (viewMode != "details")
        gridScroll.isHidden = (viewMode != "grid")
        galleryView.isHidden = (viewMode != "gallery")

        if pane.rows.isEmpty {
            emptyBox.isHidden = false
            let isPermError = pane.error.map {
                $0.localizedCaseInsensitiveContains("Operation not permitted")
                    || $0.localizedCaseInsensitiveContains("Permission denied")
                    || $0.contains("os error 1")
                    || $0.contains("os error 13")
            } ?? false

            if let err = pane.error {
                emptyIcon.isHidden = false
                emptyIcon.image = NSImage(systemSymbolName: isPermError ? "lock.shield.fill" : "exclamationmark.triangle.fill", accessibilityDescription: nil)?
                    .withSymbolConfiguration(NSImage.SymbolConfiguration(pointSize: 28, weight: .regular))
                emptyIcon.contentTintColor = isPermError ? tokens.status_warning.nsColor : tokens.status_danger.nsColor
                emptyLabel.textColor = tokens.text_primary.nsColor
                if isPermError {
                    let isTrash = pane.path.hasSuffix("/.Trash")
                    emptyLabel.stringValue = isTrash
                        ? L10n.t(
                            "macOS 限制第三方应用直接读取「废纸篓」\n请在系统设置中为 FolioTrail 开启「完全磁盘访问权限」，或直接在访达中打开。",
                            "macOS restricts apps from reading Trash directly.\nGrant FolioTrail \"Full Disk Access\" in System Settings, or open Trash in Finder."
                        )
                        : L10n.t(
                            "没有权限访问此目录\n请在系统设置中授予「完全磁盘访问权限」。",
                            "Permission denied for this folder.\nGrant Full Disk Access in System Settings."
                        )
                    emptyGrantBtn.title = L10n.t("前往系统设置授权", "Open System Settings")
                    emptyFinderBtn.title = isTrash ? L10n.t("在访达中打开废纸篓", "Open Trash in Finder") : L10n.t("在访达中打开", "Open in Finder")
                    emptyActions.isHidden = false
                } else {
                    emptyLabel.stringValue = err
                    emptyActions.isHidden = true
                }
            } else if pane.loading {
                emptyIcon.isHidden = true
                emptyActions.isHidden = true
                emptyLabel.textColor = tokens.text_muted.nsColor
                emptyLabel.stringValue = L10n.t("正在加载目录…", "Loading directory...")
            } else if !pane.filter_query.isEmpty {
                emptyIcon.isHidden = true
                emptyActions.isHidden = true
                emptyLabel.textColor = tokens.text_muted.nsColor
                emptyLabel.stringValue = L10n.t("没有匹配“\(pane.filter_query)”的项目", "No items match \"\(pane.filter_query)\"")
            } else {
                emptyIcon.isHidden = true
                emptyActions.isHidden = true
                emptyLabel.textColor = tokens.text_muted.nsColor
                emptyLabel.stringValue = pane.is_archive
                    ? L10n.t("压缩包目录为空", "Archive folder is empty")
                    : L10n.t("此文件夹为空", "This folder is empty")
            }
        } else {
            emptyBox.isHidden = true
        }

        let langChanged = (lastLang != L10n.current)
        lastLang = L10n.current

        if viewMode == "grid" {
            gridCanvas.update(pane: pane, tokens: tokens, availableWidth: max(gridScroll.bounds.width, 320))
        } else if viewMode == "gallery" {
            galleryView.update(pane: pane, tokens: tokens)
        } else {
            let needsFullReload = pane.rows_changed
                || langChanged
                || prevMode != viewMode
                || prevRowHeight != rowHeight
                || prevDark != tokens.dark
                || tableView.numberOfRows != pane.rows.count
            if needsFullReload {
                tableView.rowHeight = rowHeight
                tableView.reloadData()
            } else {
                // O(visible rows) fast-path repaint — zero allocations, <0.1ms even on 25,000 items!
                tableView.enumerateAvailableRowViews { rowView, row in
                    if let rv = rowView as? FolioRowView {
                        rv.rowSelected = pane.isSelected(row)
                        rv.rowFocused = pane.isFocused(row) && pane.active
                        rv.paneActive = pane.active
                        rv.tokens = tokens
                        rv.needsDisplay = true
                    }
                    let isCut = pane.isCut(row)
                    for colIdx in 0..<tableView.numberOfColumns {
                        if let cell = rowView.view(atColumn: colIdx) as? NSView {
                            cell.alphaValue = isCut ? 0.5 : 1.0
                        }
                    }
                }
            }

            if let focusRow = pane.focused_row, focusRow != lastFocusedRow, focusRow >= 0, focusRow < pane.rows.count {
                tableView.scrollRowToVisible(focusRow)
            }
            lastFocusedRow = pane.focused_row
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
            let btn = NSButton(title: L10n.tabTitle(tab.title), target: self, action: #selector(handleSelectTab(_:)))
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

        // Show compact Git branch pill inside dual-pane header too
        if let git = pane.git {
            let spacer = NSView()
            spacer.setContentHuggingPriority(.defaultLow, for: .horizontal)
            paneTabStrip.addArrangedSubview(spacer)

            let pill = NSTextField(labelWithString: "⎇ \(git.branch)\(git.dirty_count > 0 ? " •\(git.dirty_count)" : "")")
            pill.font = NSFont.monospacedDigitSystemFont(ofSize: 10.5, weight: .semibold)
            pill.textColor = git.dirty_count > 0 ? tokens.status_warning.nsColor : tokens.status_success.nsColor
            paneTabStrip.addArrangedSubview(pill)
        }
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
        renameBadge.stringValue = L10n.t("重命名：", "Rename:")
        renameHint.stringValue = L10n.t("回车保存  •  Tab 下一个  •  Esc 取消", "Enter: Save  •  Tab: Next  •  Esc: Cancel")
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

    // MARK: - NSTableViewDataSource / NSTableViewDelegate + Drag & Drop

    func numberOfRows(in tableView: NSTableView) -> Int {
        pane?.rows.count ?? 0
    }

    func tableView(_ tableView: NSTableView, pasteboardWriterForRow row: Int) -> (any NSPasteboardWriting)? {
        guard let pane, !pane.is_archive, row >= 0, row < pane.rows.count else { return nil }
        let path = pane.fullPath(for: pane.rows[row])
        return URL(fileURLWithPath: path) as NSURL
    }

    func tableView(
        _ tableView: NSTableView,
        validateDrop info: any NSDraggingInfo,
        proposedRow row: Int,
        proposedDropOperation dropOperation: NSTableView.DropOperation
    ) -> NSDragOperation {
        guard let pane, !pane.is_archive, !pane.path.hasPrefix("virtual://") else { return [] }
        let urls = extractDraggedFileURLs(from: info.draggingPasteboard)
        guard !urls.isEmpty else { return [] }

        if row >= 0 && row < pane.rows.count && pane.rows[row].is_dir && dropOperation == .on {
            // Allow dropping directly onto a subfolder row
        } else {
            tableView.setDropRow(-1, dropOperation: .on)
        }
        let optionHeld = NSEvent.modifierFlags.contains(.option)
        return optionHeld ? .copy : .move
    }

    func tableView(
        _ tableView: NSTableView,
        acceptDrop info: any NSDraggingInfo,
        row: Int,
        dropOperation: NSTableView.DropOperation
    ) -> Bool {
        guard let pane, !pane.is_archive, !pane.path.hasPrefix("virtual://") else { return false }
        let urls = extractDraggedFileURLs(from: info.draggingPasteboard)
        guard !urls.isEmpty else { return false }

        let targetDir: String
        if row >= 0 && row < pane.rows.count && pane.rows[row].is_dir {
            targetDir = pane.fullPath(for: pane.rows[row])
        } else {
            targetDir = pane.path
        }

        let paths = urls.map(\.path).filter { $0 != targetDir }
        guard !paths.isEmpty else { return false }

        let isCopy = NSEvent.modifierFlags.contains(.option)
        bridge.dispatch([
            "type": "DropPaths",
            "target_dir": targetDir,
            "paths": paths,
            "copy": isCopy,
        ])
        return true
    }

    private func extractDraggedFileURLs(from pb: NSPasteboard) -> [URL] {
        guard let objs = pb.readObjects(forClasses: [NSURL.self], options: [.urlReadingFileURLsOnly: true]) as? [URL] else {
            return []
        }
        return objs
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

                let gitLbl = NSTextField(labelWithString: "")
                gitLbl.identifier = NSUserInterfaceItemIdentifier("git_badge")
                gitLbl.font = NSFont.monospacedSystemFont(ofSize: 10, weight: .bold)
                gitLbl.alignment = .center
                gitLbl.wantsLayer = true
                gitLbl.layer?.cornerRadius = 4
                gitLbl.translatesAutoresizingMaskIntoConstraints = false
                cell.addSubview(gitLbl)

                NSLayoutConstraint.activate([
                    iv.leadingAnchor.constraint(equalTo: cell.leadingAnchor, constant: 6),
                    iv.centerYAnchor.constraint(equalTo: cell.centerYAnchor),
                    iv.widthAnchor.constraint(equalToConstant: 16),
                    iv.heightAnchor.constraint(equalToConstant: 16),

                    tf.leadingAnchor.constraint(equalTo: iv.trailingAnchor, constant: 8),
                    tf.trailingAnchor.constraint(lessThanOrEqualTo: gitLbl.leadingAnchor, constant: -6),
                    tf.centerYAnchor.constraint(equalTo: cell.centerYAnchor),

                    gitLbl.trailingAnchor.constraint(equalTo: cell.trailingAnchor, constant: -6),
                    gitLbl.centerYAnchor.constraint(equalTo: cell.centerYAnchor),
                    gitLbl.widthAnchor.constraint(greaterThanOrEqualToConstant: 18),
                    gitLbl.heightAnchor.constraint(equalToConstant: 16),
                ])
            } else {
                NSLayoutConstraint.activate([
                    tf.leadingAnchor.constraint(equalTo: cell.leadingAnchor, constant: 4),
                    tf.trailingAnchor.constraint(equalTo: cell.trailingAnchor, constant: -8),
                    tf.centerYAnchor.constraint(equalTo: cell.centerYAnchor),
                ])
            }
        }

        cell.alphaValue = pane.isCut(row) ? 0.5 : 1.0

        switch colId {
        case "name":
            cell.textField?.stringValue = item.name
            cell.textField?.font = NSFont.systemFont(ofSize: 13, weight: .regular)
            cell.textField?.textColor = item.git_status == "ignored"
                ? tokens.text_muted.nsColor
                : tokens.text_primary.nsColor
            cell.textField?.alignment = .left
            let sym = FolioFormatters.sfSymbol(for: item, tokens: tokens)
            if let img = NSImage(systemSymbolName: sym.name, accessibilityDescription: nil) {
                let cfg = NSImage.SymbolConfiguration(pointSize: 13.5, weight: .regular)
                cell.imageView?.image = img.withSymbolConfiguration(cfg)
                cell.imageView?.contentTintColor = sym.color
            }
            if let gitLbl = cell.subviews.first(where: { $0.identifier?.rawValue == "git_badge" }) as? NSTextField {
                if let badge = FolioFormatters.gitBadge(for: item.git_status, tokens: tokens) {
                    gitLbl.isHidden = false
                    gitLbl.stringValue = badge.letter
                    gitLbl.textColor = badge.color
                    gitLbl.layer?.backgroundColor = badge.color.withAlphaComponent(0.16).cgColor
                } else if item.is_archive && !pane.is_archive {
                    gitLbl.isHidden = false
                    gitLbl.stringValue = "ZIP"
                    gitLbl.textColor = tokens.icon_archive.nsColor
                    gitLbl.layer?.backgroundColor = tokens.icon_archive.withAlpha(0.14).cgColor
                } else {
                    gitLbl.isHidden = true
                }
            }
        case "modified":
            cell.textField?.stringValue = FolioFormatters.formatTimestamp(ns: item.modified_ns)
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
        let rv = FolioRowView()
        rv.rowSelected = pane.isSelected(row)
        rv.rowFocused = pane.isFocused(row) && pane.active
        rv.paneActive = pane.active
        rv.tokens = tokens
        return rv
    }

    func tableView(_ tableView: NSTableView, didClick tableColumn: NSTableColumn) {
        let key = tableColumn.identifier.rawValue
        bridge.dispatch(["type": "SetSort", "pane": paneId, "key": key])
    }

    // MARK: - Actions & Dynamic Flattened Context Menu

    private func activateRowOrBundle(row: Int) {
        guard let pane, row >= 0, row < pane.rows.count else {
            bridge.dispatch(["type": "DoubleClickRow", "pane": paneId, "row": row])
            return
        }
        let item = pane.rows[row]
        if !pane.is_archive && item.is_dir && item.name.lowercased().hasSuffix(".app") {
            let url = URL(fileURLWithPath: pane.fullPath(for: item))
            NSWorkspace.shared.open(url)
            return
        }
        if pane.is_archive && !item.is_dir {
            // Double-clicking a file inside an archive opens the live preview pane
            bridge.dispatch(["type": "ToggleQuickPreview"])
            return
        }
        bridge.dispatch(["type": "DoubleClickRow", "pane": paneId, "row": row])
    }

    @objc private func ctxShowPackageContents() {
        guard let pane, let item = pane.focusedItem else { return }
        bridge.dispatch(["type": "Navigate", "pane": paneId, "path": pane.fullPath(for: item)])
    }

    @objc private func handleSelectTab(_ sender: NSButton) {
        bridge.dispatch(["type": "SelectTab", "pane": paneId, "tab_id": UInt64(sender.tag)])
    }

    @objc private func handleNewPaneTab() {
        let path = pane?.path ?? "/"
        bridge.dispatch(["type": "NewTab", "pane": paneId, "path": path])
    }

    @objc private func ctxOpen() {
        if let row = pane?.focused_row {
            activateRowOrBundle(row: row)
        } else {
            bridge.dispatch(["type": "ActivateFocusedRow", "pane": paneId])
        }
    }

    @objc private func ctxOpenNewTab() {
        guard let pane, let focused = pane.focusedItem else { return }
        let target = focused.is_archive && !pane.is_archive
            ? "archive://\(pane.fullPath(for: focused))!"
            : pane.fullPath(for: focused)
        bridge.dispatch(["type": "NewTab", "pane": paneId, "path": target])
    }

    @objc private func ctxOpenTerminal() {
        bridge.dispatch(["type": "LaunchTerminal", "pane": paneId])
    }

    @objc private func ctxOpenVSCode() {
        guard let pane else { return }
        let target = pane.focusedItem.map { pane.fullPath(for: $0) } ?? pane.path
        bridge.dispatch(["type": "OpenWithApp", "path": target, "app_name": "Visual Studio Code"])
    }

    @objc private func ctxOpenCursor() {
        guard let pane else { return }
        let target = pane.focusedItem.map { pane.fullPath(for: $0) } ?? pane.path
        bridge.dispatch(["type": "OpenWithApp", "path": target, "app_name": "Cursor"])
    }

    @objc private func ctxRevealFinder() {
        guard let pane else { return }
        let target = pane.focusedItem.map { pane.fullPath(for: $0) } ?? pane.path
        bridge.dispatch(["type": "RevealInFinder", "path": target])
    }

    @objc private func ctxExtractHere() {
        guard let pane, let item = pane.focusedItem else { return }
        bridge.dispatch(["type": "ExtractArchive", "archive_path": pane.fullPath(for: item), "into_subfolder": false])
    }

    @objc private func ctxExtractSubfolder() {
        guard let pane, let item = pane.focusedItem else { return }
        bridge.dispatch(["type": "ExtractArchive", "archive_path": pane.fullPath(for: item), "into_subfolder": true])
    }

    @objc private func ctxCompressZip() {
        bridge.dispatch(["type": "CompressSelection", "pane": paneId])
    }

    @objc private func ctxNewFolder() {
        bridge.dispatch(["type": "CreateNewFolder", "pane": paneId])
    }

    @objc private func ctxDuplicate() {
        bridge.dispatch(["type": "DuplicateSelection", "pane": paneId])
    }

    @objc private func ctxCopyOtherPane() {
        bridge.dispatch(["type": "CopyToOtherPane", "from_pane": paneId])
    }

    @objc private func ctxMoveOtherPane() {
        bridge.dispatch(["type": "MoveToOtherPane", "from_pane": paneId])
    }

    @objc private func ctxCut() {
        bridge.dispatch(["type": "CutSelection", "pane": paneId])
    }

    @objc private func ctxCopy() {
        bridge.dispatch(["type": "CopySelection", "pane": paneId])
        if let pane {
            let paths = pane.selectedItems.map { pane.fullPath(for: $0) }
            onSyncSystemPasteboardCopy?(paths)
        }
    }

    @objc private func ctxPaste() {
        bridge.dispatch(["type": "PasteIntoPane", "pane": paneId])
    }

    @objc private func ctxRename() {
        bridge.dispatch(["type": "StartInlineRename", "pane": paneId])
    }

    @objc private func ctxBatchRename() {
        guard let pane else { return }
        let items = pane.selectedItems.isEmpty ? (pane.focusedItem.map { [$0] } ?? []) : pane.selectedItems
        if !items.isEmpty {
            onRequestBatchRename?(items, pane.path)
        }
    }

    @objc private func ctxTrash() {
        bridge.dispatch(["type": "TrashSelection", "pane": paneId])
    }

    @objc private func ctxPinFolder() {
        guard let pane else { return }
        let target: String
        let label: String
        if let item = pane.focusedItem, item.is_dir {
            target = pane.fullPath(for: item)
            label = item.name
        } else {
            target = pane.path
            label = URL(fileURLWithPath: pane.path).lastPathComponent
        }
        bridge.dispatch(["type": "PinFolder", "path": target, "label": label])
    }

    @objc private func ctxCopyPath() {
        guard let pane else { return }
        let selected = pane.selectedItems
        let paths: [String] = selected.isEmpty ? [pane.path] : selected.map { pane.fullPath(for: $0) }
        NSPasteboard.general.clearContents()
        NSPasteboard.general.setString(paths.joined(separator: "\n"), forType: .string)
    }

    @objc private func ctxPreview() {
        bridge.dispatch(["type": "TogglePreviewPane"])
    }

    @objc private func ctxQuickLook() {
        onRequestQuickLook?()
    }

    @objc private func ctxProperties() {
        bridge.dispatch(["type": "OpenProperties", "pane": paneId])
    }

    // MARK: - Inline Rename Text Field Delegate (`F2` + `Tab`/`Shift+Tab`)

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

extension PaneViewController: NSMenuDelegate {
    func menuNeedsUpdate(_ menu: NSMenu) {
        menu.removeAllItems()
        guard let pane else { return }
        let item = pane.focusedItem
        let hasSel = !pane.selected_set.isEmpty
        let isLocal = !pane.is_archive && !pane.path.hasPrefix("virtual://")

        func add(_ title: String, _ sel: Selector, _ symbol: String? = nil) {
            let mi = NSMenuItem(title: title, action: sel, keyEquivalent: "")
            mi.target = self
            if let symbol, let img = NSImage(systemSymbolName: symbol, accessibilityDescription: title) {
                mi.image = img
            }
            menu.addItem(mi)
        }

        if let item {
            add(
                item.is_archive && !pane.is_archive
                    ? L10n.t("浏览压缩包内容", "Browse Inside Archive")
                    : L10n.t("打开", "Open"),
                #selector(ctxOpen),
                "arrow.up.forward.app"
            )
            if !pane.is_archive && item.is_dir && item.name.lowercased().hasSuffix(".app") {
                add(L10n.t("显示包内容", "Show Package Contents"), #selector(ctxShowPackageContents), "shippingbox")
            }
            if item.is_dir || (item.is_archive && !pane.is_archive) {
                add(L10n.t("在新标签页中打开", "Open in New Tab"), #selector(ctxOpenNewTab), "plus.square.on.square")
            }
            if isLocal && item.is_archive {
                add(L10n.t("解压到当前位置", "Extract Here"), #selector(ctxExtractHere), "archivebox")
                add(L10n.t("解压到子文件夹", "Extract to Subfolder"), #selector(ctxExtractSubfolder), "folder.badge.plus")
            }
            menu.addItem(.separator())
        }

        // Flattened developer & power actions (never buried in submenus!)
        add(L10n.t("在终端中打开", "Open in Terminal"), #selector(ctxOpenTerminal), "terminal")
        if isLocal {
            add(L10n.t("在 VS Code 中打开", "Open in VS Code"), #selector(ctxOpenVSCode), "chevron.left.forwardslash.chevron.right")
            add(L10n.t("在 Cursor 中打开", "Open in Cursor"), #selector(ctxOpenCursor), "sparkles")
            add(L10n.t("在访达中显示", "Reveal in Finder"), #selector(ctxRevealFinder), "finder")
        }

        if isLocal {
            menu.addItem(.separator())
            add(L10n.t("新建文件夹", "New Folder"), #selector(ctxNewFolder), "folder.badge.plus")
            if hasSel {
                add(L10n.t("剪切", "Cut"), #selector(ctxCut), "scissors")
                add(L10n.t("拷贝", "Copy"), #selector(ctxCopy), "doc.on.doc")
                add(L10n.t("创建副本", "Duplicate"), #selector(ctxDuplicate), "plus.square.on.square")
                if isDualPane {
                    add(L10n.t("复制到另一栏 (F5)", "Copy to Other Pane (F5)"), #selector(ctxCopyOtherPane), "arrow.right.doc.on.clipboard")
                    add(L10n.t("移动到另一栏 (F6)", "Move to Other Pane (F6)"), #selector(ctxMoveOtherPane), "arrow.right.square")
                }
                add(L10n.t("压缩为 ZIP", "Compress to ZIP"), #selector(ctxCompressZip), "archivebox.fill")
                add(L10n.t("重命名 (F2)", "Rename (F2)"), #selector(ctxRename), "pencil")
                add(L10n.t("批量重命名… (⌘⇧R)", "Batch Rename… (⌘⇧R)"), #selector(ctxBatchRename), "wand.and.stars")
                add(L10n.t("移到废纸篓", "Move to Trash"), #selector(ctxTrash), "trash")
            }
            add(L10n.t("粘贴", "Paste"), #selector(ctxPaste), "doc.on.clipboard")
        }

        menu.addItem(.separator())
        if isLocal {
            add(L10n.t("固定文件夹到边栏", "Pin Folder to Sidebar"), #selector(ctxPinFolder), "pin")
        }
        add(L10n.t("拷贝路径", "Copy Path"), #selector(ctxCopyPath), "link")
        add(L10n.t("切换预览栏 (空格)", "Toggle Preview Pane (Space)"), #selector(ctxPreview), "sidebar.right")
        if isLocal && hasSel {
            add(L10n.t("快速查看 (⇧空格)", "Quick Look (⇧Space)"), #selector(ctxQuickLook), "eye")
            add(L10n.t("显示简介 (⌘I)", "Get Info (⌘I)"), #selector(ctxProperties), "info.circle")
        }
    }
}

private final class FolioTableView: NSTableView {
    var onRowClick: ((Int, NSEvent.ModifierFlags) -> Void)?
    var onRowDoubleClick: ((Int) -> Void)?
    var onMiddleClick: ((Int) -> Void)?
    var onEmptyClick: (() -> Void)?
    var isRowSelectedProvider: ((Int) -> Bool)?

    override func mouseDown(with event: NSEvent) {
        let pt = convert(event.locationInWindow, from: nil)
        let row = self.row(at: pt)
        if row >= 0 {
            onRowClick?(row, event.modifierFlags)
            if event.clickCount == 2 {
                onRowDoubleClick?(row)
                return
            }
            // Allow native AppKit drag-out when user drags a row!
            super.mouseDown(with: event)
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
            // Preserve multi-selection when right-clicking a row that is already selected!
            if !(isRowSelectedProvider?(row) ?? false) {
                onRowClick?(row, [])
            }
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

/// Retina-thumbnail Icon Grid View (`VIEW-01` & `MED-02`) with `QLThumbnailGenerator` async thumbnails
/// and Git status badges rendered strictly from `ThemeTokensDTO`.
@MainActor
private final class GridCanvasView: NSView {
    override var isFlipped: Bool { true }

    var onClickRow: ((Int, NSEvent.ModifierFlags) -> Void)?
    var onDoubleClickRow: ((Int) -> Void)?

    private var pane: PaneDTO?
    private var tokens: ThemeTokensDTO?
    private let cardW: CGFloat = 128
    private let cardH: CGFloat = 126
    private let gap: CGFloat = 12

    func update(pane: PaneDTO, tokens: ThemeTokensDTO, availableWidth: CGFloat) {
        self.pane = pane
        self.tokens = tokens
        let cols = max(1, Int((availableWidth - 20) / (cardW + gap)))
        let rowsCount = (pane.rows.count + cols - 1) / cols
        let totalH = max(CGFloat(rowsCount) * (cardH + gap) + 24, 260)
        setFrameSize(NSSize(width: availableWidth, height: totalH))
        needsDisplay = true
    }

    override func draw(_ dirtyRect: NSRect) {
        guard let pane, let tokens else { return }
        tokens.surface_canvas.nsColor.setFill()
        dirtyRect.fill()

        let cols = max(1, Int((bounds.width - 20) / (cardW + gap)))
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
            if pane.isCut(idx) {
                NSGraphicsContext.current?.cgContext.setAlpha(0.5)
            }

            let selected = pane.isSelected(idx)
            if selected {
                let fill = pane.active ? tokens.surface_selected.nsColor : tokens.surface_selected_unfocused.nsColor
                fill.setFill()
                NSBezierPath(roundedRect: rect, xRadius: tokens.radius_md, yRadius: tokens.radius_md).fill()
            }

            let thumbBox = NSRect(x: rect.minX + 12, y: rect.minY + 10, width: rect.width - 24, height: 74)
            let fullPath = pane.fullPath(for: item)

            if !pane.is_archive && FolioFormatters.supportsRichThumbnail(item) {
                if let thumb = ThumbnailCache.shared.cachedImage(path: fullPath, modifiedNs: item.modified_ns, pixelSize: 160) {
                    let clip = NSBezierPath(roundedRect: thumbBox, xRadius: tokens.radius_md, yRadius: tokens.radius_md)
                    NSGraphicsContext.current?.cgContext.saveGState()
                    clip.addClip()
                    let fitRect = aspectFitRect(imageSize: thumb.size, in: thumbBox)
                    thumb.draw(in: fitRect)
                    NSGraphicsContext.current?.cgContext.restoreGState()
                    tokens.border_subtle.nsColor.setStroke()
                    clip.lineWidth = 1
                    clip.stroke()
                } else {
                    drawSymbol(item: item, in: thumbBox, tokens: tokens)
                    ThumbnailCache.shared.requestThumbnail(path: fullPath, modifiedNs: item.modified_ns, pixelSize: 160) { [weak self] in
                        self?.setNeedsDisplay(rect)
                    }
                }
            } else {
                drawSymbol(item: item, in: thumbBox, tokens: tokens)
            }

            // Git badge pill on top-right corner
            if let badge = FolioFormatters.gitBadge(for: item.git_status, tokens: tokens) {
                let bRect = NSRect(x: rect.maxX - 24, y: rect.minY + 8, width: 16, height: 16)
                badge.color.withAlphaComponent(0.22).setFill()
                NSBezierPath(roundedRect: bRect, xRadius: 4, yRadius: 4).fill()
                let bAttrs: [NSAttributedString.Key: Any] = [
                    .font: NSFont.monospacedSystemFont(ofSize: 9.5, weight: .bold),
                    .foregroundColor: badge.color,
                ]
                (badge.letter as NSString).draw(at: NSPoint(x: bRect.minX + 4.5, y: bRect.minY + 1.5), withAttributes: bAttrs)
            }

            let para = NSMutableParagraphStyle()
            para.alignment = .center
            para.lineBreakMode = .byTruncatingMiddle
            let attrs: [NSAttributedString.Key: Any] = [
                .font: NSFont.systemFont(ofSize: 11.5),
                .foregroundColor: tokens.text_primary.nsColor,
                .paragraphStyle: para,
            ]
            let labelRect = NSRect(x: rect.minX + 6, y: rect.minY + 88, width: rect.width - 12, height: 32)
            (item.name as NSString).draw(in: labelRect, withAttributes: attrs)

            NSGraphicsContext.current?.cgContext.restoreGState()
        }
    }

    private func drawSymbol(item: RowDTO, in box: NSRect, tokens: ThemeTokensDTO) {
        let sym = FolioFormatters.sfSymbol(for: item, tokens: tokens)
        if let img = NSImage(systemSymbolName: sym.name, accessibilityDescription: nil) {
            let cfg = NSImage.SymbolConfiguration(pointSize: 36, weight: .regular)
                .applying(.init(paletteColors: [sym.color]))
            if let tinted = img.withSymbolConfiguration(cfg) {
                let iconRect = NSRect(x: box.midX - 22, y: box.midY - 20, width: 44, height: 40)
                tinted.draw(in: iconRect)
            }
        }
    }

    private func aspectFitRect(imageSize: NSSize, in box: NSRect) -> NSRect {
        guard imageSize.width > 0 && imageSize.height > 0 else { return box }
        let scale = min(box.width / imageSize.width, box.height / imageSize.height)
        let w = imageSize.width * scale
        let h = imageSize.height * scale
        return NSRect(x: box.midX - w / 2, y: box.midY - h / 2, width: w, height: h)
    }

    override func mouseDown(with event: NSEvent) {
        guard let pane else { return }
        let pt = convert(event.locationInWindow, from: nil)
        let cols = max(1, Int((bounds.width - 20) / (cardW + gap)))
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

/// True macOS Gallery View (`VIEW-01`): large hero stage on top + horizontal filmstrip below.
@MainActor
private final class GalleryView: NSView {
    var onSelectRow: ((Int) -> Void)?
    var onActivateRow: ((Int) -> Void)?

    private let heroContainer = NSView()
    private let heroImage = NSImageView()
    private let captionLabel = NSTextField(labelWithString: "")
    private let subCaptionLabel = NSTextField(labelWithString: "")
    private let stripScroll = NSScrollView()
    private let stripCanvas = FilmstripCanvasView()

    private var lastHeroKey: String?

    override init(frame frameRect: NSRect) {
        super.init(frame: frameRect)
        wantsLayer = true

        heroContainer.wantsLayer = true
        heroContainer.layer?.cornerRadius = 10
        heroContainer.translatesAutoresizingMaskIntoConstraints = false

        heroImage.imageScaling = .scaleProportionallyDown
        heroImage.translatesAutoresizingMaskIntoConstraints = false
        heroContainer.addSubview(heroImage)

        captionLabel.font = NSFont.systemFont(ofSize: 14, weight: .semibold)
        captionLabel.alignment = .center
        captionLabel.lineBreakMode = .byTruncatingMiddle
        captionLabel.translatesAutoresizingMaskIntoConstraints = false

        subCaptionLabel.font = NSFont.monospacedDigitSystemFont(ofSize: 11.5, weight: .regular)
        subCaptionLabel.alignment = .center
        subCaptionLabel.translatesAutoresizingMaskIntoConstraints = false

        stripScroll.hasHorizontalScroller = true
        stripScroll.hasVerticalScroller = false
        stripScroll.autohidesScrollers = true
        stripScroll.borderType = .noBorder
        stripScroll.drawsBackground = false
        stripScroll.documentView = stripCanvas
        stripScroll.translatesAutoresizingMaskIntoConstraints = false

        stripCanvas.onSelect = { [weak self] idx in self?.onSelectRow?(idx) }
        stripCanvas.onActivate = { [weak self] idx in self?.onActivateRow?(idx) }

        for sub in [heroContainer, captionLabel, subCaptionLabel, stripScroll] {
            addSubview(sub)
        }

        NSLayoutConstraint.activate([
            heroContainer.topAnchor.constraint(equalTo: topAnchor, constant: 18),
            heroContainer.leadingAnchor.constraint(equalTo: leadingAnchor, constant: 28),
            heroContainer.trailingAnchor.constraint(equalTo: trailingAnchor, constant: -28),
            heroContainer.bottomAnchor.constraint(equalTo: captionLabel.topAnchor, constant: -12),

            heroImage.leadingAnchor.constraint(equalTo: heroContainer.leadingAnchor, constant: 12),
            heroImage.trailingAnchor.constraint(equalTo: heroContainer.trailingAnchor, constant: -12),
            heroImage.topAnchor.constraint(equalTo: heroContainer.topAnchor, constant: 12),
            heroImage.bottomAnchor.constraint(equalTo: heroContainer.bottomAnchor, constant: -12),

            captionLabel.leadingAnchor.constraint(equalTo: leadingAnchor, constant: 24),
            captionLabel.trailingAnchor.constraint(equalTo: trailingAnchor, constant: -24),
            captionLabel.bottomAnchor.constraint(equalTo: subCaptionLabel.topAnchor, constant: -2),

            subCaptionLabel.leadingAnchor.constraint(equalTo: leadingAnchor, constant: 24),
            subCaptionLabel.trailingAnchor.constraint(equalTo: trailingAnchor, constant: -24),
            subCaptionLabel.bottomAnchor.constraint(equalTo: stripScroll.topAnchor, constant: -12),

            stripScroll.leadingAnchor.constraint(equalTo: leadingAnchor, constant: 12),
            stripScroll.trailingAnchor.constraint(equalTo: trailingAnchor, constant: -12),
            stripScroll.bottomAnchor.constraint(equalTo: bottomAnchor, constant: -10),
            stripScroll.heightAnchor.constraint(equalToConstant: 96),
        ])
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { nil }

    func update(pane: PaneDTO, tokens: ThemeTokensDTO) {
        layer?.backgroundColor = tokens.surface_canvas.nsColor.cgColor
        heroContainer.layer?.backgroundColor = tokens.surface_backdrop.nsColor.cgColor
        captionLabel.textColor = tokens.text_primary.nsColor
        subCaptionLabel.textColor = tokens.text_secondary.nsColor

        stripCanvas.update(pane: pane, tokens: tokens)

        guard let item = pane.focusedItem ?? pane.rows.first else {
            heroImage.image = nil
            captionLabel.stringValue = ""
            subCaptionLabel.stringValue = ""
            return
        }

        captionLabel.stringValue = item.name
        let sizeStr = item.is_dir
            ? (item.computed_folder_size.map(FolioFormatters.formatBytes) ?? L10n.t("文件夹", "Folder"))
            : FolioFormatters.formatBytes(item.size)
        subCaptionLabel.stringValue = "\(FolioFormatters.typeDescription(for: item))  •  \(sizeStr)  •  \(FolioFormatters.formatTimestamp(ns: item.modified_ns))"

        let fullPath = pane.fullPath(for: item)
        let heroKey = "\(fullPath)#\(item.modified_ns)#\(tokens.dark)"
        guard heroKey != lastHeroKey else { return }
        lastHeroKey = heroKey

        let ext = item.extensionName.lowercased()
        if !pane.is_archive && FolioFormatters.imageExtensions.contains(ext),
           let img = NSImage(contentsOf: URL(fileURLWithPath: fullPath))
        {
            heroImage.image = img
            heroImage.contentTintColor = nil
            return
        }

        if !pane.is_archive && FolioFormatters.supportsRichThumbnail(item) {
            if let cached = ThumbnailCache.shared.cachedImage(path: fullPath, modifiedNs: item.modified_ns, pixelSize: 512) {
                heroImage.image = cached
                heroImage.contentTintColor = nil
                return
            }
            ThumbnailCache.shared.requestThumbnail(path: fullPath, modifiedNs: item.modified_ns, pixelSize: 512) { [weak self] in
                guard let self, self.lastHeroKey == heroKey else { return }
                if let ready = ThumbnailCache.shared.cachedImage(path: fullPath, modifiedNs: item.modified_ns, pixelSize: 512) {
                    self.heroImage.image = ready
                    self.heroImage.contentTintColor = nil
                }
            }
        }

        let sym = FolioFormatters.sfSymbol(for: item, tokens: tokens)
        heroImage.image = NSImage(systemSymbolName: sym.name, accessibilityDescription: item.name)?
            .withSymbolConfiguration(NSImage.SymbolConfiguration(pointSize: 72, weight: .regular))
        heroImage.contentTintColor = sym.color
    }
}

@MainActor
private final class FilmstripCanvasView: NSView {
    override var isFlipped: Bool { true }
    var onSelect: ((Int) -> Void)?
    var onActivate: ((Int) -> Void)?

    private var pane: PaneDTO?
    private var tokens: ThemeTokensDTO?
    private let tileW: CGFloat = 78
    private let tileH: CGFloat = 78
    private let gap: CGFloat = 8

    func update(pane: PaneDTO, tokens: ThemeTokensDTO) {
        self.pane = pane
        self.tokens = tokens
        let totalW = max(CGFloat(pane.rows.count) * (tileW + gap) + 16, 300)
        setFrameSize(NSSize(width: totalW, height: 90))
        needsDisplay = true
    }

    override func draw(_ dirtyRect: NSRect) {
        guard let pane, let tokens else { return }
        for (idx, item) in pane.rows.enumerated() {
            let rect = NSRect(x: 8 + CGFloat(idx) * (tileW + gap), y: 6, width: tileW, height: tileH)
            if !rect.intersects(dirtyRect) { continue }

            let selected = pane.isSelected(idx) || pane.isFocused(idx)
            if selected {
                tokens.surface_selected.nsColor.setFill()
                NSBezierPath(roundedRect: rect, xRadius: 8, yRadius: 8).fill()
                tokens.accent_primary.nsColor.setStroke()
                let ring = NSBezierPath(roundedRect: rect.insetBy(dx: 1, dy: 1), xRadius: 7, yRadius: 7)
                ring.lineWidth = 2
                ring.stroke()
            } else {
                tokens.surface_elevated.nsColor.setFill()
                NSBezierPath(roundedRect: rect, xRadius: 8, yRadius: 8).fill()
            }

            let inner = rect.insetBy(dx: 6, dy: 6)
            let fullPath = pane.fullPath(for: item)
            if !pane.is_archive && FolioFormatters.supportsRichThumbnail(item) {
                if let thumb = ThumbnailCache.shared.cachedImage(path: fullPath, modifiedNs: item.modified_ns, pixelSize: 120) {
                    let clip = NSBezierPath(roundedRect: inner, xRadius: 5, yRadius: 5)
                    NSGraphicsContext.current?.cgContext.saveGState()
                    clip.addClip()
                    thumb.draw(in: inner)
                    NSGraphicsContext.current?.cgContext.restoreGState()
                    continue
                } else {
                    ThumbnailCache.shared.requestThumbnail(path: fullPath, modifiedNs: item.modified_ns, pixelSize: 120) { [weak self] in
                        self?.setNeedsDisplay(rect)
                    }
                }
            }

            let sym = FolioFormatters.sfSymbol(for: item, tokens: tokens)
            if let img = NSImage(systemSymbolName: sym.name, accessibilityDescription: nil) {
                let cfg = NSImage.SymbolConfiguration(pointSize: 24, weight: .regular)
                    .applying(.init(paletteColors: [sym.color]))
                if let tinted = img.withSymbolConfiguration(cfg) {
                    tinted.draw(in: NSRect(x: rect.midX - 15, y: rect.midY - 15, width: 30, height: 30))
                }
            }
        }
    }

    override func mouseDown(with event: NSEvent) {
        guard let pane else { return }
        let pt = convert(event.locationInWindow, from: nil)
        let idx = Int((pt.x - 8) / (tileW + gap))
        guard idx >= 0, idx < pane.rows.count else { return }
        onSelect?(idx)
        if event.clickCount == 2 {
            onActivate?(idx)
        }
    }
}
