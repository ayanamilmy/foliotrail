import AppKit
import Quartz

/// Native macOS 14+ AppKit flagship window shell for FolioTrail.
/// Renders strictly from Rust `ViewModelDTO` and `ThemeTokensDTO` (`ui-tokens`) with zero hardcoded colors.
@MainActor
final class MainWindowController: NSWindowController, NSTextFieldDelegate, NSSearchFieldDelegate, NSWindowDelegate {
    private struct PaletteCommand {
        let id: String
        let titleZh: String
        let titleEn: String
        let shortcut: String
        let symbol: String
        let run: @MainActor (MainWindowController) -> Void

        @MainActor var displayTitle: String { L10n.t(titleZh, titleEn) }
        var searchBlob: String { (titleZh + " " + titleEn).lowercased() }
    }

    var onLanguageChanged: (() -> Void)?

    private let bridge: EngineBridge
    private var latestVM: ViewModelDTO?
    private var latestTokens: ThemeTokensDTO?

    private let rootView = NSView()
    private let titlebarBackdrop = NSVisualEffectView()
    private let titlebarTabs = NSStackView()

    // Mandatory 40px Navigation & Address Chrome (`DESIGN_SYSTEM.md` §1.2)
    private let toolbarView = NSView()
    private let sidebarBtn = NSButton()
    private let backBtn = HistoryNavButton()
    private let forwardBtn = HistoryNavButton()
    private let upBtn = NSButton()
    private let refreshBtn = NSButton()

    private let breadcrumbBox = NSView()
    private let breadcrumbStack = NSStackView()
    private let addressField = NSTextField()

    private let gitPillBtn = NSButton()
    private var gitPillWidthConstraint: NSLayoutConstraint?

    private let filterField = NSSearchField()
    private let viewModeBtn = NSButton()
    private let splitBtn = NSButton()
    private let previewBtn = NSButton()
    private let themeBtn = NSButton()

    // Main Split Layout
    private let mainSplit = NSSplitView()
    private let sidebarVC = SidebarViewController()
    private let panesSplit = NSSplitView()
    private let leftPaneVC: PaneViewController
    private let rightPaneVC: PaneViewController
    private let previewVC = PreviewPaneViewController()

    // Bottom 28px Status Bar (`DESIGN_SYSTEM.md` §1.5)
    private let statusBar = NSView()
    private let statusLeftLabel = NSTextField(labelWithString: "")
    private let archiveBadgeLabel = NSTextField(labelWithString: "")
    private let transferPill = NSButton()
    private let statusFreeLabel = NSTextField(labelWithString: "")
    private let hiddenBtn = NSButton()
    private let densityBtn = NSButton()

    // Dual-Mode Floating Command Palette (`⌘K` Instant Search + `>` / `⌘⇧P` Command Launcher)
    private let paletteOverlay = NSVisualEffectView()
    private let paletteInput = NSTextField()
    private let paletteBadge = NSTextField(labelWithString: "")
    private let paletteResultsStack = NSStackView()
    private var lastPaletteOpen = false
    private var commandModeOpen = false
    private var commandModeQuery = ""
    private var commandModeSelected = 0
    private var filteredCommands: [PaletteCommand] = []

    // Floating Transfer Queue Drawer
    private let transferDrawer = NSVisualEffectView()
    private let transferDrawerStack = NSStackView()

    // Bottom-center Non-Blocking Toast Capsule (auto-dismissing)
    private let toastCapsule = NSView()
    private let toastLabel = NSTextField(labelWithString: "")
    private var lastToastText: String?
    private var toastDismissWork: DispatchWorkItem?

    // Native kernel directory watchers (`EVFILT_VNODE`)
    private var leftWatcher: DirectoryWatcher?
    private var rightWatcher: DirectoryWatcher?

    // Retained modal sheet controller & Quick Look items
    private var activeBatchSheet: BatchRenameSheetController?
    private var quickLookURLs: [URL] = []

    // Cached render state to avoid redundant AppKit view rebuilds on delta ticks
    private var lastTabsSignature = ""
    private var lastBreadcrumbsSignature = ""
    private var lastSidebarSignature = ""
    private var lastLocalClipboardCopyChangeCount: Int = -1

    private var keyMonitor: Any?

    private lazy var allCommands: [PaletteCommand] = [
        PaletteCommand(id: "dual", titleZh: "切换双栏分屏视图", titleEn: "Toggle Dual-Pane Split View", shortcut: "⌘\\", symbol: "rectangle.split.2x1") { $0.actToggleDualPane() },
        PaletteCommand(id: "swap", titleZh: "互换左右窗格目录", titleEn: "Swap Left & Right Panes", shortcut: "", symbol: "arrow.left.arrow.right") { $0.bridge.dispatch(["type": "SwapPanes"]) },
        PaletteCommand(id: "sync", titleZh: "同步另一栏到当前目录", titleEn: "Sync Other Pane to Current Folder", shortcut: "", symbol: "rectangle.on.rectangle") {
            if let p = $0.latestVM?.active_pane { $0.bridge.dispatch(["type": "SyncOtherPane", "from_pane": p]) }
        },
        PaletteCommand(id: "copy_other", titleZh: "复制选中项到另一栏", titleEn: "Copy Selected to Other Pane", shortcut: "F5", symbol: "arrow.right.doc.on.clipboard") {
            if let p = $0.latestVM?.active_pane { $0.bridge.dispatch(["type": "CopyToOtherPane", "from_pane": p]) }
        },
        PaletteCommand(id: "move_other", titleZh: "移动选中项到另一栏", titleEn: "Move Selected to Other Pane", shortcut: "F6", symbol: "arrow.right.square") {
            if let p = $0.latestVM?.active_pane { $0.bridge.dispatch(["type": "MoveToOtherPane", "from_pane": p]) }
        },
        PaletteCommand(id: "batch_rename", titleZh: "批量重命名选中项目…", titleEn: "Batch Rename Selected Items…", shortcut: "⌘⇧R", symbol: "wand.and.stars") { $0.actBatchRename() },
        PaletteCommand(id: "compress", titleZh: "将选中项压缩为 ZIP", titleEn: "Compress Selected to ZIP Archive", shortcut: "", symbol: "archivebox.fill") {
            if let p = $0.latestVM?.active_pane { $0.bridge.dispatch(["type": "CompressSelection", "pane": p]) }
        },
        PaletteCommand(id: "new_folder", titleZh: "新建文件夹", titleEn: "Create New Folder", shortcut: "⌘⇧N", symbol: "folder.badge.plus") { $0.actNewFolder() },
        PaletteCommand(id: "duplicate", titleZh: "创建选中项副本", titleEn: "Duplicate Selected Items", shortcut: "⌘D", symbol: "plus.square.on.square") {
            if let p = $0.latestVM?.active_pane { $0.bridge.dispatch(["type": "DuplicateSelection", "pane": p]) }
        },
        PaletteCommand(id: "terminal", titleZh: "在终端中打开当前目录", titleEn: "Open Current Folder in Terminal", shortcut: "", symbol: "terminal") {
            if let p = $0.latestVM?.active_pane { $0.bridge.dispatch(["type": "LaunchTerminal", "pane": p]) }
        },
        PaletteCommand(id: "vscode", titleZh: "在 VS Code 中打开当前目录", titleEn: "Open Current Folder in VS Code", shortcut: "", symbol: "chevron.left.forwardslash.chevron.right") {
            if let path = $0.latestVM?.activePaneDTO.path {
                $0.bridge.dispatch(["type": "OpenWithApp", "path": path, "app_name": "Visual Studio Code"])
            }
        },
        PaletteCommand(id: "cursor", titleZh: "在 Cursor 中打开当前目录", titleEn: "Open Current Folder in Cursor", shortcut: "", symbol: "sparkles") {
            if let path = $0.latestVM?.activePaneDTO.path {
                $0.bridge.dispatch(["type": "OpenWithApp", "path": path, "app_name": "Cursor"])
            }
        },
        PaletteCommand(id: "finder", titleZh: "在访达中显示当前目录", titleEn: "Reveal Current Folder in Finder", shortcut: "", symbol: "finder") {
            if let path = $0.latestVM?.activePaneDTO.path {
                $0.bridge.dispatch(["type": "RevealInFinder", "path": path])
            }
        },
        PaletteCommand(id: "quicklook", titleZh: "打开系统原生快速查看", titleEn: "Open Native macOS Quick Look", shortcut: "⇧空格", symbol: "eye") { $0.actToggleQuickLook() },
        PaletteCommand(id: "view_details", titleZh: "切换到详细列表视图", titleEn: "Switch to Details View", shortcut: "⌘1", symbol: "list.bullet") { $0.bridge.dispatch(["type": "SetViewMode", "mode": "details"]) },
        PaletteCommand(id: "view_grid", titleZh: "切换到缩略图网格视图", titleEn: "Switch to Thumbnail Grid View", shortcut: "⌘2", symbol: "square.grid.2x2") { $0.bridge.dispatch(["type": "SetViewMode", "mode": "grid"]) },
        PaletteCommand(id: "view_gallery", titleZh: "切换到画廊胶片视图", titleEn: "Switch to Gallery Filmstrip View", shortcut: "⌘3", symbol: "squares.below.rectangle") { $0.bridge.dispatch(["type": "SetViewMode", "mode": "gallery"]) },
        PaletteCommand(id: "hidden", titleZh: "显示 / 隐藏点文件 (.dotfiles)", titleEn: "Toggle Hidden Files (.dotfiles)", shortcut: "⌘⇧.", symbol: "eye.slash") {
            if let p = $0.latestVM?.active_pane { $0.bridge.dispatch(["type": "ToggleShowHidden", "pane": p]) }
        },
        PaletteCommand(id: "density", titleZh: "切换行高密度（紧凑 / 默认 / 舒适）", titleEn: "Cycle Row Density (Compact / Default / Comfortable)", shortcut: "", symbol: "line.3.horizontal.decrease") { $0.actCycleDensity() },
        PaletteCommand(id: "theme", titleZh: "切换深色 / 浅色外观", titleEn: "Toggle Dark / Light Appearance", shortcut: "", symbol: "sun.max") { $0.actToggleTheme() },
        PaletteCommand(id: "lang", titleZh: "切换界面语言（简体中文 / English）", titleEn: "Switch Language (Chinese / English)", shortcut: "", symbol: "globe") { $0.actToggleLanguage() },
        PaletteCommand(id: "pin", titleZh: "固定当前文件夹到边栏", titleEn: "Pin Current Folder to Sidebar", shortcut: "", symbol: "pin") {
            if let pane = $0.latestVM?.activePaneDTO, !pane.is_archive, !pane.path.hasPrefix("virtual://") {
                let lbl = URL(fileURLWithPath: pane.path).lastPathComponent
                $0.bridge.dispatch(["type": "PinFolder", "path": pane.path, "label": lbl])
            }
        },
        PaletteCommand(id: "undo", titleZh: "撤销上一步文件操作 (WAL)", titleEn: "Undo Last File Operation (WAL)", shortcut: "⌘Z", symbol: "arrow.uturn.backward") { $0.actUndo() },
        PaletteCommand(id: "redo", titleZh: "重做文件操作 (WAL)", titleEn: "Redo File Operation (WAL)", shortcut: "⌘⇧Z", symbol: "arrow.uturn.forward") { $0.actRedo() },
    ]

    init(bridge: EngineBridge) {
        self.bridge = bridge
        self.leftPaneVC = PaneViewController(paneId: "left", bridge: bridge)
        self.rightPaneVC = PaneViewController(paneId: "right", bridge: bridge)

        let window = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 1360, height: 840),
            styleMask: [.titled, .closable, .miniaturizable, .resizable, .fullSizeContentView],
            backing: .buffered,
            defer: false
        )
        window.title = "FolioTrail"
        window.titleVisibility = .hidden
        window.titlebarAppearsTransparent = true
        window.minSize = NSSize(width: 940, height: 580)
        window.center()

        super.init(window: window)
        window.delegate = self

        restoreSessionWindowFrame()
        setupWatchers()
        setupUI()
        setupKeyMonitor()

        bridge.onUpdate = { [weak self] vm, tokens in
            self?.render(vm: vm, tokens: tokens)
        }
        applySavedPreferences()
        bridge.refreshSnapshot()
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { nil }

    deinit {
        if let monitor = keyMonitor {
            NSEvent.removeMonitor(monitor)
        }
    }

    private func setupWatchers() {
        leftWatcher = DirectoryWatcher { [weak self] in
            self?.bridge.dispatch(["type": "Refresh", "pane": "left"])
        }
        rightWatcher = DirectoryWatcher { [weak self] in
            guard let self, self.latestVM?.right != nil else { return }
            self.bridge.dispatch(["type": "Refresh", "pane": "right"])
        }
    }

    // MARK: - Session Persistence

    private func restoreSessionWindowFrame() {
        if let frameStr = UserDefaults.standard.string(forKey: "ft.windowFrame") {
            let rect = NSRectFromString(frameStr)
            if rect.width >= 900 && rect.height >= 540 {
                window?.setFrame(rect, display: false)
            }
        }
    }

    private func applySavedPreferences() {
        let ud = UserDefaults.standard
        if ud.object(forKey: "ft.darkMode") != nil {
            bridge.dispatch(["type": "SetTheme", "dark": ud.bool(forKey: "ft.darkMode")])
        }
        if let density = ud.string(forKey: "ft.density") {
            bridge.dispatch(["type": "SetDensity", "density": density])
        }
        if let viewMode = ud.string(forKey: "ft.viewMode") {
            bridge.dispatch(["type": "SetViewMode", "mode": viewMode])
        }
        if ud.bool(forKey: "ft.dualPane") {
            bridge.dispatch(["type": "ToggleDualPane"])
        }
    }

    private func persistSession(_ vm: ViewModelDTO) {
        let ud = UserDefaults.standard
        ud.set(vm.dark_mode, forKey: "ft.darkMode")
        ud.set(vm.density.lowercased(), forKey: "ft.density")
        ud.set(vm.view_mode, forKey: "ft.viewMode")
        ud.set(vm.right != nil, forKey: "ft.dualPane")
        if !vm.left.is_archive && !vm.left.path.hasPrefix("virtual://") {
            ud.set(vm.left.path, forKey: "ft.lastLeftPath")
        }
        if let r = vm.right, !r.is_archive && !r.path.hasPrefix("virtual://") {
            ud.set(r.path, forKey: "ft.lastRightPath")
        }
    }

    func windowDidMove(_ notification: Notification) { saveWindowFrame() }
    func windowDidResize(_ notification: Notification) { saveWindowFrame() }
    func windowWillClose(_ notification: Notification) { saveWindowFrame() }

    private func saveWindowFrame() {
        if let frame = window?.frame {
            UserDefaults.standard.set(NSStringFromRect(frame), forKey: "ft.windowFrame")
        }
    }

    // MARK: - View Construction

    private func setupUI() {
        rootView.wantsLayer = true
        window?.contentView = rootView

        setupTitlebarTabs()
        setupToolbar()
        setupMainSplit()
        setupStatusBar()
        setupOverlays()

        NSLayoutConstraint.activate([
            titlebarBackdrop.leadingAnchor.constraint(equalTo: rootView.leadingAnchor),
            titlebarBackdrop.trailingAnchor.constraint(equalTo: rootView.trailingAnchor),
            titlebarBackdrop.topAnchor.constraint(equalTo: rootView.topAnchor),
            titlebarBackdrop.heightAnchor.constraint(equalToConstant: 40),

            toolbarView.leadingAnchor.constraint(equalTo: rootView.leadingAnchor),
            toolbarView.trailingAnchor.constraint(equalTo: rootView.trailingAnchor),
            toolbarView.topAnchor.constraint(equalTo: titlebarBackdrop.bottomAnchor),
            toolbarView.heightAnchor.constraint(equalToConstant: 40),

            mainSplit.leadingAnchor.constraint(equalTo: rootView.leadingAnchor),
            mainSplit.trailingAnchor.constraint(equalTo: rootView.trailingAnchor),
            mainSplit.topAnchor.constraint(equalTo: toolbarView.bottomAnchor),
            mainSplit.bottomAnchor.constraint(equalTo: statusBar.topAnchor),

            statusBar.leadingAnchor.constraint(equalTo: rootView.leadingAnchor),
            statusBar.trailingAnchor.constraint(equalTo: rootView.trailingAnchor),
            statusBar.bottomAnchor.constraint(equalTo: rootView.bottomAnchor),
            statusBar.heightAnchor.constraint(equalToConstant: 28),
        ])
    }

    private func setupTitlebarTabs() {
        titlebarBackdrop.material = .titlebar
        titlebarBackdrop.blendingMode = .behindWindow
        titlebarBackdrop.translatesAutoresizingMaskIntoConstraints = false

        titlebarTabs.orientation = .horizontal
        titlebarTabs.alignment = .centerY
        titlebarTabs.spacing = 4
        titlebarTabs.translatesAutoresizingMaskIntoConstraints = false
        titlebarBackdrop.addSubview(titlebarTabs)

        NSLayoutConstraint.activate([
            titlebarTabs.leadingAnchor.constraint(equalTo: titlebarBackdrop.leadingAnchor, constant: 78),
            titlebarTabs.trailingAnchor.constraint(lessThanOrEqualTo: titlebarBackdrop.trailingAnchor, constant: -16),
            titlebarTabs.centerYAnchor.constraint(equalTo: titlebarBackdrop.centerYAnchor),
        ])
        rootView.addSubview(titlebarBackdrop)
    }

    private func configureToolbarIcon(_ btn: NSButton, symbol: String, tooltip: String, action: Selector) {
        btn.isBordered = false
        btn.wantsLayer = true
        btn.layer?.cornerRadius = 6
        btn.target = self
        btn.action = action
        btn.toolTip = tooltip
        btn.image = NSImage(systemSymbolName: symbol, accessibilityDescription: tooltip)?
            .withSymbolConfiguration(NSImage.SymbolConfiguration(pointSize: 13.5, weight: .medium))
        btn.translatesAutoresizingMaskIntoConstraints = false
        NSLayoutConstraint.activate([
            btn.widthAnchor.constraint(equalToConstant: 28),
            btn.heightAnchor.constraint(equalToConstant: 28),
        ])
    }

    private func setupToolbar() {
        toolbarView.wantsLayer = true
        toolbarView.translatesAutoresizingMaskIntoConstraints = false

        configureToolbarIcon(sidebarBtn, symbol: "sidebar.left", tooltip: L10n.t("切换边栏 (⌘B)", "Toggle Sidebar (⌘B)"), action: #selector(actToggleSidebar))
        configureToolbarIcon(backBtn, symbol: "chevron.backward", tooltip: L10n.t("后退 (⌘[ — 右键查看历史)", "Back (⌘[ — Right-click for history)"), action: #selector(actGoBack))
        configureToolbarIcon(forwardBtn, symbol: "chevron.forward", tooltip: L10n.t("前进 (⌘] — 右键查看历史)", "Forward (⌘] — Right-click for history)"), action: #selector(actGoForward))
        configureToolbarIcon(upBtn, symbol: "arrow.up", tooltip: L10n.t("上层文件夹 (⌘↑)", "Up to Parent (⌘↑)"), action: #selector(actGoUp))
        configureToolbarIcon(refreshBtn, symbol: "arrow.clockwise", tooltip: L10n.t("刷新 / 停止 (⌘R)", "Refresh / Stop (⌘R)"), action: #selector(actRefreshOrStop))

        backBtn.onRightClick = { [weak self] event in
            self?.showHistoryMenu(back: true, event: event)
        }
        forwardBtn.onRightClick = { [weak self] event in
            self?.showHistoryMenu(back: false, event: event)
        }

        configureToolbarIcon(viewModeBtn, symbol: "square.grid.2x2", tooltip: L10n.t("切换视图：列表 / 网格 / 画廊 (⌘1/2/3)", "Cycle View Mode: Details / Grid / Gallery (⌘1/2/3)"), action: #selector(actCycleViewMode))
        configureToolbarIcon(splitBtn, symbol: "rectangle.split.2x1", tooltip: L10n.t("切换双栏视图 (⌘\\)", "Toggle Split Pane (⌘\\)"), action: #selector(actToggleDualPane))
        configureToolbarIcon(previewBtn, symbol: "sidebar.right", tooltip: L10n.t("切换预览栏 (空格)", "Toggle Preview Pane (Space)"), action: #selector(actTogglePreview))
        configureToolbarIcon(themeBtn, symbol: "sun.max", tooltip: L10n.t("切换深色 / 浅色外观", "Toggle Dark / Light Theme"), action: #selector(actToggleTheme))

        // Breadcrumb bar + editable address bar (`NAV-03`)
        breadcrumbBox.wantsLayer = true
        breadcrumbBox.layer?.cornerRadius = 6
        breadcrumbBox.layer?.borderWidth = 1
        breadcrumbBox.translatesAutoresizingMaskIntoConstraints = false

        let clickGesture = NSClickGestureRecognizer(target: self, action: #selector(actBeginAddressEdit))
        breadcrumbBox.addGestureRecognizer(clickGesture)

        breadcrumbStack.orientation = .horizontal
        breadcrumbStack.alignment = .centerY
        breadcrumbStack.spacing = 1
        breadcrumbStack.translatesAutoresizingMaskIntoConstraints = false
        breadcrumbBox.addSubview(breadcrumbStack)

        addressField.isBordered = false
        addressField.drawsBackground = false
        addressField.focusRingType = .none
        addressField.font = NSFont.systemFont(ofSize: 12.5)
        addressField.isHidden = true
        addressField.delegate = self
        addressField.translatesAutoresizingMaskIntoConstraints = false
        breadcrumbBox.addSubview(addressField)

        NSLayoutConstraint.activate([
            breadcrumbStack.leadingAnchor.constraint(equalTo: breadcrumbBox.leadingAnchor, constant: 8),
            breadcrumbStack.trailingAnchor.constraint(lessThanOrEqualTo: breadcrumbBox.trailingAnchor, constant: -8),
            breadcrumbStack.centerYAnchor.constraint(equalTo: breadcrumbBox.centerYAnchor),

            addressField.leadingAnchor.constraint(equalTo: breadcrumbBox.leadingAnchor, constant: 8),
            addressField.trailingAnchor.constraint(equalTo: breadcrumbBox.trailingAnchor, constant: -8),
            addressField.centerYAnchor.constraint(equalTo: breadcrumbBox.centerYAnchor),
        ])

        // Git Branch Pill (`git.branch` + ahead/behind + dirty count)
        gitPillBtn.isBordered = false
        gitPillBtn.wantsLayer = true
        gitPillBtn.layer?.cornerRadius = 11
        gitPillBtn.font = NSFont.monospacedDigitSystemFont(ofSize: 11, weight: .semibold)
        gitPillBtn.target = self
        gitPillBtn.action = #selector(actGitPillClicked)
        gitPillBtn.toolTip = L10n.t("Git 仓库 — 点击在终端中打开", "Git repository — Click to open Terminal here")
        gitPillBtn.isHidden = true
        gitPillBtn.translatesAutoresizingMaskIntoConstraints = false

        filterField.placeholderString = L10n.t("筛选当前目录 (⌘F)", "Filter (⌘F)")
        filterField.font = NSFont.systemFont(ofSize: 12)
        filterField.delegate = self
        filterField.sendsSearchStringImmediately = true
        filterField.translatesAutoresizingMaskIntoConstraints = false

        for sub in [
            sidebarBtn, backBtn, forwardBtn, upBtn, refreshBtn,
            breadcrumbBox, gitPillBtn, filterField,
            viewModeBtn, splitBtn, previewBtn, themeBtn,
        ] {
            toolbarView.addSubview(sub)
        }

        let gitW = gitPillBtn.widthAnchor.constraint(equalToConstant: 0)
        gitPillWidthConstraint = gitW

        NSLayoutConstraint.activate([
            sidebarBtn.leadingAnchor.constraint(equalTo: toolbarView.leadingAnchor, constant: 10),
            sidebarBtn.centerYAnchor.constraint(equalTo: toolbarView.centerYAnchor),

            backBtn.leadingAnchor.constraint(equalTo: sidebarBtn.trailingAnchor, constant: 6),
            backBtn.centerYAnchor.constraint(equalTo: toolbarView.centerYAnchor),

            forwardBtn.leadingAnchor.constraint(equalTo: backBtn.trailingAnchor, constant: 2),
            forwardBtn.centerYAnchor.constraint(equalTo: toolbarView.centerYAnchor),

            upBtn.leadingAnchor.constraint(equalTo: forwardBtn.trailingAnchor, constant: 2),
            upBtn.centerYAnchor.constraint(equalTo: toolbarView.centerYAnchor),

            refreshBtn.leadingAnchor.constraint(equalTo: upBtn.trailingAnchor, constant: 2),
            refreshBtn.centerYAnchor.constraint(equalTo: toolbarView.centerYAnchor),

            breadcrumbBox.leadingAnchor.constraint(equalTo: refreshBtn.trailingAnchor, constant: 10),
            breadcrumbBox.trailingAnchor.constraint(equalTo: gitPillBtn.leadingAnchor, constant: -8),
            breadcrumbBox.centerYAnchor.constraint(equalTo: toolbarView.centerYAnchor),
            breadcrumbBox.heightAnchor.constraint(equalToConstant: 28),

            gitPillBtn.trailingAnchor.constraint(equalTo: filterField.leadingAnchor, constant: -8),
            gitPillBtn.centerYAnchor.constraint(equalTo: toolbarView.centerYAnchor),
            gitPillBtn.heightAnchor.constraint(equalToConstant: 22),
            gitW,

            filterField.trailingAnchor.constraint(equalTo: viewModeBtn.leadingAnchor, constant: -8),
            filterField.centerYAnchor.constraint(equalTo: toolbarView.centerYAnchor),
            filterField.widthAnchor.constraint(equalToConstant: 168),

            viewModeBtn.trailingAnchor.constraint(equalTo: splitBtn.leadingAnchor, constant: -4),
            viewModeBtn.centerYAnchor.constraint(equalTo: toolbarView.centerYAnchor),

            splitBtn.trailingAnchor.constraint(equalTo: previewBtn.leadingAnchor, constant: -4),
            splitBtn.centerYAnchor.constraint(equalTo: toolbarView.centerYAnchor),

            previewBtn.trailingAnchor.constraint(equalTo: themeBtn.leadingAnchor, constant: -4),
            previewBtn.centerYAnchor.constraint(equalTo: toolbarView.centerYAnchor),

            themeBtn.trailingAnchor.constraint(equalTo: toolbarView.trailingAnchor, constant: -10),
            themeBtn.centerYAnchor.constraint(equalTo: toolbarView.centerYAnchor),
        ])

        rootView.addSubview(toolbarView)
    }

    private func setupMainSplit() {
        mainSplit.isVertical = true
        mainSplit.dividerStyle = .thin
        mainSplit.translatesAutoresizingMaskIntoConstraints = false

        panesSplit.isVertical = true
        panesSplit.dividerStyle = .thin
        panesSplit.translatesAutoresizingMaskIntoConstraints = false

        sidebarVC.onSelectPath = { [weak self] path in
            guard let self, let vm = self.latestVM else { return }
            self.bridge.dispatch(["type": "Navigate", "pane": vm.active_pane, "path": path])
        }
        sidebarVC.onOpenInNewTab = { [weak self] path in
            guard let self, let vm = self.latestVM else { return }
            self.bridge.dispatch(["type": "NewTab", "pane": vm.active_pane, "path": path])
        }
        sidebarVC.onOpenTerminal = { [weak self] path in
            self?.bridge.dispatch(["type": "OpenWithApp", "path": path, "app_name": "Terminal"])
        }
        sidebarVC.onUnpinPath = { [weak self] path in
            self?.bridge.dispatch(["type": "UnpinFolder", "path": path])
        }
        sidebarVC.onEjectVolume = { [weak self] path in
            self?.bridge.dispatch(["type": "EjectVolume", "path": path])
        }
        sidebarVC.onDropFiles = { [weak self] targetDir, paths, copy in
            self?.bridge.dispatch([
                "type": "DropPaths",
                "target_dir": targetDir,
                "paths": paths,
                "copy": copy,
            ])
        }

        for paneVC in [leftPaneVC, rightPaneVC] {
            paneVC.onRequestBatchRename = { [weak self] items, dir in
                self?.presentBatchRename(items: items, dir: dir)
            }
            paneVC.onRequestQuickLook = { [weak self] in
                self?.actToggleQuickLook()
            }
            paneVC.onSyncSystemPasteboardCopy = { [weak self] paths in
                self?.writePathsToSystemPasteboard(paths)
            }
        }

        previewVC.onQuickLook = { [weak self] in self?.actToggleQuickLook() }
        previewVC.onOpenItem = { [weak self] in
            if let p = self?.latestVM?.active_pane {
                self?.bridge.dispatch(["type": "ActivateFocusedRow", "pane": p])
            }
        }
        previewVC.onExtractArchive = { [weak self] archivePath in
            self?.bridge.dispatch(["type": "ExtractArchive", "archive_path": archivePath, "into_subfolder": true])
        }
        previewVC.onOpenTerminal = { [weak self] in
            if let p = self?.latestVM?.active_pane {
                self?.bridge.dispatch(["type": "LaunchTerminal", "pane": p])
            }
        }

        panesSplit.addArrangedSubview(leftPaneVC.view)
        panesSplit.addArrangedSubview(rightPaneVC.view)
        rightPaneVC.view.isHidden = true

        mainSplit.addArrangedSubview(sidebarVC.view)
        mainSplit.addArrangedSubview(panesSplit)
        mainSplit.addArrangedSubview(previewVC.view)

        sidebarVC.view.widthAnchor.constraint(greaterThanOrEqualToConstant: 165).isActive = true
        sidebarVC.view.widthAnchor.constraint(lessThanOrEqualToConstant: 360).isActive = true
        previewVC.view.widthAnchor.constraint(greaterThanOrEqualToConstant: 260).isActive = true
        previewVC.view.widthAnchor.constraint(lessThanOrEqualToConstant: 460).isActive = true
        previewVC.view.isHidden = true

        rootView.addSubview(mainSplit)
        DispatchQueue.main.async { [weak self] in
            self?.mainSplit.setPosition(220, ofDividerAt: 0)
        }
    }

    private func setupStatusBar() {
        statusBar.wantsLayer = true
        statusBar.translatesAutoresizingMaskIntoConstraints = false

        statusLeftLabel.font = NSFont.monospacedDigitSystemFont(ofSize: 11.5, weight: .regular)
        statusLeftLabel.translatesAutoresizingMaskIntoConstraints = false

        archiveBadgeLabel.font = NSFont.systemFont(ofSize: 10.5, weight: .semibold)
        archiveBadgeLabel.wantsLayer = true
        archiveBadgeLabel.layer?.cornerRadius = 8
        archiveBadgeLabel.isHidden = true
        archiveBadgeLabel.translatesAutoresizingMaskIntoConstraints = false

        transferPill.isBordered = false
        transferPill.wantsLayer = true
        transferPill.layer?.cornerRadius = 10
        transferPill.font = NSFont.monospacedDigitSystemFont(ofSize: 11, weight: .medium)
        transferPill.target = self
        transferPill.action = #selector(actToggleTransferDrawer)
        transferPill.isHidden = true
        transferPill.translatesAutoresizingMaskIntoConstraints = false

        statusFreeLabel.font = NSFont.monospacedDigitSystemFont(ofSize: 11.5, weight: .regular)
        statusFreeLabel.translatesAutoresizingMaskIntoConstraints = false

        hiddenBtn.isBordered = false
        hiddenBtn.font = NSFont.systemFont(ofSize: 11, weight: .medium)
        hiddenBtn.target = self
        hiddenBtn.action = #selector(actToggleHidden)
        hiddenBtn.toolTip = L10n.t("显示 / 隐藏点文件 (⌘⇧.)", "Show / Hide dotfiles (⌘⇧.)")
        hiddenBtn.translatesAutoresizingMaskIntoConstraints = false

        densityBtn.isBordered = false
        densityBtn.font = NSFont.systemFont(ofSize: 11.5, weight: .medium)
        densityBtn.target = self
        densityBtn.action = #selector(actCycleDensity)
        densityBtn.translatesAutoresizingMaskIntoConstraints = false

        for sub in [statusLeftLabel, archiveBadgeLabel, transferPill, statusFreeLabel, hiddenBtn, densityBtn] {
            statusBar.addSubview(sub)
        }

        NSLayoutConstraint.activate([
            statusLeftLabel.leadingAnchor.constraint(equalTo: statusBar.leadingAnchor, constant: 12),
            statusLeftLabel.centerYAnchor.constraint(equalTo: statusBar.centerYAnchor),

            archiveBadgeLabel.leadingAnchor.constraint(equalTo: statusLeftLabel.trailingAnchor, constant: 10),
            archiveBadgeLabel.centerYAnchor.constraint(equalTo: statusBar.centerYAnchor),

            transferPill.leadingAnchor.constraint(equalTo: archiveBadgeLabel.trailingAnchor, constant: 10),
            transferPill.centerYAnchor.constraint(equalTo: statusBar.centerYAnchor),
            transferPill.heightAnchor.constraint(equalToConstant: 20),

            densityBtn.trailingAnchor.constraint(equalTo: statusBar.trailingAnchor, constant: -12),
            densityBtn.centerYAnchor.constraint(equalTo: statusBar.centerYAnchor),

            hiddenBtn.trailingAnchor.constraint(equalTo: densityBtn.leadingAnchor, constant: -14),
            hiddenBtn.centerYAnchor.constraint(equalTo: statusBar.centerYAnchor),

            statusFreeLabel.trailingAnchor.constraint(equalTo: hiddenBtn.leadingAnchor, constant: -14),
            statusFreeLabel.centerYAnchor.constraint(equalTo: statusBar.centerYAnchor),
        ])
        rootView.addSubview(statusBar)
    }

    private func setupOverlays() {
        paletteOverlay.material = .popover
        paletteOverlay.blendingMode = .withinWindow
        paletteOverlay.wantsLayer = true
        paletteOverlay.layer?.cornerRadius = 10
        paletteOverlay.layer?.borderWidth = 1
        paletteOverlay.isHidden = true
        paletteOverlay.translatesAutoresizingMaskIntoConstraints = false

        paletteInput.isBordered = false
        paletteInput.drawsBackground = false
        paletteInput.focusRingType = .none
        paletteInput.placeholderString = L10n.t(
            "极速搜索文件 (⌘K) 或输入 > 启动命令 (⌘⇧P)…",
            "Search files (⌘K) or type > for commands (⌘⇧P)..."
        )
        paletteInput.font = NSFont.systemFont(ofSize: 14)
        paletteInput.delegate = self
        paletteInput.translatesAutoresizingMaskIntoConstraints = false

        paletteBadge.font = NSFont.systemFont(ofSize: 10.5, weight: .semibold)
        paletteBadge.translatesAutoresizingMaskIntoConstraints = false

        paletteResultsStack.orientation = .vertical
        paletteResultsStack.alignment = .leading
        paletteResultsStack.spacing = 2
        paletteResultsStack.translatesAutoresizingMaskIntoConstraints = false

        paletteOverlay.addSubview(paletteInput)
        paletteOverlay.addSubview(paletteBadge)
        paletteOverlay.addSubview(paletteResultsStack)
        rootView.addSubview(paletteOverlay)

        transferDrawer.material = .popover
        transferDrawer.blendingMode = .withinWindow
        transferDrawer.wantsLayer = true
        transferDrawer.layer?.cornerRadius = 8
        transferDrawer.layer?.borderWidth = 1
        transferDrawer.isHidden = true
        transferDrawer.translatesAutoresizingMaskIntoConstraints = false

        transferDrawerStack.orientation = .vertical
        transferDrawerStack.alignment = .leading
        transferDrawerStack.spacing = 6
        transferDrawerStack.edgeInsets = NSEdgeInsets(top: 10, left: 12, bottom: 10, right: 12)
        transferDrawerStack.translatesAutoresizingMaskIntoConstraints = false
        transferDrawer.addSubview(transferDrawerStack)
        rootView.addSubview(transferDrawer)

        toastCapsule.wantsLayer = true
        toastCapsule.layer?.cornerRadius = 14
        toastCapsule.layer?.borderWidth = 1
        toastCapsule.isHidden = true
        toastCapsule.translatesAutoresizingMaskIntoConstraints = false

        toastLabel.font = NSFont.systemFont(ofSize: 12, weight: .medium)
        toastLabel.translatesAutoresizingMaskIntoConstraints = false
        toastCapsule.addSubview(toastLabel)
        rootView.addSubview(toastCapsule)

        NSLayoutConstraint.activate([
            paletteOverlay.centerXAnchor.constraint(equalTo: rootView.centerXAnchor),
            paletteOverlay.topAnchor.constraint(equalTo: toolbarView.bottomAnchor, constant: 24),
            paletteOverlay.widthAnchor.constraint(equalToConstant: 640),
            paletteOverlay.heightAnchor.constraint(lessThanOrEqualToConstant: 460),

            paletteInput.leadingAnchor.constraint(equalTo: paletteOverlay.leadingAnchor, constant: 16),
            paletteInput.trailingAnchor.constraint(equalTo: paletteBadge.leadingAnchor, constant: -10),
            paletteInput.topAnchor.constraint(equalTo: paletteOverlay.topAnchor, constant: 12),
            paletteInput.heightAnchor.constraint(equalToConstant: 26),

            paletteBadge.trailingAnchor.constraint(equalTo: paletteOverlay.trailingAnchor, constant: -14),
            paletteBadge.centerYAnchor.constraint(equalTo: paletteInput.centerYAnchor),

            paletteResultsStack.leadingAnchor.constraint(equalTo: paletteOverlay.leadingAnchor, constant: 8),
            paletteResultsStack.trailingAnchor.constraint(equalTo: paletteOverlay.trailingAnchor, constant: -8),
            paletteResultsStack.topAnchor.constraint(equalTo: paletteInput.bottomAnchor, constant: 10),
            paletteResultsStack.bottomAnchor.constraint(equalTo: paletteOverlay.bottomAnchor, constant: -10),

            transferDrawer.leadingAnchor.constraint(equalTo: rootView.leadingAnchor, constant: 20),
            transferDrawer.bottomAnchor.constraint(equalTo: statusBar.topAnchor, constant: -8),
            transferDrawer.widthAnchor.constraint(equalToConstant: 360),

            transferDrawerStack.leadingAnchor.constraint(equalTo: transferDrawer.leadingAnchor),
            transferDrawerStack.trailingAnchor.constraint(equalTo: transferDrawer.trailingAnchor),
            transferDrawerStack.topAnchor.constraint(equalTo: transferDrawer.topAnchor),
            transferDrawerStack.bottomAnchor.constraint(equalTo: transferDrawer.bottomAnchor),

            toastCapsule.centerXAnchor.constraint(equalTo: rootView.centerXAnchor),
            toastCapsule.bottomAnchor.constraint(equalTo: statusBar.topAnchor, constant: -14),
            toastCapsule.heightAnchor.constraint(equalToConstant: 28),

            toastLabel.leadingAnchor.constraint(equalTo: toastCapsule.leadingAnchor, constant: 14),
            toastLabel.trailingAnchor.constraint(equalTo: toastCapsule.trailingAnchor, constant: -14),
            toastLabel.centerYAnchor.constraint(equalTo: toastCapsule.centerYAnchor),
        ])
    }

    // MARK: - ViewModel Rendering

    private func render(vm: ViewModelDTO, tokens: ThemeTokensDTO) {
        self.latestVM = vm
        self.latestTokens = tokens

        persistSession(vm)

        // Update kernel directory watchers whenever pane paths change
        leftWatcher?.watch(path: vm.left.path)
        rightWatcher?.watch(path: vm.right?.path)

        window?.appearance = NSAppearance(named: vm.dark_mode ? .darkAqua : .aqua)
        rootView.layer?.backgroundColor = tokens.surface_backdrop.nsColor.cgColor
        toolbarView.layer?.backgroundColor = tokens.surface_backdrop.nsColor.cgColor
        statusBar.layer?.backgroundColor = tokens.surface_backdrop.nsColor.cgColor

        let activePane = vm.activePaneDTO
        renderTitlebarTabs(pane: activePane, tokens: tokens)
        renderToolbar(vm: vm, activePane: activePane, tokens: tokens)

        // Sidebar (rebuild only when entries, activePath, theme, or language changes)
        sidebarVC.view.isHidden = !vm.sidebar_visible
        let sidebarSig = "\(L10n.current.rawValue)|\(vm.dark_mode)|\(activePane.path)|\(vm.sidebar_entries.map { "\($0.label):\($0.path):\($0.online)" }.joined(separator: ","))"
        if sidebarSig != lastSidebarSignature {
            lastSidebarSignature = sidebarSig
            sidebarVC.update(entries: vm.sidebar_entries, activePath: activePane.path, tokens: tokens)
        }

        // Dual / Single Pane
        let isDual = (vm.right != nil)
        leftPaneVC.update(
            pane: vm.left,
            tokens: tokens,
            rowHeight: vm.row_height,
            viewMode: vm.view_mode,
            isDualPane: isDual,
            inlineRename: vm.inline_rename
        )
        if let right = vm.right {
            rightPaneVC.view.isHidden = false
            rightPaneVC.update(
                pane: right,
                tokens: tokens,
                rowHeight: vm.row_height,
                viewMode: vm.view_mode,
                isDualPane: true,
                inlineRename: vm.inline_rename
            )
        } else {
            rightPaneVC.view.isHidden = true
        }

        // Rich Preview Pane
        previewVC.view.isHidden = !vm.preview_pane_open
        if vm.preview_pane_open {
            previewVC.update(pane: activePane, snippet: vm.preview_snippet, tokens: tokens)
        }

        // Live-sync Quick Look if panel is open
        if QLPreviewPanel.sharedPreviewPanelExists(), let panel = QLPreviewPanel.shared(), panel.isVisible {
            refreshQuickLookURLs()
            panel.reloadData()
        }

        renderStatusBar(vm: vm, activePane: activePane, tokens: tokens)
        renderCommandPalette(palette: vm.command_palette, tokens: tokens)
        renderTransferDrawer(vm: vm, tokens: tokens)
        renderToast(toast: vm.toast, tokens: tokens)
    }

    private func renderTitlebarTabs(pane: PaneDTO, tokens: ThemeTokensDTO) {
        let sig = "\(L10n.current.rawValue)|\(tokens.dark)|" + pane.tabs.map { "\($0.id):\($0.title):\($0.active):\($0.loading)" }.joined(separator: "|")
        guard sig != lastTabsSignature else { return }
        lastTabsSignature = sig

        for v in titlebarTabs.arrangedSubviews {
            titlebarTabs.removeArrangedSubview(v)
            v.removeFromSuperview()
        }

        for tab in pane.tabs {
            let chip = NSView()
            chip.wantsLayer = true
            chip.layer?.cornerRadius = tokens.radius_sm
            chip.layer?.backgroundColor = (tab.active ? tokens.surface_elevated.nsColor : NSColor.clear).cgColor
            chip.translatesAutoresizingMaskIntoConstraints = false

            let titleBtn = NSButton(title: L10n.tabTitle(tab.title), target: self, action: #selector(actSelectTitlebarTab(_:)))
            titleBtn.tag = Int(tab.id)
            titleBtn.isBordered = false
            titleBtn.font = NSFont.systemFont(ofSize: 12, weight: tab.active ? .medium : .regular)
            titleBtn.contentTintColor = tab.active ? tokens.text_primary.nsColor : tokens.text_secondary.nsColor
            titleBtn.translatesAutoresizingMaskIntoConstraints = false

            let closeBtn = NSButton(title: "×", target: self, action: #selector(actCloseTitlebarTab(_:)))
            closeBtn.tag = Int(tab.id)
            closeBtn.isBordered = false
            closeBtn.font = NSFont.systemFont(ofSize: 12, weight: .regular)
            closeBtn.contentTintColor = tokens.text_muted.nsColor
            closeBtn.translatesAutoresizingMaskIntoConstraints = false

            chip.addSubview(titleBtn)
            chip.addSubview(closeBtn)

            NSLayoutConstraint.activate([
                chip.heightAnchor.constraint(equalToConstant: 26),
                titleBtn.leadingAnchor.constraint(equalTo: chip.leadingAnchor, constant: 10),
                titleBtn.centerYAnchor.constraint(equalTo: chip.centerYAnchor),
                titleBtn.widthAnchor.constraint(lessThanOrEqualToConstant: 160),
                closeBtn.leadingAnchor.constraint(equalTo: titleBtn.trailingAnchor, constant: 4),
                closeBtn.trailingAnchor.constraint(equalTo: chip.trailingAnchor, constant: -6),
                closeBtn.centerYAnchor.constraint(equalTo: chip.centerYAnchor),
            ])
            titlebarTabs.addArrangedSubview(chip)
        }

        let newBtn = NSButton(title: "+", target: self, action: #selector(actNewTab))
        newBtn.isBordered = false
        newBtn.font = NSFont.systemFont(ofSize: 15, weight: .regular)
        newBtn.contentTintColor = tokens.text_secondary.nsColor
        newBtn.toolTip = L10n.t("新建标签页 (⌘T)", "New Tab (⌘T)")
        titlebarTabs.addArrangedSubview(newBtn)
    }

    private func renderToolbar(vm: ViewModelDTO, activePane: PaneDTO, tokens: ThemeTokensDTO) {
        let activeTint = tokens.text_primary.nsColor
        let disabledTint = tokens.text_muted.nsColor

        sidebarBtn.contentTintColor = vm.sidebar_visible ? tokens.accent_primary.nsColor : activeTint
        backBtn.isEnabled = activePane.can_go_back
        backBtn.contentTintColor = activePane.can_go_back ? activeTint : disabledTint
        forwardBtn.isEnabled = activePane.can_go_forward
        forwardBtn.contentTintColor = activePane.can_go_forward ? activeTint : disabledTint
        upBtn.isEnabled = activePane.can_go_up
        upBtn.contentTintColor = activePane.can_go_up ? activeTint : disabledTint

        let refSymbol = activePane.loading ? "xmark" : "arrow.clockwise"
        refreshBtn.image = NSImage(systemSymbolName: refSymbol, accessibilityDescription: "Refresh")?
            .withSymbolConfiguration(NSImage.SymbolConfiguration(pointSize: 13.5, weight: .medium))
        refreshBtn.contentTintColor = activePane.loading ? tokens.accent_primary.nsColor : activeTint

        let vmSymbol: String
        switch vm.view_mode {
        case "grid": vmSymbol = "squares.below.rectangle"
        case "gallery": vmSymbol = "list.bullet"
        default: vmSymbol = "square.grid.2x2"
        }
        viewModeBtn.image = NSImage(systemSymbolName: vmSymbol, accessibilityDescription: "View Mode")?
            .withSymbolConfiguration(NSImage.SymbolConfiguration(pointSize: 13.5, weight: .medium))
        viewModeBtn.contentTintColor = activeTint

        splitBtn.contentTintColor = (vm.right != nil) ? tokens.accent_primary.nsColor : activeTint
        previewBtn.contentTintColor = vm.preview_pane_open ? tokens.accent_primary.nsColor : activeTint

        let themeSym = vm.dark_mode ? "sun.max" : "moon"
        themeBtn.image = NSImage(systemSymbolName: themeSym, accessibilityDescription: "Theme")?
            .withSymbolConfiguration(NSImage.SymbolConfiguration(pointSize: 13.5, weight: .medium))
        themeBtn.contentTintColor = activeTint

        // Git Branch Pill
        if let git = activePane.git {
            var label = "  ⎇ \(git.branch)"
            if git.ahead > 0 { label += " ↑\(git.ahead)" }
            if git.behind > 0 { label += " ↓\(git.behind)" }
            if git.dirty_count > 0 { label += " •\(git.dirty_count)" }
            label += "  "
            gitPillBtn.title = label
            let tint = git.dirty_count > 0 ? tokens.status_warning.nsColor : tokens.status_success.nsColor
            gitPillBtn.contentTintColor = tint
            gitPillBtn.layer?.backgroundColor = tint.withAlphaComponent(0.15).cgColor
            gitPillBtn.isHidden = false
            let fitted = min(max(gitPillBtn.intrinsicContentSize.width + 4, 64), 210)
            gitPillWidthConstraint?.constant = fitted
        } else {
            gitPillBtn.isHidden = true
            gitPillWidthConstraint?.constant = 0
        }

        breadcrumbBox.layer?.backgroundColor = tokens.surface_input.nsColor.cgColor
        breadcrumbBox.layer?.borderColor = (vm.address_edit != nil ? tokens.accent_primary.nsColor : tokens.border_subtle.nsColor).cgColor

        if let editText = vm.address_edit {
            breadcrumbStack.isHidden = true
            addressField.isHidden = false
            addressField.textColor = tokens.text_primary.nsColor
            if addressField.stringValue != editText {
                addressField.stringValue = editText
            }
            if window?.firstResponder !== addressField.currentEditor() {
                window?.makeFirstResponder(addressField)
            }
        } else {
            breadcrumbStack.isHidden = false
            addressField.isHidden = true

            let crumbSig = "\(tokens.dark)|\(activePane.is_archive)|" + activePane.breadcrumbs.map { "\($0.label)=\($0.path)" }.joined(separator: ">")
            if crumbSig != lastBreadcrumbsSignature {
                lastBreadcrumbsSignature = crumbSig
                for v in breadcrumbStack.arrangedSubviews {
                    breadcrumbStack.removeArrangedSubview(v)
                    v.removeFromSuperview()
                }
                if activePane.is_archive {
                    let arcIcon = NSImageView()
                    arcIcon.image = NSImage(systemSymbolName: "archivebox.fill", accessibilityDescription: "Archive")?
                        .withSymbolConfiguration(NSImage.SymbolConfiguration(pointSize: 11.5, weight: .medium))
                    arcIcon.contentTintColor = tokens.icon_archive.nsColor
                    breadcrumbStack.addArrangedSubview(arcIcon)
                }
                for (idx, crumb) in activePane.breadcrumbs.enumerated() {
                    if idx > 0 {
                        let parentPath = activePane.breadcrumbs[idx - 1].path
                        let chev = BreadcrumbChevronButton(parentPath: parentPath, tokens: tokens) { [weak self] btn, pPath in
                            self?.showBreadcrumbSiblingsMenu(for: pPath, anchor: btn)
                        }
                        breadcrumbStack.addArrangedSubview(chev)
                    }
                    let btn = BreadcrumbButton(
                        title: crumb.label,
                        path: crumb.path,
                        tokens: tokens,
                        onNavigate: { [weak self] targetPath in
                            guard let self, let curVM = self.latestVM else { return }
                            self.bridge.dispatch(["type": "Navigate", "pane": curVM.active_pane, "path": targetPath])
                        },
                        onDrop: { [weak self] targetDir, paths, copy in
                            self?.bridge.dispatch([
                                "type": "DropPaths",
                                "target_dir": targetDir,
                                "paths": paths,
                                "copy": copy,
                            ])
                        }
                    )
                    breadcrumbStack.addArrangedSubview(btn)
                }
            }
        }

        if filterField.stringValue != activePane.filter_query && window?.firstResponder !== filterField.currentEditor() {
            filterField.stringValue = activePane.filter_query
        }
    }

    private func renderStatusBar(vm: ViewModelDTO, activePane: PaneDTO, tokens: ThemeTokensDTO) {
        statusLeftLabel.textColor = tokens.text_secondary.nsColor
        statusFreeLabel.textColor = tokens.text_secondary.nsColor
        densityBtn.contentTintColor = tokens.text_secondary.nsColor
        hiddenBtn.contentTintColor = activePane.show_hidden ? tokens.accent_primary.nsColor : tokens.text_muted.nsColor

        var leftText = L10n.t("\(activePane.visible_items) 个项目", "\(activePane.visible_items) items")
        if !activePane.filter_query.isEmpty {
            leftText += L10n.t("（共 \(activePane.total_items) 项）", " (filtered from \(activePane.total_items))")
        }
        if activePane.selected_count > 0 {
            leftText += L10n.t(
                "  •  已选 \(activePane.selected_count) 项 (\(FolioFormatters.formatBytes(activePane.selected_bytes)))",
                "  •  \(activePane.selected_count) selected (\(FolioFormatters.formatBytes(activePane.selected_bytes)))"
            )
        }
        statusLeftLabel.stringValue = leftText

        if activePane.is_archive {
            archiveBadgeLabel.isHidden = false
            archiveBadgeLabel.stringValue = L10n.t("  压缩包虚拟目录  ", "  ARCHIVE VFS  ")
            archiveBadgeLabel.textColor = tokens.icon_archive.nsColor
            archiveBadgeLabel.layer?.backgroundColor = tokens.icon_archive.withAlpha(0.16).cgColor
        } else {
            archiveBadgeLabel.isHidden = true
        }

        if let free = activePane.volume_free_bytes {
            statusFreeLabel.stringValue = L10n.t(
                "可用 \(FolioFormatters.formatBytes(free))",
                "\(FolioFormatters.formatBytes(free)) free"
            )
        } else {
            statusFreeLabel.stringValue = ""
        }

        hiddenBtn.title = activePane.show_hidden
            ? L10n.t("隐藏文件：开", "Hidden: On")
            : L10n.t("隐藏文件：关", "Hidden: Off")
        densityBtn.title = L10n.t("密度：\(L10n.density(vm.density))", "Density: \(vm.density)")

        if let job = vm.transfer_jobs.first {
            transferPill.isHidden = false
            let pct = Int(job.progress * 100)
            transferPill.title = "  \(job.title) \(pct)%  "
            transferPill.layer?.backgroundColor = tokens.surface_selected.nsColor.cgColor
            transferPill.contentTintColor = tokens.text_primary.nsColor
        } else {
            transferPill.isHidden = true
        }
    }

    private func renderCommandPalette(palette: CommandPaletteDTO?, tokens: ThemeTokensDTO) {
        let shouldShow = commandModeOpen || (palette != nil)
        guard shouldShow else {
            paletteOverlay.isHidden = true
            lastPaletteOpen = false
            return
        }
        paletteOverlay.isHidden = false
        paletteOverlay.layer?.borderColor = tokens.border_strong.nsColor.cgColor
        paletteInput.textColor = tokens.text_primary.nsColor

        if !lastPaletteOpen {
            lastPaletteOpen = true
            paletteInput.stringValue = commandModeOpen ? commandModeQuery : (palette?.query ?? "")
            window?.makeFirstResponder(paletteInput)
            if let ed = paletteInput.currentEditor() {
                ed.selectedRange = NSRange(location: (paletteInput.stringValue as NSString).length, length: 0)
            }
        }

        for v in paletteResultsStack.arrangedSubviews {
            paletteResultsStack.removeArrangedSubview(v)
            v.removeFromSuperview()
        }

        if commandModeOpen {
            paletteBadge.stringValue = L10n.t("命令模式 (>)", "Commands (>)")
            paletteBadge.textColor = tokens.status_success.nsColor
            let needle = commandModeQuery.dropFirst().trimmingCharacters(in: .whitespaces).lowercased()
            filteredCommands = needle.isEmpty
                ? allCommands
                : allCommands.filter { fuzzyMatches($0.searchBlob, needle) }
            commandModeSelected = min(commandModeSelected, max(filteredCommands.count - 1, 0))

            if filteredCommands.isEmpty {
                let lbl = NSTextField(labelWithString: L10n.t("没有匹配的命令", "No matching commands"))
                lbl.font = NSFont.systemFont(ofSize: 12.5)
                lbl.textColor = tokens.text_muted.nsColor
                paletteResultsStack.addArrangedSubview(lbl)
                return
            }

            for (idx, cmd) in filteredCommands.prefix(10).enumerated() {
                let row = CommandActionRow(
                    title: cmd.displayTitle,
                    shortcut: cmd.shortcut,
                    symbol: cmd.symbol,
                    selected: idx == commandModeSelected,
                    tokens: tokens
                ) { [weak self] in
                    self?.executeCommand(cmd)
                }
                paletteResultsStack.addArrangedSubview(row)
                row.widthAnchor.constraint(equalTo: paletteResultsStack.widthAnchor).isActive = true
            }
            return
        }

        guard let palette else { return }
        paletteBadge.stringValue = L10n.searchBackend(palette.backend_label)
        paletteBadge.textColor = tokens.accent_primary.nsColor

        if palette.results.isEmpty {
            let msg = palette.loading
                ? L10n.t("正在搜索…", "Searching...")
                : (palette.query.isEmpty
                    ? L10n.t("输入文件名即可极速搜索，或输入 > 切换到命令模式…", "Type a filename to search instantly, or '>' for commands...")
                    : L10n.t("未找到匹配文件", "No matches found"))
            let lbl = NSTextField(labelWithString: msg)
            lbl.font = NSFont.systemFont(ofSize: 12.5)
            lbl.textColor = tokens.text_muted.nsColor
            paletteResultsStack.addArrangedSubview(lbl)
            return
        }

        for (idx, hit) in palette.results.prefix(10).enumerated() {
            let selected = (idx == palette.selected)
            let rowBtn = PaletteHitRow(hit: hit, selected: selected, tokens: tokens) { [weak self] in
                guard let self else { return }
                let delta = idx - palette.selected
                if delta != 0 {
                    self.bridge.dispatch(["type": "MovePaletteSelection", "delta": delta])
                }
                self.bridge.dispatch(["type": "CommitPaletteSelection"])
            }
            paletteResultsStack.addArrangedSubview(rowBtn)
            rowBtn.widthAnchor.constraint(equalTo: paletteResultsStack.widthAnchor).isActive = true
        }
    }

    private func renderTransferDrawer(vm: ViewModelDTO, tokens: ThemeTokensDTO) {
        let open = vm.transfer_drawer_open && !vm.transfer_jobs.isEmpty
        transferDrawer.isHidden = !open
        guard open else { return }

        transferDrawer.layer?.borderColor = tokens.border_strong.nsColor.cgColor
        for v in transferDrawerStack.arrangedSubviews {
            transferDrawerStack.removeArrangedSubview(v)
            v.removeFromSuperview()
        }
        for job in vm.transfer_jobs {
            let lbl = NSTextField(labelWithString: "\(job.title) — \(Int(job.progress * 100))% (\(FolioFormatters.formatBytes(job.bytes_per_sec))/s)")
            lbl.font = NSFont.monospacedDigitSystemFont(ofSize: 12, weight: .medium)
            lbl.textColor = tokens.text_primary.nsColor
            transferDrawerStack.addArrangedSubview(lbl)
        }
    }

    private func renderToast(toast: ToastDTO?, tokens: ThemeTokensDTO) {
        guard let toast else {
            toastCapsule.isHidden = true
            lastToastText = nil
            toastDismissWork?.cancel()
            return
        }
        toastCapsule.isHidden = false
        toastCapsule.layer?.backgroundColor = tokens.surface_elevated.nsColor.cgColor
        let borderColor: NSColor
        switch toast.level {
        case "success": borderColor = tokens.status_success.nsColor
        case "warning": borderColor = tokens.status_warning.nsColor
        case "error": borderColor = tokens.status_danger.nsColor
        default: borderColor = tokens.accent_primary.nsColor
        }
        toastCapsule.layer?.borderColor = borderColor.cgColor
        toastLabel.textColor = tokens.text_primary.nsColor
        toastLabel.stringValue = L10n.translateToast(toast.text)

        if lastToastText != toast.text {
            lastToastText = toast.text
            toastDismissWork?.cancel()
            let work = DispatchWorkItem { [weak self] in
                self?.bridge.dispatch(["type": "DismissToast"])
            }
            toastDismissWork = work
            DispatchQueue.main.asyncAfter(deadline: .now() + 3.2, execute: work)
        }
    }

    // MARK: - Breadcrumb Sibling Menu & History Dropdown

    private func showBreadcrumbSiblingsMenu(for parentPath: String, anchor: NSView) {
        let subdirs = bridge.listSubdirs(path: parentPath)
        guard !subdirs.isEmpty else { return }
        let menu = NSMenu()
        for sub in subdirs {
            let mi = NSMenuItem(title: sub.name, action: #selector(handleMenuNavigate(_:)), keyEquivalent: "")
            mi.target = self
            mi.representedObject = sub.path
            mi.image = NSImage(systemSymbolName: "folder.fill", accessibilityDescription: sub.name)
            menu.addItem(mi)
        }
        menu.popUp(positioning: nil, at: NSPoint(x: 0, y: anchor.bounds.height + 2), in: anchor)
    }

    @objc private func handleMenuNavigate(_ sender: NSMenuItem) {
        guard let path = sender.representedObject as? String, let pane = latestVM?.active_pane else { return }
        bridge.dispatch(["type": "Navigate", "pane": pane, "path": path])
    }

    private func showHistoryMenu(back: Bool, event: NSEvent) {
        guard let vm = latestVM else { return }
        let list = back ? vm.activePaneDTO.back_history : vm.activePaneDTO.forward_history
        guard !list.isEmpty else { return }
        let menu = NSMenu()
        for (idx, path) in list.enumerated() {
            let name = URL(fileURLWithPath: path).lastPathComponent
            let mi = NSMenuItem(title: name.isEmpty ? path : name, action: #selector(handleHistoryJump(_:)), keyEquivalent: "")
            mi.target = self
            mi.tag = (back ? 1 : -1) * (idx + 1)
            mi.toolTip = path
            menu.addItem(mi)
        }
        NSMenu.popUpContextMenu(menu, with: event, for: back ? backBtn : forwardBtn)
    }

    @objc private func handleHistoryJump(_ sender: NSMenuItem) {
        guard let pane = latestVM?.active_pane else { return }
        let back = sender.tag > 0
        let steps = abs(sender.tag)
        bridge.dispatch(["type": "NavigateHistory", "pane": pane, "back": back, "steps": steps])
    }

    // MARK: - Batch Rename & System Pasteboard Sync

    private func presentBatchRename(items: [RowDTO], dir: String) {
        guard let tokens = latestTokens, let parentWindow = window else { return }
        let sheet = BatchRenameSheetController(items: items, baseDir: dir, tokens: tokens) { [weak self] pairs in
            guard let self else { return }
            let jsonPairs = pairs.map { [$0.0, $0.1] }
            self.bridge.dispatch(["type": "BatchRename", "pairs": jsonPairs])
        }
        self.activeBatchSheet = sheet
        if let sheetWindow = sheet.window {
            parentWindow.beginSheet(sheetWindow) { [weak self] _ in
                self?.activeBatchSheet = nil
            }
        }
    }

    private func writePathsToSystemPasteboard(_ paths: [String]) {
        guard !paths.isEmpty else { return }
        let urls = paths.map { URL(fileURLWithPath: $0) as NSURL }
        let pb = NSPasteboard.general
        pb.clearContents()
        pb.writeObjects(urls)
        lastLocalClipboardCopyChangeCount = pb.changeCount
    }

    private func smartPasteIntoActivePane() {
        guard let vm = latestVM else { return }
        let pb = NSPasteboard.general
        // If another app (like Finder) placed file URLs on the system pasteboard since our last copy, paste those!
        if pb.changeCount != lastLocalClipboardCopyChangeCount,
           let urls = pb.readObjects(forClasses: [NSURL.self], options: [.urlReadingFileURLsOnly: true]) as? [URL],
           !urls.isEmpty
        {
            bridge.dispatch([
                "type": "PasteExternalPaths",
                "pane": vm.active_pane,
                "paths": urls.map(\.path),
                "is_cut": false,
            ])
            return
        }
        bridge.dispatch(["type": "PasteIntoPane", "pane": vm.active_pane])
    }

    // MARK: - Command Mode Execution

    private func openCommandMode() {
        commandModeOpen = true
        commandModeQuery = ">"
        commandModeSelected = 0
        lastPaletteOpen = false
        if let vm = latestVM, let tokens = latestTokens {
            renderCommandPalette(palette: vm.command_palette, tokens: tokens)
        }
    }

    private func closeAllPalettes() {
        commandModeOpen = false
        commandModeQuery = ""
        commandModeSelected = 0
        lastPaletteOpen = false
        bridge.dispatch(["type": "DismissCommandPalette"])
        if let tokens = latestTokens {
            renderCommandPalette(palette: nil, tokens: tokens)
        }
        window?.makeFirstResponder(nil)
    }

    private func executeCommand(_ cmd: PaletteCommand) {
        closeAllPalettes()
        cmd.run(self)
    }

    private func fuzzyMatches(_ haystack: String, _ needle: String) -> Bool {
        if haystack.contains(needle) { return true }
        var it = haystack.makeIterator()
        for ch in needle {
            var found = false
            while let h = it.next() {
                if h == ch { found = true; break }
            }
            if !found { return false }
        }
        return true
    }

    // MARK: - Keyboard Shortcuts (100% Finder + Commander + Power-User Parity)

    private func setupKeyMonitor() {
        keyMonitor = NSEvent.addLocalMonitorForEvents(matching: .keyDown) { [weak self] event in
            guard let self, event.window === self.window else { return event }
            return self.handleKeyDown(event) ? nil : event
        }
    }

    private func handleKeyDown(_ event: NSEvent) -> Bool {
        guard let vm = latestVM else { return false }
        let mods = event.modifierFlags.intersection([.command, .shift, .option, .control])
        let pane = vm.active_pane
        let chars = event.charactersIgnoringModifiers?.lowercased() ?? ""

        // Command Palette active interception (both File Search and `>` Command Mode)
        if commandModeOpen || vm.command_palette != nil {
            if event.keyCode == 53 { // Esc
                closeAllPalettes()
                return true
            }
            if event.keyCode == 125 { // Down
                if commandModeOpen {
                    commandModeSelected = min(commandModeSelected + 1, max(filteredCommands.count - 1, 0))
                    if let tokens = latestTokens { renderCommandPalette(palette: vm.command_palette, tokens: tokens) }
                } else {
                    bridge.dispatch(["type": "MovePaletteSelection", "delta": 1])
                }
                return true
            }
            if event.keyCode == 126 { // Up
                if commandModeOpen {
                    commandModeSelected = max(commandModeSelected - 1, 0)
                    if let tokens = latestTokens { renderCommandPalette(palette: vm.command_palette, tokens: tokens) }
                } else {
                    bridge.dispatch(["type": "MovePaletteSelection", "delta": -1])
                }
                return true
            }
            if event.keyCode == 36 { // Return
                if commandModeOpen {
                    if commandModeSelected >= 0 && commandModeSelected < filteredCommands.count {
                        executeCommand(filteredCommands[commandModeSelected])
                    } else {
                        closeAllPalettes()
                    }
                } else {
                    bridge.dispatch(["type": "CommitPaletteSelection"])
                }
                return true
            }
            return false
        }

        // Global Cmd shortcuts
        if mods == .command {
            switch chars {
            case "k":
                commandModeOpen = false
                bridge.dispatch(["type": "OpenCommandPalette"])
                return true
            case "l":
                bridge.dispatch(["type": "BeginAddressEdit", "pane": pane])
                return true
            case "f":
                window?.makeFirstResponder(filterField)
                return true
            case "b":
                bridge.dispatch(["type": "ToggleSidebar"])
                return true
            case "\\":
                bridge.dispatch(["type": "ToggleDualPane"])
                return true
            case "t":
                bridge.dispatch(["type": "NewTab", "pane": pane, "path": vm.activePaneDTO.path])
                return true
            case "w":
                if let activeTab = vm.activePaneDTO.tabs.first(where: { $0.active }) {
                    bridge.dispatch(["type": "CloseTab", "pane": pane, "tab_id": activeTab.id])
                }
                return true
            case "r":
                bridge.dispatch(["type": "RefreshOrStop", "pane": pane])
                return true
            case "[":
                bridge.dispatch(["type": "GoBack", "pane": pane])
                return true
            case "]":
                bridge.dispatch(["type": "GoForward", "pane": pane])
                return true
            case "i":
                bridge.dispatch(["type": "OpenProperties", "pane": pane])
                return true
            case "d":
                bridge.dispatch(["type": "DuplicateSelection", "pane": pane])
                return true
            case "z":
                bridge.dispatch(["type": "RequestUndo"])
                return true
            case "1":
                bridge.dispatch(["type": "SetViewMode", "mode": "details"])
                return true
            case "2":
                bridge.dispatch(["type": "SetViewMode", "mode": "grid"])
                return true
            case "3":
                bridge.dispatch(["type": "SetViewMode", "mode": "gallery"])
                return true
            default:
                break
            }
            if event.keyCode == 126 { // Cmd+Up -> Up to parent
                bridge.dispatch(["type": "GoUp", "pane": pane])
                return true
            }
            if event.keyCode == 51 { // Cmd+Backspace -> Move to Trash
                bridge.dispatch(["type": "TrashSelection", "pane": pane])
                return true
            }
        }

        if mods == [.command, .option], event.keyCode == 51 {
            confirmPermanentDelete(pane: pane)
            return true
        }

        if mods == [.command, .shift] {
            switch chars {
            case "p":
                openCommandMode()
                return true
            case "r":
                actBatchRename()
                return true
            case "c":
                copyActivePathsToClipboard()
                return true
            case "t":
                bridge.dispatch(["type": "ReopenClosedTab"])
                return true
            case "n":
                bridge.dispatch(["type": "CreateNewFolder", "pane": pane])
                return true
            case "z":
                bridge.dispatch(["type": "RequestRedo"])
                return true
            case ".":
                bridge.dispatch(["type": "ToggleShowHidden", "pane": pane])
                return true
            default:
                break
            }
        }

        // If user is actively typing in a text field, let AppKit handle normal typing.
        if window?.firstResponder is NSTextView {
            return false
        }

        // File-list shortcuts
        if mods == .command {
            switch chars {
            case "a":
                bridge.dispatch(["type": "SelectAll", "pane": pane])
                return true
            case "c":
                bridge.dispatch(["type": "CopySelection", "pane": pane])
                let paths = vm.activePaneDTO.selectedItems.map { vm.activePaneDTO.fullPath(for: $0) }
                writePathsToSystemPasteboard(paths)
                return true
            case "x":
                bridge.dispatch(["type": "CutSelection", "pane": pane])
                return true
            case "v":
                smartPasteIntoActivePane()
                return true
            default:
                break
            }
        }

        // Shift+Space -> Native macOS Quick Look (`QLPreviewPanel`)
        if mods == .shift && event.keyCode == 49 {
            actToggleQuickLook()
            return true
        }

        switch event.keyCode {
        case 49: // Space -> Zero-latency preview pane toggle (`MED-01`)
            bridge.dispatch(["type": "ToggleQuickPreview"])
            return true
        case 48: // Tab -> Switch active pane in dual-pane mode (Commander muscle memory!)
            if vm.right != nil {
                let nextPane = (pane == "left") ? "right" : "left"
                bridge.dispatch(["type": "ActivatePane", "pane": nextPane])
                return true
            }
            return false
        case 96: // F5 -> Copy to other pane
            bridge.dispatch(["type": "CopyToOtherPane", "from_pane": pane])
            return true
        case 97: // F6 -> Move to other pane
            bridge.dispatch(["type": "MoveToOtherPane", "from_pane": pane])
            return true
        case 120: // F2 -> Stem-only inline rename (or Batch Rename when multiple files selected!)
            if vm.activePaneDTO.selected_count > 1 {
                actBatchRename()
            } else {
                bridge.dispatch(["type": "StartInlineRename", "pane": pane])
            }
            return true
        case 36: // Return -> Open focused item
            bridge.dispatch(["type": "ActivateFocusedRow", "pane": pane])
            return true
        case 51: // Backspace without Cmd -> delete last char of live Type-to-Filter
            if mods.isEmpty && !vm.activePaneDTO.filter_query.isEmpty {
                let trimmed = String(vm.activePaneDTO.filter_query.dropLast())
                filterField.stringValue = trimmed
                bridge.dispatch(["type": "SetFilterQuery", "pane": pane, "query": trimmed])
                return true
            }
            return false
        case 53: // Esc -> Clear live filter / cancel cut dimming / dismiss toast
            if !vm.activePaneDTO.filter_query.isEmpty {
                filterField.stringValue = ""
                bridge.dispatch(["type": "SetFilterQuery", "pane": pane, "query": ""])
            }
            bridge.dispatch(["type": "ClearCutClipboard"])
            bridge.dispatch(["type": "DismissToast"])
            return true
        case 125: // Down arrow
            bridge.dispatch(["type": "MoveFocus", "pane": pane, "delta": 1, "extend_selection": mods.contains(.shift)])
            return true
        case 126: // Up arrow
            bridge.dispatch(["type": "MoveFocus", "pane": pane, "delta": -1, "extend_selection": mods.contains(.shift)])
            return true
        case 123: // Left arrow (Gallery / Grid navigation)
            if vm.view_mode != "details" {
                bridge.dispatch(["type": "MoveFocus", "pane": pane, "delta": -1, "extend_selection": mods.contains(.shift)])
                return true
            }
            return false
        case 124: // Right arrow (Gallery / Grid navigation)
            if vm.view_mode != "details" {
                bridge.dispatch(["type": "MoveFocus", "pane": pane, "delta": 1, "extend_selection": mods.contains(.shift)])
                return true
            }
            return false
        default:
            // Type-to-filter directly in the file list (`SRCH-01`)
            if mods.isEmpty || mods == .shift,
               let raw = event.characters,
               raw.count == 1,
               let scalar = raw.unicodeScalars.first,
               CharacterSet.alphanumerics.contains(scalar)
            {
                let nextFilter = vm.activePaneDTO.filter_query + raw
                filterField.stringValue = nextFilter
                bridge.dispatch(["type": "SetFilterQuery", "pane": pane, "query": nextFilter])
                return true
            }
            return false
        }
    }

    private func confirmPermanentDelete(pane: String) {
        guard let vm = latestVM else { return }
        let count = vm.activePaneDTO.selected_count
        guard count > 0 else { return }
        let alert = NSAlert()
        alert.alertStyle = .critical
        alert.messageText = L10n.t("确定要永久删除这 \(count) 个项目吗？", "Permanently delete \(count) item(s)?")
        alert.informativeText = L10n.t(
            "此操作无法撤销。如需安全删除，请使用 ⌘Backspace 移到废纸篓。",
            "This cannot be undone. Use ⌘Backspace to move items to Trash safely."
        )
        bridge.dispatch(["type": "PermanentDeleteSelection", "pane": pane])
        alert.addButton(withTitle: L10n.t("取消", "Cancel"))
        alert.addButton(withTitle: L10n.t("永久删除", "Delete Permanently"))
        if alert.runModal() == .alertSecondButtonReturn {
            bridge.dispatch(["type": "ConfirmPermanentDelete", "pane": pane])
        } else {
            bridge.dispatch(["type": "DismissToast"])
        }
    }

    private func copyActivePathsToClipboard() {
        guard let pane = latestVM?.activePaneDTO else { return }
        let selected = pane.selectedItems
        let paths = selected.isEmpty ? [pane.path] : selected.map { pane.fullPath(for: $0) }
        NSPasteboard.general.clearContents()
        NSPasteboard.general.setString(paths.joined(separator: "\n"), forType: .string)
    }

    // MARK: - NSTextFieldDelegate / NSSearchFieldDelegate

    func controlTextDidChange(_ obj: Notification) {
        guard let vm = latestVM else { return }
        if obj.object as? NSTextField === addressField {
            let t = addressField.stringValue
            bridge.dispatch(["type": "UpdateAddressText", "text": t, "cursor_char": t.count])
        } else if obj.object as? NSSearchField === filterField {
            bridge.dispatch(["type": "SetFilterQuery", "pane": vm.active_pane, "query": filterField.stringValue])
        } else if obj.object as? NSTextField === paletteInput {
            let text = paletteInput.stringValue
            if text.hasPrefix(">") {
                commandModeOpen = true
                commandModeQuery = text
                commandModeSelected = 0
                if let tokens = latestTokens {
                    renderCommandPalette(palette: vm.command_palette, tokens: tokens)
                }
            } else {
                if commandModeOpen {
                    commandModeOpen = false
                    bridge.dispatch(["type": "OpenCommandPalette"])
                }
                bridge.dispatch(["type": "UpdatePaletteQuery", "query": text])
            }
        }
    }

    func control(_ control: NSControl, textView: NSTextView, doCommandBy commandSelector: Selector) -> Bool {
        if control === addressField {
            if commandSelector == #selector(NSResponder.insertNewline(_:)) {
                bridge.dispatch(["type": "CommitAddressEdit"])
                return true
            }
            if commandSelector == #selector(NSResponder.cancelOperation(_:)) {
                bridge.dispatch(["type": "CancelAddressEdit"])
                return true
            }
        }
        if control === paletteInput {
            if commandSelector == #selector(NSResponder.insertNewline(_:)) {
                if commandModeOpen {
                    if commandModeSelected >= 0 && commandModeSelected < filteredCommands.count {
                        executeCommand(filteredCommands[commandModeSelected])
                    } else {
                        closeAllPalettes()
                    }
                } else {
                    bridge.dispatch(["type": "CommitPaletteSelection"])
                }
                return true
            }
            if commandSelector == #selector(NSResponder.cancelOperation(_:)) {
                closeAllPalettes()
                return true
            }
        }
        return false
    }

    // MARK: - Native macOS Quick Look (`QLPreviewPanel`)

    private func refreshQuickLookURLs() {
        guard let pane = latestVM?.activePaneDTO, !pane.is_archive else {
            quickLookURLs = []
            return
        }
        let items = pane.selectedItems.isEmpty ? (pane.focusedItem.map { [$0] } ?? []) : pane.selectedItems
        quickLookURLs = items.map { URL(fileURLWithPath: pane.fullPath(for: $0)) }
    }

    @objc func actToggleQuickLook() {
        refreshQuickLookURLs()
        guard !quickLookURLs.isEmpty else { return }
        if QLPreviewPanel.sharedPreviewPanelExists(), let panel = QLPreviewPanel.shared(), panel.isVisible {
            panel.orderOut(nil)
        } else if let panel = QLPreviewPanel.shared() {
            panel.dataSource = self
            panel.delegate = self
            panel.reloadData()
            panel.makeKeyAndOrderFront(nil)
        }
    }

    // MARK: - Menu / Button Actions

    func applySnapshotOptions(dark: Bool?, dual: Bool?, preview: Bool?, selectRow: Int?) {
        if let dark {
            bridge.dispatch(["type": "SetTheme", "dark": dark])
        }
        if let dual {
            let currentlyDual = (latestVM?.right != nil)
            if dual != currentlyDual {
                bridge.dispatch(["type": "ToggleDualPane"])
            }
        }
        if let preview {
            let currentlyOpen = latestVM?.preview_pane_open ?? false
            if preview != currentlyOpen {
                bridge.dispatch(["type": "TogglePreviewPane"])
            }
        }
        if let row = selectRow {
            DispatchQueue.main.asyncAfter(deadline: .now() + 0.7) { [weak self] in
                self?.bridge.dispatch([
                    "type": "ClickRow",
                    "pane": "left",
                    "row": row,
                    "ctrl": false,
                    "shift": false,
                ])
            }
        }
    }

    func captureWindowPNG(to outputPath: String) {
        guard let window, let contentView = window.contentView else { return }
        contentView.layoutSubtreeIfNeeded()
        contentView.displayIfNeeded()
        let bounds = contentView.bounds
        guard let rep = contentView.bitmapImageRepForCachingDisplay(in: bounds) else { return }
        contentView.cacheDisplay(in: bounds, to: rep)

        // Wrap with clean macOS window shadow & rounded corners + traffic light dots for crisp README presentation
        let scale = window.backingScaleFactor
        let pxW = Int(bounds.width * scale)
        let pxH = Int(bounds.height * scale)
        guard let outRep = NSBitmapImageRep(
            bitmapDataPlanes: nil,
            pixelsWide: pxW,
            pixelsHigh: pxH,
            bitsPerSample: 8,
            samplesPerPixel: 4,
            hasAlpha: true,
            isPlanar: false,
            colorSpaceName: .deviceRGB,
            bytesPerRow: 0,
            bitsPerPixel: 0
        ) else { return }
        outRep.size = bounds.size

        NSGraphicsContext.saveGraphicsState()
        if let ctx = NSGraphicsContext(bitmapImageRep: outRep) {
            NSGraphicsContext.current = ctx
            let clip = NSBezierPath(roundedRect: bounds, xRadius: 12, yRadius: 12)
            clip.addClip()
            rep.draw(in: bounds)

            // Draw native macOS traffic lights in the top-left titlebar corner (since contentView sits beneath window chrome)
            let dots: [(CGFloat, NSColor)] = [
                (20, NSColor(srgbRed: 1.0, green: 0.37, blue: 0.34, alpha: 1.0)),
                (40, NSColor(srgbRed: 1.0, green: 0.74, blue: 0.18, alpha: 1.0)),
                (60, NSColor(srgbRed: 0.15, green: 0.79, blue: 0.25, alpha: 1.0)),
            ]
            let y = bounds.height - 26
            for (x, col) in dots {
                col.setFill()
                NSBezierPath(ovalIn: NSRect(x: x - 6, y: y, width: 12, height: 12)).fill()
            }

            // Crisp hairline window border
            NSColor.white.withAlphaComponent(latestVM?.dark_mode == true ? 0.12 : 0.0).setStroke()
            let border = NSBezierPath(roundedRect: bounds.insetBy(dx: 0.5, dy: 0.5), xRadius: 12, yRadius: 12)
            border.lineWidth = 1
            border.stroke()
        }
        NSGraphicsContext.restoreGraphicsState()

        if let data = outRep.representation(using: .png, properties: [:]) {
            try? data.write(to: URL(fileURLWithPath: outputPath))
        }
    }

    @objc func actToggleSidebar() { bridge.dispatch(["type": "ToggleSidebar"]) }
    @objc func actGoBack() { if let p = latestVM?.active_pane { bridge.dispatch(["type": "GoBack", "pane": p]) } }
    @objc func actGoForward() { if let p = latestVM?.active_pane { bridge.dispatch(["type": "GoForward", "pane": p]) } }
    @objc func actGoUp() { if let p = latestVM?.active_pane { bridge.dispatch(["type": "GoUp", "pane": p]) } }
    @objc func actRefreshOrStop() { if let p = latestVM?.active_pane { bridge.dispatch(["type": "RefreshOrStop", "pane": p]) } }
    @objc func actBeginAddressEdit() { if let p = latestVM?.active_pane { bridge.dispatch(["type": "BeginAddressEdit", "pane": p]) } }
    @objc func actCycleViewMode() { bridge.dispatch(["type": "CycleViewMode"]) }
    @objc func actToggleDualPane() { bridge.dispatch(["type": "ToggleDualPane"]) }
    @objc func actTogglePreview() { bridge.dispatch(["type": "TogglePreviewPane"]) }
    @objc func actToggleTheme() { bridge.dispatch(["type": "ToggleTheme"]) }
    @objc func actToggleLanguage() {
        L10n.toggleLanguage()
        refreshLocalizedStaticChrome()
        onLanguageChanged?()
        if let vm = latestVM, let tokens = latestTokens {
            render(vm: vm, tokens: tokens)
        }
    }

    private func refreshLocalizedStaticChrome() {
        sidebarBtn.toolTip = L10n.t("切换边栏 (⌘B)", "Toggle Sidebar (⌘B)")
        backBtn.toolTip = L10n.t("后退 (⌘[ — 右键查看历史)", "Back (⌘[ — Right-click for history)")
        forwardBtn.toolTip = L10n.t("前进 (⌘] — 右键查看历史)", "Forward (⌘] — Right-click for history)")
        upBtn.toolTip = L10n.t("上层文件夹 (⌘↑)", "Up to Parent (⌘↑)")
        refreshBtn.toolTip = L10n.t("刷新 / 停止 (⌘R)", "Refresh / Stop (⌘R)")
        viewModeBtn.toolTip = L10n.t("切换视图：列表 / 网格 / 画廊 (⌘1/2/3)", "Cycle View Mode: Details / Grid / Gallery (⌘1/2/3)")
        splitBtn.toolTip = L10n.t("切换双栏视图 (⌘\\)", "Toggle Split Pane (⌘\\)")
        previewBtn.toolTip = L10n.t("切换预览栏 (空格)", "Toggle Preview Pane (Space)")
        themeBtn.toolTip = L10n.t("切换深色 / 浅色外观", "Toggle Dark / Light Theme")
        gitPillBtn.toolTip = L10n.t("Git 仓库 — 点击在终端中打开", "Git repository — Click to open Terminal here")
        filterField.placeholderString = L10n.t("筛选当前目录 (⌘F)", "Filter (⌘F)")
        hiddenBtn.toolTip = L10n.t("显示 / 隐藏点文件 (⌘⇧.)", "Show / Hide dotfiles (⌘⇧.)")
        paletteInput.placeholderString = L10n.t(
            "极速搜索文件 (⌘K) 或输入 > 启动命令 (⌘⇧P)…",
            "Search files (⌘K) or type > for commands (⌘⇧P)..."
        )
    }
    @objc func actCycleDensity() { bridge.dispatch(["type": "CycleDensity"]) }
    @objc func actToggleHidden() { if let p = latestVM?.active_pane { bridge.dispatch(["type": "ToggleShowHidden", "pane": p]) } }
    @objc func actToggleTransferDrawer() { bridge.dispatch(["type": "ToggleTransferDrawer"]) }
    @objc func actOpenCommandPalette() { commandModeOpen = false; bridge.dispatch(["type": "OpenCommandPalette"]) }
    @objc func actOpenCommandLauncher() { openCommandMode() }
    @objc func actNewFolder() { if let p = latestVM?.active_pane { bridge.dispatch(["type": "CreateNewFolder", "pane": p]) } }
    @objc func actUndo() { bridge.dispatch(["type": "RequestUndo"]) }
    @objc func actRedo() { bridge.dispatch(["type": "RequestRedo"]) }
    @objc func actReopenClosedTab() { bridge.dispatch(["type": "ReopenClosedTab"]) }

    @objc func actBatchRename() {
        guard let pane = latestVM?.activePaneDTO, !pane.is_archive else { return }
        let items = pane.selectedItems.isEmpty ? (pane.focusedItem.map { [$0] } ?? []) : pane.selectedItems
        if !items.isEmpty {
            presentBatchRename(items: items, dir: pane.path)
        }
    }

    @objc func actGitPillClicked() {
        if let root = latestVM?.activePaneDTO.git?.repo_root {
            bridge.dispatch(["type": "OpenWithApp", "path": root, "app_name": "Terminal"])
        }
    }

    @objc func actNewTab() {
        guard let vm = latestVM else { return }
        bridge.dispatch(["type": "NewTab", "pane": vm.active_pane, "path": vm.activePaneDTO.path])
    }

    @objc private func actSelectTitlebarTab(_ sender: NSButton) {
        guard let vm = latestVM else { return }
        bridge.dispatch(["type": "SelectTab", "pane": vm.active_pane, "tab_id": UInt64(sender.tag)])
    }

    @objc private func actCloseTitlebarTab(_ sender: NSButton) {
        guard let vm = latestVM else { return }
        bridge.dispatch(["type": "CloseTab", "pane": vm.active_pane, "tab_id": UInt64(sender.tag)])
    }
}

extension MainWindowController: QLPreviewPanelDataSource, QLPreviewPanelDelegate {
    nonisolated func numberOfPreviewItems(in panel: QLPreviewPanel!) -> Int {
        MainActor.assumeIsolated { quickLookURLs.count }
    }

    nonisolated func previewPanel(_ panel: QLPreviewPanel!, previewItemAt index: Int) -> (any QLPreviewItem)! {
        MainActor.assumeIsolated { quickLookURLs[index] as NSURL }
    }
}

private final class HistoryNavButton: NSButton {
    var onRightClick: ((NSEvent) -> Void)?

    override func rightMouseDown(with event: NSEvent) {
        onRightClick?(event)
    }
}

@MainActor
private final class BreadcrumbChevronButton: NSButton {
    private let parentPath: String
    private let onOpenMenu: (NSButton, String) -> Void

    init(parentPath: String, tokens: ThemeTokensDTO, onOpenMenu: @escaping (NSButton, String) -> Void) {
        self.parentPath = parentPath
        self.onOpenMenu = onOpenMenu
        super.init(frame: .zero)
        self.title = "›"
        self.isBordered = false
        self.font = NSFont.systemFont(ofSize: 12, weight: .medium)
        self.contentTintColor = tokens.text_muted.nsColor
        self.target = self
        self.action = #selector(clicked)
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { nil }

    @objc private func clicked() {
        onOpenMenu(self, parentPath)
    }
}

@MainActor
private final class BreadcrumbButton: NSButton {
    private let targetPath: String
    private let tokens: ThemeTokensDTO
    private let onNavigate: (String) -> Void
    private let onDrop: (String, [String], Bool) -> Void

    init(
        title: String,
        path: String,
        tokens: ThemeTokensDTO,
        onNavigate: @escaping (String) -> Void,
        onDrop: @escaping (String, [String], Bool) -> Void
    ) {
        self.targetPath = path
        self.tokens = tokens
        self.onNavigate = onNavigate
        self.onDrop = onDrop
        super.init(frame: .zero)
        self.title = title
        self.isBordered = false
        self.wantsLayer = true
        self.layer?.cornerRadius = 4
        self.font = NSFont.systemFont(ofSize: 12, weight: .regular)
        self.contentTintColor = tokens.text_primary.nsColor
        self.target = self
        self.action = #selector(clicked)
        if !path.hasPrefix("virtual://") && !path.hasPrefix("archive://") {
            registerForDraggedTypes([.fileURL])
        }
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { nil }

    @objc private func clicked() {
        onNavigate(targetPath)
    }

    override func draggingEntered(_ sender: any NSDraggingInfo) -> NSDragOperation {
        layer?.backgroundColor = tokens.accent_primary.withAlpha(0.28).cgColor
        return NSEvent.modifierFlags.contains(.option) ? .copy : .move
    }

    override func draggingExited(_ sender: (any NSDraggingInfo)?) {
        layer?.backgroundColor = NSColor.clear.cgColor
    }

    override func performDragOperation(_ sender: any NSDraggingInfo) -> Bool {
        layer?.backgroundColor = NSColor.clear.cgColor
        guard let urls = sender.draggingPasteboard.readObjects(
            forClasses: [NSURL.self],
            options: [.urlReadingFileURLsOnly: true]
        ) as? [URL], !urls.isEmpty else {
            return false
        }
        onDrop(targetPath, urls.map(\.path), NSEvent.modifierFlags.contains(.option))
        return true
    }
}

@MainActor
private final class PaletteHitRow: NSView {
    private let onSelect: () -> Void

    init(hit: PaletteHitDTO, selected: Bool, tokens: ThemeTokensDTO, onSelect: @escaping () -> Void) {
        self.onSelect = onSelect
        super.init(frame: .zero)
        wantsLayer = true
        layer?.cornerRadius = tokens.radius_sm
        layer?.backgroundColor = (selected ? tokens.surface_selected.nsColor : NSColor.clear).cgColor
        translatesAutoresizingMaskIntoConstraints = false

        let iconView = NSImageView()
        let sym = hit.is_dir ? "folder.fill" : "doc.text"
        iconView.image = NSImage(systemSymbolName: sym, accessibilityDescription: nil)?
            .withSymbolConfiguration(NSImage.SymbolConfiguration(pointSize: 14, weight: .regular))
        iconView.contentTintColor = hit.is_dir ? tokens.icon_folder.nsColor : tokens.text_secondary.nsColor
        iconView.translatesAutoresizingMaskIntoConstraints = false

        let nameLbl = NSTextField(labelWithString: hit.name)
        nameLbl.font = NSFont.systemFont(ofSize: 13, weight: .medium)
        nameLbl.textColor = tokens.text_primary.nsColor
        nameLbl.lineBreakMode = .byTruncatingMiddle
        nameLbl.translatesAutoresizingMaskIntoConstraints = false

        let parentLbl = NSTextField(labelWithString: hit.parent)
        parentLbl.font = NSFont.systemFont(ofSize: 11)
        parentLbl.textColor = tokens.text_muted.nsColor
        parentLbl.lineBreakMode = .byTruncatingHead
        parentLbl.translatesAutoresizingMaskIntoConstraints = false

        addSubview(iconView)
        addSubview(nameLbl)
        addSubview(parentLbl)

        NSLayoutConstraint.activate([
            heightAnchor.constraint(equalToConstant: 40),
            iconView.leadingAnchor.constraint(equalTo: leadingAnchor, constant: 10),
            iconView.centerYAnchor.constraint(equalTo: centerYAnchor),
            iconView.widthAnchor.constraint(equalToConstant: 18),
            iconView.heightAnchor.constraint(equalToConstant: 18),

            nameLbl.leadingAnchor.constraint(equalTo: iconView.trailingAnchor, constant: 10),
            nameLbl.trailingAnchor.constraint(equalTo: trailingAnchor, constant: -10),
            nameLbl.topAnchor.constraint(equalTo: topAnchor, constant: 4),

            parentLbl.leadingAnchor.constraint(equalTo: iconView.trailingAnchor, constant: 10),
            parentLbl.trailingAnchor.constraint(equalTo: trailingAnchor, constant: -10),
            parentLbl.topAnchor.constraint(equalTo: nameLbl.bottomAnchor, constant: 1),
        ])
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { nil }

    override func mouseDown(with event: NSEvent) {
        onSelect()
    }
}

@MainActor
private final class CommandActionRow: NSView {
    private let onSelect: () -> Void

    init(title: String, shortcut: String, symbol: String, selected: Bool, tokens: ThemeTokensDTO, onSelect: @escaping () -> Void) {
        self.onSelect = onSelect
        super.init(frame: .zero)
        wantsLayer = true
        layer?.cornerRadius = tokens.radius_sm
        layer?.backgroundColor = (selected ? tokens.surface_selected.nsColor : NSColor.clear).cgColor
        translatesAutoresizingMaskIntoConstraints = false

        let icon = NSImageView()
        icon.image = NSImage(systemSymbolName: symbol, accessibilityDescription: title)?
            .withSymbolConfiguration(NSImage.SymbolConfiguration(pointSize: 13, weight: .medium))
        icon.contentTintColor = selected ? tokens.accent_primary.nsColor : tokens.text_secondary.nsColor
        icon.translatesAutoresizingMaskIntoConstraints = false

        let titleLbl = NSTextField(labelWithString: title)
        titleLbl.font = NSFont.systemFont(ofSize: 13, weight: .medium)
        titleLbl.textColor = tokens.text_primary.nsColor
        titleLbl.translatesAutoresizingMaskIntoConstraints = false

        let keyLbl = NSTextField(labelWithString: shortcut)
        keyLbl.font = NSFont.monospacedSystemFont(ofSize: 11, weight: .medium)
        keyLbl.textColor = tokens.text_muted.nsColor
        keyLbl.translatesAutoresizingMaskIntoConstraints = false

        addSubview(icon)
        addSubview(titleLbl)
        addSubview(keyLbl)

        NSLayoutConstraint.activate([
            heightAnchor.constraint(equalToConstant: 32),
            icon.leadingAnchor.constraint(equalTo: leadingAnchor, constant: 10),
            icon.centerYAnchor.constraint(equalTo: centerYAnchor),
            icon.widthAnchor.constraint(equalToConstant: 16),
            icon.heightAnchor.constraint(equalToConstant: 16),

            titleLbl.leadingAnchor.constraint(equalTo: icon.trailingAnchor, constant: 10),
            titleLbl.centerYAnchor.constraint(equalTo: centerYAnchor),

            keyLbl.trailingAnchor.constraint(equalTo: trailingAnchor, constant: -12),
            keyLbl.centerYAnchor.constraint(equalTo: centerYAnchor),
        ])
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { nil }

    override func mouseDown(with event: NSEvent) {
        onSelect()
    }
}
