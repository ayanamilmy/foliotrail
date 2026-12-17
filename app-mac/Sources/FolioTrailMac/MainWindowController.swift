import AppKit

/// Native macOS 14+ AppKit window shell for FolioTrail.
/// Renders strictly from Rust `ViewModelDTO` and `ThemeTokensDTO` (`ui-tokens`) with zero hardcoded colors.
@MainActor
final class MainWindowController: NSWindowController, NSTextFieldDelegate, NSSearchFieldDelegate {
    private let bridge: EngineBridge
    private var latestVM: ViewModelDTO?
    private var latestTokens: ThemeTokensDTO?

    private let rootView = NSView()
    private let titlebarBackdrop = NSVisualEffectView()
    private let titlebarTabs = NSStackView()

    // Mandatory 40px Navigation & Address Chrome (`DESIGN_SYSTEM.md` §3.1)
    private let toolbarView = NSView()
    private let sidebarBtn = NSButton()
    private let backBtn = NSButton()
    private let forwardBtn = NSButton()
    private let upBtn = NSButton()
    private let refreshBtn = NSButton()

    private let breadcrumbBox = NSView()
    private let breadcrumbStack = NSStackView()
    private let addressField = NSTextField()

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

    // Right Preview Pane (`MED-01`)
    private let previewContainer = NSView()
    private let previewIcon = NSImageView()
    private let previewTitle = NSTextField(labelWithString: "")
    private let previewMeta = NSTextField(wrappingLabelWithString: "")
    private let previewSnippetScroll = NSScrollView()
    private let previewSnippetText = NSTextView()

    // Bottom 28px Status Bar (`DESIGN_SYSTEM.md` §3.1)
    private let statusBar = NSView()
    private let statusLeftLabel = NSTextField(labelWithString: "")
    private let transferPill = NSButton()
    private let statusFreeLabel = NSTextField(labelWithString: "")
    private let densityBtn = NSButton()

    // Floating Command Palette (`Cmd+K`, `SRCH-01`)
    private let paletteOverlay = NSVisualEffectView()
    private let paletteInput = NSTextField()
    private let paletteBadge = NSTextField(labelWithString: "")
    private let paletteResultsStack = NSStackView()
    private var lastPaletteOpen = false

    // Floating Transfer Queue Drawer
    private let transferDrawer = NSVisualEffectView()
    private let transferDrawerStack = NSStackView()

    // Bottom-center Non-Blocking Toast Capsule
    private let toastCapsule = NSView()
    private let toastLabel = NSTextField(labelWithString: "")

    private var keyMonitor: Any?

    init(bridge: EngineBridge) {
        self.bridge = bridge
        self.leftPaneVC = PaneViewController(paneId: "left", bridge: bridge)
        self.rightPaneVC = PaneViewController(paneId: "right", bridge: bridge)

        let window = NSWindow(
            contentRect: NSRect(x: 0, y: 0, width: 1320, height: 820),
            styleMask: [.titled, .closable, .miniaturizable, .resizable, .fullSizeContentView],
            backing: .buffered,
            defer: false
        )
        window.title = "FolioTrail"
        window.titleVisibility = .hidden
        window.titlebarAppearsTransparent = true
        window.minSize = NSSize(width: 920, height: 580)
        window.center()

        super.init(window: window)

        setupUI()
        setupKeyMonitor()

        bridge.onUpdate = { [weak self] vm, tokens in
            self?.render(vm: vm, tokens: tokens)
        }
        bridge.refreshSnapshot()
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { nil }

    deinit {
        if let monitor = keyMonitor {
            NSEvent.removeMonitor(monitor)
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
            // Leave 78px on left for macOS Close/Minimize/Zoom traffic-light buttons.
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

        configureToolbarIcon(sidebarBtn, symbol: "sidebar.left", tooltip: "Toggle Sidebar (⌘B)", action: #selector(actToggleSidebar))
        configureToolbarIcon(backBtn, symbol: "chevron.backward", tooltip: "Back (⌘[)", action: #selector(actGoBack))
        configureToolbarIcon(forwardBtn, symbol: "chevron.forward", tooltip: "Forward (⌘])", action: #selector(actGoForward))
        configureToolbarIcon(upBtn, symbol: "arrow.up", tooltip: "Up to Parent (⌘↑)", action: #selector(actGoUp))
        configureToolbarIcon(refreshBtn, symbol: "arrow.clockwise", tooltip: "Refresh / Stop (⌘R)", action: #selector(actRefreshOrStop))

        configureToolbarIcon(viewModeBtn, symbol: "square.grid.2x2", tooltip: "Cycle View Mode", action: #selector(actCycleViewMode))
        configureToolbarIcon(splitBtn, symbol: "rectangle.split.2x1", tooltip: "Toggle Split Pane (⌘\\)", action: #selector(actToggleDualPane))
        configureToolbarIcon(previewBtn, symbol: "sidebar.right", tooltip: "Toggle Preview Pane (Space)", action: #selector(actTogglePreview))
        configureToolbarIcon(themeBtn, symbol: "sun.max", tooltip: "Toggle Dark / Light Theme", action: #selector(actToggleTheme))

        // Breadcrumb bar + editable address bar (`NAV-03`)
        breadcrumbBox.wantsLayer = true
        breadcrumbBox.layer?.cornerRadius = 6
        breadcrumbBox.layer?.borderWidth = 1
        breadcrumbBox.translatesAutoresizingMaskIntoConstraints = false

        let clickGesture = NSClickGestureRecognizer(target: self, action: #selector(actBeginAddressEdit))
        breadcrumbBox.addGestureRecognizer(clickGesture)

        breadcrumbStack.orientation = .horizontal
        breadcrumbStack.alignment = .centerY
        breadcrumbStack.spacing = 2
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

        filterField.placeholderString = "Filter (⌘F)"
        filterField.font = NSFont.systemFont(ofSize: 12)
        filterField.delegate = self
        filterField.sendsSearchStringImmediately = true
        filterField.translatesAutoresizingMaskIntoConstraints = false

        for sub in [
            sidebarBtn, backBtn, forwardBtn, upBtn, refreshBtn,
            breadcrumbBox, filterField,
            viewModeBtn, splitBtn, previewBtn, themeBtn,
        ] {
            toolbarView.addSubview(sub)
        }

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
            breadcrumbBox.trailingAnchor.constraint(equalTo: filterField.leadingAnchor, constant: -8),
            breadcrumbBox.centerYAnchor.constraint(equalTo: toolbarView.centerYAnchor),
            breadcrumbBox.heightAnchor.constraint(equalToConstant: 28),

            filterField.trailingAnchor.constraint(equalTo: viewModeBtn.leadingAnchor, constant: -8),
            filterField.centerYAnchor.constraint(equalTo: toolbarView.centerYAnchor),
            filterField.widthAnchor.constraint(equalToConstant: 176),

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

        setupPreviewPane()

        panesSplit.addArrangedSubview(leftPaneVC.view)
        panesSplit.addArrangedSubview(rightPaneVC.view)
        rightPaneVC.view.isHidden = true

        mainSplit.addArrangedSubview(sidebarVC.view)
        mainSplit.addArrangedSubview(panesSplit)
        mainSplit.addArrangedSubview(previewContainer)

        sidebarVC.view.widthAnchor.constraint(greaterThanOrEqualToConstant: 160).isActive = true
        sidebarVC.view.widthAnchor.constraint(lessThanOrEqualToConstant: 360).isActive = true
        previewContainer.widthAnchor.constraint(greaterThanOrEqualToConstant: 240).isActive = true
        previewContainer.widthAnchor.constraint(lessThanOrEqualToConstant: 420).isActive = true
        previewContainer.isHidden = true

        rootView.addSubview(mainSplit)
        DispatchQueue.main.async { [weak self] in
            self?.mainSplit.setPosition(220, ofDividerAt: 0)
        }
    }

    private func setupPreviewPane() {
        previewContainer.wantsLayer = true
        previewContainer.translatesAutoresizingMaskIntoConstraints = false

        previewIcon.translatesAutoresizingMaskIntoConstraints = false
        previewTitle.font = NSFont.systemFont(ofSize: 14, weight: .semibold)
        previewTitle.lineBreakMode = .byTruncatingMiddle
        previewTitle.translatesAutoresizingMaskIntoConstraints = false

        previewMeta.font = NSFont.monospacedDigitSystemFont(ofSize: 12, weight: .regular)
        previewMeta.translatesAutoresizingMaskIntoConstraints = false

        previewSnippetScroll.hasVerticalScroller = true
        previewSnippetScroll.autohidesScrollers = true
        previewSnippetScroll.borderType = .noBorder
        previewSnippetScroll.wantsLayer = true
        previewSnippetScroll.layer?.cornerRadius = 6
        previewSnippetScroll.translatesAutoresizingMaskIntoConstraints = false

        previewSnippetText.isEditable = false
        previewSnippetText.isSelectable = true
        previewSnippetText.font = NSFont.monospacedSystemFont(ofSize: 11.5, weight: .regular)
        previewSnippetText.textContainerInset = NSSize(width: 8, height: 8)
        previewSnippetText.drawsBackground = false
        previewSnippetScroll.documentView = previewSnippetText

        for sub in [previewIcon, previewTitle, previewMeta, previewSnippetScroll] {
            previewContainer.addSubview(sub)
        }

        NSLayoutConstraint.activate([
            previewIcon.topAnchor.constraint(equalTo: previewContainer.topAnchor, constant: 24),
            previewIcon.centerXAnchor.constraint(equalTo: previewContainer.centerXAnchor),
            previewIcon.widthAnchor.constraint(equalToConstant: 64),
            previewIcon.heightAnchor.constraint(equalToConstant: 64),

            previewTitle.topAnchor.constraint(equalTo: previewIcon.bottomAnchor, constant: 12),
            previewTitle.leadingAnchor.constraint(equalTo: previewContainer.leadingAnchor, constant: 16),
            previewTitle.trailingAnchor.constraint(equalTo: previewContainer.trailingAnchor, constant: -16),

            previewMeta.topAnchor.constraint(equalTo: previewTitle.bottomAnchor, constant: 8),
            previewMeta.leadingAnchor.constraint(equalTo: previewContainer.leadingAnchor, constant: 16),
            previewMeta.trailingAnchor.constraint(equalTo: previewContainer.trailingAnchor, constant: -16),

            previewSnippetScroll.topAnchor.constraint(equalTo: previewMeta.bottomAnchor, constant: 12),
            previewSnippetScroll.leadingAnchor.constraint(equalTo: previewContainer.leadingAnchor, constant: 14),
            previewSnippetScroll.trailingAnchor.constraint(equalTo: previewContainer.trailingAnchor, constant: -14),
            previewSnippetScroll.bottomAnchor.constraint(equalTo: previewContainer.bottomAnchor, constant: -14),
        ])
    }

    private func setupStatusBar() {
        statusBar.wantsLayer = true
        statusBar.translatesAutoresizingMaskIntoConstraints = false

        statusLeftLabel.font = NSFont.monospacedDigitSystemFont(ofSize: 11.5, weight: .regular)
        statusLeftLabel.translatesAutoresizingMaskIntoConstraints = false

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

        densityBtn.isBordered = false
        densityBtn.font = NSFont.systemFont(ofSize: 11.5, weight: .medium)
        densityBtn.target = self
        densityBtn.action = #selector(actCycleDensity)
        densityBtn.translatesAutoresizingMaskIntoConstraints = false

        for sub in [statusLeftLabel, transferPill, statusFreeLabel, densityBtn] {
            statusBar.addSubview(sub)
        }

        NSLayoutConstraint.activate([
            statusLeftLabel.leadingAnchor.constraint(equalTo: statusBar.leadingAnchor, constant: 12),
            statusLeftLabel.centerYAnchor.constraint(equalTo: statusBar.centerYAnchor),

            transferPill.leadingAnchor.constraint(equalTo: statusLeftLabel.trailingAnchor, constant: 14),
            transferPill.centerYAnchor.constraint(equalTo: statusBar.centerYAnchor),
            transferPill.heightAnchor.constraint(equalToConstant: 20),

            densityBtn.trailingAnchor.constraint(equalTo: statusBar.trailingAnchor, constant: -12),
            densityBtn.centerYAnchor.constraint(equalTo: statusBar.centerYAnchor),

            statusFreeLabel.trailingAnchor.constraint(equalTo: densityBtn.leadingAnchor, constant: -16),
            statusFreeLabel.centerYAnchor.constraint(equalTo: statusBar.centerYAnchor),
        ])
        rootView.addSubview(statusBar)
    }

    private func setupOverlays() {
        // 1. Floating `Cmd+K` Command Palette (`SRCH-01`)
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
        paletteInput.placeholderString = "Instant search files across volumes (⌘K)..."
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

        // 2. Transfer Queue Drawer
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

        // 3. Bottom-center Toast Capsule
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
            paletteOverlay.widthAnchor.constraint(equalToConstant: 620),
            paletteOverlay.heightAnchor.constraint(lessThanOrEqualToConstant: 420),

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

        window?.appearance = NSAppearance(named: vm.dark_mode ? .darkAqua : .aqua)
        rootView.layer?.backgroundColor = tokens.surface_backdrop.nsColor.cgColor
        toolbarView.layer?.backgroundColor = tokens.surface_backdrop.nsColor.cgColor
        statusBar.layer?.backgroundColor = tokens.surface_backdrop.nsColor.cgColor

        let activePane = vm.activePaneDTO
        renderTitlebarTabs(pane: activePane, tokens: tokens)
        renderToolbar(vm: vm, activePane: activePane, tokens: tokens)

        // Sidebar
        sidebarVC.view.isHidden = !vm.sidebar_visible
        sidebarVC.update(entries: vm.sidebar_entries, activePath: activePane.path, tokens: tokens)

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

        // Right Preview Pane
        renderPreviewPane(vm: vm, activePane: activePane, tokens: tokens)

        // Bottom Status Bar
        renderStatusBar(vm: vm, activePane: activePane, tokens: tokens)

        // Floating Overlays
        renderCommandPalette(palette: vm.command_palette, tokens: tokens)
        renderTransferDrawer(vm: vm, tokens: tokens)
        renderToast(toast: vm.toast, tokens: tokens)
    }

    private func renderTitlebarTabs(pane: PaneDTO, tokens: ThemeTokensDTO) {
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

            let titleBtn = NSButton(title: tab.title, target: self, action: #selector(actSelectTitlebarTab(_:)))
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
                titleBtn.widthAnchor.constraint(lessThanOrEqualToConstant: 150),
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
        newBtn.toolTip = "New Tab (⌘T)"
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

        let vmSymbol = (vm.view_mode == "details") ? "square.grid.2x2" : "list.bullet"
        viewModeBtn.image = NSImage(systemSymbolName: vmSymbol, accessibilityDescription: "View Mode")?
            .withSymbolConfiguration(NSImage.SymbolConfiguration(pointSize: 13.5, weight: .medium))
        viewModeBtn.contentTintColor = activeTint

        splitBtn.contentTintColor = (vm.right != nil) ? tokens.accent_primary.nsColor : activeTint
        previewBtn.contentTintColor = vm.preview_pane_open ? tokens.accent_primary.nsColor : activeTint

        let themeSym = vm.dark_mode ? "sun.max" : "moon"
        themeBtn.image = NSImage(systemSymbolName: themeSym, accessibilityDescription: "Theme")?
            .withSymbolConfiguration(NSImage.SymbolConfiguration(pointSize: 13.5, weight: .medium))
        themeBtn.contentTintColor = activeTint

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
            for v in breadcrumbStack.arrangedSubviews {
                breadcrumbStack.removeArrangedSubview(v)
                v.removeFromSuperview()
            }
            for (idx, crumb) in activePane.breadcrumbs.enumerated() {
                if idx > 0 {
                    let sep = NSTextField(labelWithString: "›")
                    sep.font = NSFont.systemFont(ofSize: 12)
                    sep.textColor = tokens.text_muted.nsColor
                    breadcrumbStack.addArrangedSubview(sep)
                }
                let btn = BreadcrumbButton(title: crumb.label, path: crumb.path, tokens: tokens) { [weak self] targetPath in
                    guard let self, let curVM = self.latestVM else { return }
                    self.bridge.dispatch(["type": "Navigate", "pane": curVM.active_pane, "path": targetPath])
                }
                breadcrumbStack.addArrangedSubview(btn)
            }
        }

        if filterField.stringValue != activePane.filter_query && window?.firstResponder !== filterField.currentEditor() {
            filterField.stringValue = activePane.filter_query
        }
    }

    private func renderPreviewPane(vm: ViewModelDTO, activePane: PaneDTO, tokens: ThemeTokensDTO) {
        previewContainer.isHidden = !vm.preview_pane_open
        guard vm.preview_pane_open else { return }

        previewContainer.layer?.backgroundColor = tokens.surface_backdrop.nsColor.cgColor
        previewTitle.textColor = tokens.text_primary.nsColor
        previewMeta.textColor = tokens.text_secondary.nsColor
        previewSnippetScroll.layer?.backgroundColor = tokens.surface_canvas.nsColor.cgColor
        previewSnippetText.textColor = tokens.text_primary.nsColor

        if let focused = activePane.rows.first(where: { $0.focused || $0.selected }) {
            let sym = FolioFormatters.sfSymbol(for: focused, tokens: tokens)
            previewIcon.image = NSImage(systemSymbolName: sym.name, accessibilityDescription: focused.name)?
                .withSymbolConfiguration(NSImage.SymbolConfiguration(pointSize: 48, weight: .regular))
            previewIcon.contentTintColor = sym.color
            previewTitle.stringValue = focused.name

            let sizeText: String
            if focused.is_dir {
                sizeText = focused.computed_folder_size.map(FolioFormatters.formatBytes) ?? "Calculating..."
            } else {
                sizeText = FolioFormatters.formatBytes(focused.size)
            }
            previewMeta.stringValue = """
            Type: \(FolioFormatters.typeDescription(for: focused))
            Size: \(sizeText)
            Modified: \(FolioFormatters.formatTimestamp(ns: focused.modified_ns))
            """

            if let snip = vm.preview_snippet {
                previewSnippetScroll.isHidden = false
                previewSnippetText.string = snip.text
            } else {
                previewSnippetScroll.isHidden = true
            }
        } else {
            previewIcon.image = NSImage(systemSymbolName: "folder", accessibilityDescription: nil)
            previewIcon.contentTintColor = tokens.text_muted.nsColor
            previewTitle.stringValue = "No selection"
            previewMeta.stringValue = "Select a file or press Space for zero-latency preview."
            previewSnippetScroll.isHidden = true
        }
    }

    private func renderStatusBar(vm: ViewModelDTO, activePane: PaneDTO, tokens: ThemeTokensDTO) {
        statusLeftLabel.textColor = tokens.text_secondary.nsColor
        statusFreeLabel.textColor = tokens.text_secondary.nsColor
        densityBtn.contentTintColor = tokens.text_secondary.nsColor

        var leftText = "\(activePane.visible_items) items"
        if activePane.selected_count > 0 {
            leftText += "  •  \(activePane.selected_count) selected (\(FolioFormatters.formatBytes(activePane.selected_bytes)))"
        }
        statusLeftLabel.stringValue = leftText

        if let free = activePane.volume_free_bytes {
            statusFreeLabel.stringValue = "\(FolioFormatters.formatBytes(free)) free"
        } else {
            statusFreeLabel.stringValue = ""
        }

        densityBtn.title = "Density: \(vm.density)"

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
        guard let palette else {
            paletteOverlay.isHidden = true
            lastPaletteOpen = false
            return
        }
        paletteOverlay.isHidden = false
        paletteOverlay.layer?.borderColor = tokens.border_strong.nsColor.cgColor
        paletteInput.textColor = tokens.text_primary.nsColor
        paletteBadge.stringValue = palette.backend_label
        paletteBadge.textColor = tokens.accent_primary.nsColor

        if !lastPaletteOpen {
            lastPaletteOpen = true
            paletteInput.stringValue = palette.query
            window?.makeFirstResponder(paletteInput)
        }

        for v in paletteResultsStack.arrangedSubviews {
            paletteResultsStack.removeArrangedSubview(v)
            v.removeFromSuperview()
        }

        if palette.results.isEmpty {
            let msg = palette.loading ? "Searching..." : (palette.query.isEmpty ? "Type a filename to search instantly..." : "No matches found")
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
        toastLabel.stringValue = toast.text
    }

    // MARK: - Keyboard Shortcuts (100% Muscle-Memory Parity)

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

        // Command Palette active interception
        if vm.command_palette != nil {
            if event.keyCode == 53 { // Esc
                bridge.dispatch(["type": "DismissCommandPalette"])
                return true
            }
            if event.keyCode == 125 { // Down
                bridge.dispatch(["type": "MovePaletteSelection", "delta": 1])
                return true
            }
            if event.keyCode == 126 { // Up
                bridge.dispatch(["type": "MovePaletteSelection", "delta": -1])
                return true
            }
            if event.keyCode == 36 { // Return
                bridge.dispatch(["type": "CommitPaletteSelection"])
                return true
            }
            return false
        }

        // Global Cmd shortcuts
        if mods == .command {
            switch chars {
            case "k":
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
            case "z":
                bridge.dispatch(["type": "RequestUndo"])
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

        if mods == [.command, .shift] {
            switch chars {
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

        // File-list navigation & muscle-memory keys
        if mods == .command {
            switch chars {
            case "a":
                bridge.dispatch(["type": "SelectAll", "pane": pane])
                return true
            case "c":
                bridge.dispatch(["type": "CopySelection", "pane": pane])
                return true
            case "x":
                bridge.dispatch(["type": "CutSelection", "pane": pane])
                return true
            case "v":
                bridge.dispatch(["type": "PasteIntoPane", "pane": pane])
                return true
            default:
                break
            }
        }

        switch event.keyCode {
        case 49: // Space -> Zero-latency preview toggle (`MED-01`)
            bridge.dispatch(["type": "ToggleQuickPreview"])
            return true
        case 120: // F2 -> Stem-only inline rename (`OPS-02`)
            bridge.dispatch(["type": "StartInlineRename", "pane": pane])
            return true
        case 36: // Return -> Open focused item
            bridge.dispatch(["type": "ActivateFocusedRow", "pane": pane])
            return true
        case 53: // Esc -> Cancel cut dimming / dismiss toast
            bridge.dispatch(["type": "ClearCutClipboard"])
            bridge.dispatch(["type": "DismissToast"])
            return true
        case 125: // Down arrow
            bridge.dispatch(["type": "MoveFocus", "pane": pane, "delta": 1, "extend_selection": mods.contains(.shift)])
            return true
        case 126: // Up arrow
            bridge.dispatch(["type": "MoveFocus", "pane": pane, "delta": -1, "extend_selection": mods.contains(.shift)])
            return true
        default:
            return false
        }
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
            bridge.dispatch(["type": "UpdatePaletteQuery", "query": paletteInput.stringValue])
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
                bridge.dispatch(["type": "CommitPaletteSelection"])
                return true
            }
            if commandSelector == #selector(NSResponder.cancelOperation(_:)) {
                bridge.dispatch(["type": "DismissCommandPalette"])
                return true
            }
        }
        return false
    }

    // MARK: - Menu / Button Actions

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
    @objc func actCycleDensity() { bridge.dispatch(["type": "CycleDensity"]) }
    @objc func actToggleTransferDrawer() { bridge.dispatch(["type": "ToggleTransferDrawer"]) }
    @objc func actOpenCommandPalette() { bridge.dispatch(["type": "OpenCommandPalette"]) }
    @objc func actNewFolder() { if let p = latestVM?.active_pane { bridge.dispatch(["type": "CreateNewFolder", "pane": p]) } }
    @objc func actUndo() { bridge.dispatch(["type": "RequestUndo"]) }
    @objc func actRedo() { bridge.dispatch(["type": "RequestRedo"]) }
    @objc func actReopenClosedTab() { bridge.dispatch(["type": "ReopenClosedTab"]) }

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

@MainActor
private final class BreadcrumbButton: NSButton {
    private let targetPath: String
    private let onNavigate: (String) -> Void

    init(title: String, path: String, tokens: ThemeTokensDTO, onNavigate: @escaping (String) -> Void) {
        self.targetPath = path
        self.onNavigate = onNavigate
        super.init(frame: .zero)
        self.title = title
        self.isBordered = false
        self.font = NSFont.systemFont(ofSize: 12, weight: .regular)
        self.contentTintColor = tokens.text_primary.nsColor
        self.target = self
        self.action = #selector(clicked)
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { nil }

    @objc private func clicked() {
        onNavigate(targetPath)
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

        addSubview(nameLbl)
        addSubview(parentLbl)

        NSLayoutConstraint.activate([
            heightAnchor.constraint(equalToConstant: 40),
            nameLbl.leadingAnchor.constraint(equalTo: leadingAnchor, constant: 10),
            nameLbl.trailingAnchor.constraint(equalTo: trailingAnchor, constant: -10),
            nameLbl.topAnchor.constraint(equalTo: topAnchor, constant: 4),

            parentLbl.leadingAnchor.constraint(equalTo: leadingAnchor, constant: 10),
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
