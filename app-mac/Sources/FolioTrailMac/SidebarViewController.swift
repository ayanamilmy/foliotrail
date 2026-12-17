import AppKit

/// Vibrant macOS sidebar (`NSVisualEffectView.Material.sidebar`) driven exclusively by Rust `ui-tokens`.
@MainActor
final class SidebarViewController: NSViewController {
    private let effectView = NSVisualEffectView()
    private let scrollView = NSScrollView()
    private let stackView = NSStackView()

    private var entries: [SidebarDTO] = []
    private var activePath: String = ""
    private var tokens: ThemeTokensDTO?

    var onSelectPath: ((String) -> Void)?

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
            ("pinned", "QUICK ACCESS"),
            ("drives", "VOLUMES & DRIVES"),
            ("network", "CLOUD & NETWORK"),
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
                    tokens: tokens
                ) { [weak self] path in
                    self?.onSelectPath?(path)
                }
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
    private let path: String
    private let onClick: (String) -> Void
    private var hovered = false
    private let selected: Bool
    private let tokens: ThemeTokensDTO
    private var tracking: NSTrackingArea?

    init(item: SidebarDTO, selected: Bool, tokens: ThemeTokensDTO, onClick: @escaping (String) -> Void) {
        self.path = item.path
        self.selected = selected
        self.tokens = tokens
        self.onClick = onClick
        super.init(frame: .zero)

        wantsLayer = true
        layer?.cornerRadius = tokens.radius_sm
        translatesAutoresizingMaskIntoConstraints = false
        alphaValue = item.online ? 1.0 : 0.48

        let iconView = NSImageView()
        let symName = FolioFormatters.sidebarSymbol(for: item.icon)
        if let img = NSImage(systemSymbolName: symName, accessibilityDescription: item.label) {
            let cfg = NSImage.SymbolConfiguration(pointSize: 13.5, weight: .regular)
            iconView.image = img.withSymbolConfiguration(cfg)
            iconView.contentTintColor = selected ? tokens.accent_primary.nsColor : tokens.text_secondary.nsColor
        }
        iconView.translatesAutoresizingMaskIntoConstraints = false

        let label = NSTextField(labelWithString: item.label)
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
        updateBackground()
    }

    @available(*, unavailable)
    required init?(coder: NSCoder) { nil }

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
        onClick(path)
    }

    private func updateBackground() {
        if selected {
            layer?.backgroundColor = tokens.surface_selected.nsColor.cgColor
        } else if hovered {
            layer?.backgroundColor = tokens.surface_hover.nsColor.cgColor
        } else {
            layer?.backgroundColor = NSColor.clear.cgColor
        }
    }
}
