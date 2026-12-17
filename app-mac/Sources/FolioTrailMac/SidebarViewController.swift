import AppKit

/// Vibrant macOS sidebar (`NSVisualEffectView.Material.sidebar`) driven exclusively by Rust `ui-tokens`.
/// Supports left-click navigate, middle-click / ⌘-click open in new tab, right-click context menu
/// (Open in New Tab, Terminal, Unpin, Safe Eject), and native Drag & Drop onto any folder/volume!
@MainActor
final class SidebarViewController: NSViewController {
    private let effectView = NSVisualEffectView()
    private let scrollView = NSScrollView()
    private let stackView = NSStackView()

    private var entries: [SidebarDTO] = []
    private var activePath: String = ""
    private var tokens: ThemeTokensDTO?

    var onSelectPath: ((String) -> Void)?
    var onOpenInNewTab: ((String) -> Void)?
    var onOpenTerminal: ((String) -> Void)?
    var onUnpinPath: ((String) -> Void)?
    var onEjectVolume: ((String) -> Void)?
    var onDropFiles: ((String, [String], Bool) -> Void)?

    override func loadView() {
        effectView.material = .sidebar
        effectView.blendingMode = .behindWindow
        effectView.state = .followsWindowActiveState
        self.view = effectView

        scrollView.drawsBackground = false
        scrollView.hasVerticalScroller = true
        scrollView.autohidesScrollers = true
        scrollView.translatesAutoresizingMaskIntoConstraints = false

        stackView.orientation = .vertical
        stackView.alignment = .leading
        stackView.spacing = 2
        stackView.edgeInsets = NSEdgeInsets(top: 8, left: 8, bottom: 12, right: 8)
        stackView.translatesAutoresizingMaskIntoConstraints = false

        let clipDoc = FlippedContainerView()
        clipDoc.translatesAutoresizingMaskIntoConstraints = false
        clipDoc.addSubview(stackView)

        scrollView.documentView = clipDoc
        effectView.addSubview(scrollView)

        NSLayoutConstraint.activate([
            scrollView.leadingAnchor.constraint(equalTo: effectView.leadingAnchor),
            scrollView.trailingAnchor.constraint(equalTo: effectView.trailingAnchor),
            scrollView.topAnchor.constraint(equalTo: effectView.topAnchor),
            scrollView.bottomAnchor.constraint(equalTo: effectView.bottomAnchor),

            stackView.leadingAnchor.constraint(equalTo: clipDoc.leadingAnchor),
            stackView.trailingAnchor.constraint(equalTo: clipDoc.trailingAnchor),
            stackView.topAnchor.constraint(equalTo: clipDoc.topAnchor),
            stackView.bottomAnchor.constraint(lessThanOrEqualTo: clipDoc.bottomAnchor),
            clipDoc.widthAnchor.constraint(equalTo: scrollView.contentView.widthAnchor),
        ])
    }

    func update(entries: [SidebarDTO], activePath: String, tokens: ThemeTokensDTO) {
        self.entries = entries
        self.activePath = activePath
        self.tokens = tokens
        rebuild()
    }

    private func rebuild() {
        guard let tokens else { return }
        for view in stackView.arrangedSubviews {
            stackView.removeArrangedSubview(view)
            view.removeFromSuperview()
        }

        let sections: [(key: String, title: String)] = [
            ("pinned", L10n.t("个人收藏", "FAVORITES")),
            ("drives", L10n.t("卷宗与磁盘", "VOLUMES & DRIVES")),
            ("network", L10n.t("云盘与位置", "CLOUD & LOCATIONS")),
        ]

        for sec in sections {
            let group = entries.filter { $0.section == sec.key }
            if group.isEmpty { continue }

            let header = NSTextField(labelWithString: sec.title)
            header.font = NSFont.systemFont(ofSize: 10.5, weight: .semibold)
            header.textColor = tokens.text_muted.nsColor
            header.translatesAutoresizingMaskIntoConstraints = false
            let headerWrap = NSView()
            headerWrap.translatesAutoresizingMaskIntoConstraints = false
            headerWrap.addSubview(header)
            NSLayoutConstraint.activate([
                header.leadingAnchor.constraint(equalTo: headerWrap.leadingAnchor, constant: 8),
                header.topAnchor.constraint(equalTo: headerWrap.topAnchor, constant: 8),
                header.bottomAnchor.constraint(equalTo: headerWrap.bottomAnchor, constant: -3),
            ])
            stackView.addArrangedSubview(headerWrap)
            headerWrap.widthAnchor.constraint(equalTo: stackView.widthAnchor, constant: -16).isActive = true

            for item in group {
                let row = SidebarItemButton(
                    item: item,
                    selected: item.path.caseInsensitiveCompare(activePath) == .orderedSame,
                    tokens: tokens,
                    onClick: { [weak self] path, newTab in
                        if newTab {
                            self?.onOpenInNewTab?(path)
                        } else {
                            self?.onSelectPath?(path)
                        }
                    },
                    onOpenTerminal: { [weak self] path in self?.onOpenTerminal?(path) },
                    onUnpin: { [weak self] path in self?.onUnpinPath?(path) },
                    onEject: { [weak self] path in self?.onEjectVolume?(path) },
                    onDrop: { [weak self] target, urls, copy in self?.onDropFiles?(target, urls, copy) }
                )
                stackView.addArrangedSubview(row)
                row.widthAnchor.constraint(equalTo: stackView.widthAnchor, constant: -16).isActive = true
            }
        }
    }
}

private final class FlippedContainerView: NSView {
    override var isFlipped: Bool { true }
}

@MainActor
private final class SidebarItemButton: NSView {
    private let item: SidebarDTO
    private let onClick: (String, Bool) -> Void
    private let onOpenTerminal: (String) -> Void
    private let onUnpin: (String) -> Void
    private let onEject: (String) -> Void
    private let onDrop: (String, [String], Bool) -> Void
    private var hovered = false
    private var dropTargeted = false
    private let selected: Bool
    private let tokens: ThemeTokensDTO
    private var tracking: NSTrackingArea?

    init(
        item: SidebarDTO,
        selected: Bool,
        tokens: ThemeTokensDTO,
        onClick: @escaping (String, Bool) -> Void,
        onOpenTerminal: @escaping (String) -> Void,
        onUnpin: @escaping (String) -> Void,
        onEject: @escaping (String) -> Void,
        onDrop: @escaping (String, [String], Bool) -> Void
    ) {
        self.item = item
        self.selected = selected
        self.tokens = tokens
        self.onClick = onClick
        self.onOpenTerminal = onOpenTerminal
        self.onUnpin = onUnpin
        self.onEject = onEject
        self.onDrop = onDrop
        super.init(frame: .zero)

        wantsLayer = true
        layer?.cornerRadius = tokens.radius_sm
        translatesAutoresizingMaskIntoConstraints = false
        alphaValue = item.online ? 1.0 : 0.48

        if !item.path.hasPrefix("virtual://") {
            registerForDraggedTypes([.fileURL])
        }

        let iconView = NSImageView()
        let symName = FolioFormatters.sidebarSymbol(for: item.icon)
        if let img = NSImage(systemSymbolName: symName, accessibilityDescription: item.label) {
            let cfg = NSImage.SymbolConfiguration(pointSize: 13.5, weight: .regular)
            iconView.image = img.withSymbolConfiguration(cfg)
            iconView.contentTintColor = selected ? tokens.accent_primary.nsColor : tokens.text_secondary.nsColor
        }
        iconView.translatesAutoresizingMaskIntoConstraints = false

        let displayLabel = L10n.sidebarLabel(item.label)
        let label = NSTextField(labelWithString: displayLabel)
        label.font = NSFont.systemFont(ofSize: 12.5, weight: selected ? .medium : .regular)
        label.textColor = tokens.text_primary.nsColor
        label.lineBreakMode = .byTruncatingTail
        label.translatesAutoresizingMaskIntoConstraints = false

        addSubview(iconView)
        addSubview(label)

        var height: CGFloat = 28
        if let ratio = item.usage_ratio {
            height = 36
            let clamped = CGFloat(min(max(ratio, 0.0), 1.0))
            let track = NSView()
            track.wantsLayer = true
            track.layer?.backgroundColor = tokens.border_subtle.nsColor.cgColor
            track.layer?.cornerRadius = 1.5
            track.translatesAutoresizingMaskIntoConstraints = false

            let fill = NSView()
            fill.wantsLayer = true
            let fillColor: NSColor
            if ratio >= 0.95 {
                fillColor = tokens.status_danger.nsColor
            } else if ratio >= 0.85 {
                fillColor = tokens.status_warning.nsColor
            } else {
                fillColor = tokens.accent_primary.nsColor
            }
            fill.layer?.backgroundColor = fillColor.cgColor
            fill.layer?.cornerRadius = 1.5
            fill.translatesAutoresizingMaskIntoConstraints = false

            track.addSubview(fill)
            addSubview(track)

            NSLayoutConstraint.activate([
                iconView.leadingAnchor.constraint(equalTo: leadingAnchor, constant: 8),
                iconView.topAnchor.constraint(equalTo: topAnchor, constant: 6),
                iconView.widthAnchor.constraint(equalToConstant: 16),
                iconView.heightAnchor.constraint(equalToConstant: 16),

                label.leadingAnchor.constraint(equalTo: iconView.trailingAnchor, constant: 8),
                label.trailingAnchor.constraint(equalTo: trailingAnchor, constant: -8),
                label.centerYAnchor.constraint(equalTo: iconView.centerYAnchor),

                track.leadingAnchor.constraint(equalTo: leadingAnchor, constant: 32),
                track.trailingAnchor.constraint(equalTo: trailingAnchor, constant: -10),
                track.bottomAnchor.constraint(equalTo: bottomAnchor, constant: -5),
                track.heightAnchor.constraint(equalToConstant: 3),

                fill.leadingAnchor.constraint(equalTo: track.leadingAnchor),
                fill.topAnchor.constraint(equalTo: track.topAnchor),
                fill.bottomAnchor.constraint(equalTo: track.bottomAnchor),
                fill.widthAnchor.constraint(equalTo: track.widthAnchor, multiplier: max(clamped, 0.02)),
            ])
        } else {
            NSLayoutConstraint.activate([
                iconView.leadingAnchor.constraint(equalTo: leadingAnchor, constant: 8),
                iconView.centerYAnchor.constraint(equalTo: centerYAnchor),
                iconView.widthAnchor.constraint(equalToConstant: 16),
                iconView.heightAnchor.constraint(equalToConstant: 16),

                label.leadingAnchor.constraint(equalTo: iconView.trailingAnchor, constant: 8),
                label.trailingAnchor.constraint(equalTo: trailingAnchor, constant: -8),
                label.centerYAnchor.constraint(equalTo: centerYAnchor),
            ])
        }

        heightAnchor.constraint(equalToConstant: height).isActive = true
        self.menu = buildContextMenu()
        updateBackground()
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { nil }

    private func buildContextMenu() -> NSMenu {
        let menu = NSMenu()
        let newTab = NSMenuItem(title: L10n.t("在新标签页中打开", "Open in New Tab"), action: #selector(actNewTab), keyEquivalent: "")
        newTab.target = self
        menu.addItem(newTab)

        if !item.path.hasPrefix("virtual://") {
            let term = NSMenuItem(title: L10n.t("在终端中打开", "Open in Terminal"), action: #selector(actTerminal), keyEquivalent: "")
            term.target = self
            menu.addItem(term)
        }
        if item.is_custom_pin {
            menu.addItem(.separator())
            let unpin = NSMenuItem(title: L10n.t("从边栏取消固定", "Unpin from Sidebar"), action: #selector(actUnpin), keyEquivalent: "")
            unpin.target = self
            menu.addItem(unpin)
        }
        if item.icon == "removabledrive" {
            menu.addItem(.separator())
            let eject = NSMenuItem(title: L10n.t("安全推出“\(item.label)”", "Safely Eject \"\(item.label)\""), action: #selector(actEject), keyEquivalent: "")
            eject.target = self
            menu.addItem(eject)
        }
        return menu
    }

    @objc private func actNewTab() { onClick(item.path, true) }
    @objc private func actTerminal() { onOpenTerminal(item.path) }
    @objc private func actUnpin() { onUnpin(item.path) }
    @objc private func actEject() { onEject(item.path) }

    override func updateTrackingAreas() {
        super.updateTrackingAreas()
        if let tracking { removeTrackingArea(tracking) }
        let area = NSTrackingArea(
            rect: bounds,
            options: [.mouseEnteredAndExited, .activeInKeyWindow],
            owner: self,
            userInfo: nil
        )
        addTrackingArea(area)
        tracking = area
    }

    override func mouseEntered(with event: NSEvent) {
        hovered = true
        updateBackground()
    }

    override func mouseExited(with event: NSEvent) {
        hovered = false
        updateBackground()
    }

    override func mouseDown(with event: NSEvent) {
        let openInNewTab = event.modifierFlags.contains(.command)
        onClick(item.path, openInNewTab)
    }

    override func otherMouseDown(with event: NSEvent) {
        if event.buttonNumber == 2 {
            onClick(item.path, true)
            return
        }
        super.otherMouseDown(with: event)
    }

    // MARK: - Drag & Drop Target

    override func draggingEntered(_ sender: any NSDraggingInfo) -> NSDragOperation {
        dropTargeted = true
        updateBackground()
        return NSEvent.modifierFlags.contains(.option) ? .copy : .move
    }

    override func draggingExited(_ sender: (any NSDraggingInfo)?) {
        dropTargeted = false
        updateBackground()
    }

    override func performDragOperation(_ sender: any NSDraggingInfo) -> Bool {
        dropTargeted = false
        updateBackground()
        guard let urls = sender.draggingPasteboard.readObjects(
            forClasses: [NSURL.self],
            options: [.urlReadingFileURLsOnly: true]
        ) as? [URL], !urls.isEmpty else {
            return false
        }
        let paths = urls.map(\.path).filter { $0 != item.path }
        guard !paths.isEmpty else { return false }
        let isCopy = NSEvent.modifierFlags.contains(.option)
        onDrop(item.path, paths, isCopy)
        return true
    }

    private func updateBackground() {
        if dropTargeted {
            layer?.backgroundColor = tokens.accent_primary.withAlpha(0.28).cgColor
            layer?.borderWidth = 1
            layer?.borderColor = tokens.accent_primary.nsColor.cgColor
        } else {
            layer?.borderWidth = 0
            if selected {
                layer?.backgroundColor = tokens.surface_selected.nsColor.cgColor
            } else if hovered {
                layer?.backgroundColor = tokens.surface_hover.nsColor.cgColor
            } else {
                layer?.backgroundColor = NSColor.clear.cgColor
            }
        }
    }
}
