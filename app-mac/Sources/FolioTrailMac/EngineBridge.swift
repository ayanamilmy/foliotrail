import CFolioTrail
import Foundation

/// Main-actor safe Swift wrapper around the Rust `FtEngine` C-ABI handle with delta-revision
/// caching so arrow-key navigation and selection in 25,000+ file folders cost <0.2ms.
@MainActor
final class EngineBridge {
    private var handle: OpaquePointer?
    private let decoder = JSONDecoder()
    private var darkTokensCache: ThemeTokensDTO?
    private var lightTokensCache: ThemeTokensDTO?

    private var leftRowsRev: UInt64 = 0
    private var rightRowsRev: UInt64 = 0
    private var leftRowsCache: [RowDTO] = []
    private var rightRowsCache: [RowDTO] = []

    private var refreshScheduled = false

    var onUpdate: ((ViewModelDTO, ThemeTokensDTO) -> Void)?

    init(leftPath: String? = nil, rightPath: String? = nil) {
        let context = Unmanaged.passUnretained(self).toOpaque()
        let callback: FtInvalidateCallback = { rawCtx in
            guard let rawCtx else { return }
            let bridge = Unmanaged<EngineBridge>.fromOpaque(rawCtx).takeUnretainedValue()
            DispatchQueue.main.async {
                bridge.scheduleRefresh()
            }
        }

        self.handle = leftPath.withOptionalCString { leftPtr in
            rightPath.withOptionalCString { rightPtr in
                ft_engine_new(leftPtr, rightPtr, callback, context)
            }
        }
        self.darkTokensCache = Self.loadTokens(dark: true, decoder: decoder)
        self.lightTokensCache = Self.loadTokens(dark: false, decoder: decoder)
    }

    deinit {
        if let h = handle {
            ft_engine_free(h)
        }
    }

    func dispatch(_ payload: [String: Any]) {
        guard let handle else { return }
        guard let data = try? JSONSerialization.data(withJSONObject: payload),
              let json = String(data: data, encoding: .utf8)
        else {
            return
        }
        json.withCString { ptr in
            _ = ft_engine_dispatch_json(handle, ptr)
        }
        refreshSnapshot()
    }

    /// Coalesces rapid background invalidation bursts (e.g. 48 folder-size completions) to 1 frame.
    private func scheduleRefresh() {
        guard !refreshScheduled else { return }
        refreshScheduled = true
        DispatchQueue.main.async { [weak self] in
            guard let self else { return }
            self.refreshScheduled = false
            self.refreshSnapshot()
        }
    }

    func refreshSnapshot() {
        guard let handle else { return }
        guard let cStr = ft_engine_view_model_delta_json(handle, leftRowsRev, rightRowsRev) else {
            return
        }
        defer { ft_string_free(cStr) }
        let jsonString = String(cString: cStr)
        guard let data = jsonString.data(using: .utf8),
              let raw = try? decoder.decode(RawViewModelDTO.self, from: data)
        else {
            return
        }

        let leftPane = materializePane(raw.left, cachedRows: &leftRowsCache, cachedRev: &leftRowsRev)
        let rightPane: PaneDTO? = raw.right.map {
            materializePane($0, cachedRows: &rightRowsCache, cachedRev: &rightRowsRev)
        }

        let vm = ViewModelDTO(
            left: leftPane,
            right: rightPane,
            active_pane: raw.active_pane,
            dark_mode: raw.dark_mode,
            density: raw.density,
            row_height: raw.row_height,
            view_mode: raw.view_mode,
            sidebar_visible: raw.sidebar_visible,
            sidebar_width: raw.sidebar_width,
            sidebar_entries: raw.sidebar_entries,
            preview_pane_open: raw.preview_pane_open,
            preview_snippet: raw.preview_snippet,
            toast: raw.toast,
            focus: raw.focus,
            address_edit: raw.address_edit,
            inline_rename: raw.inline_rename,
            command_palette: raw.command_palette,
            transfer_jobs: raw.transfer_jobs,
            transfer_drawer_open: raw.transfer_drawer_open,
            can_undo: raw.can_undo,
            can_redo: raw.can_redo,
            undo_label: raw.undo_label,
            redo_label: raw.redo_label
        )
        let tokens = themeTokens(dark: vm.dark_mode)
        onUpdate?(vm, tokens)
    }

    private func materializePane(
        _ raw: RawPaneDTO,
        cachedRows: inout [RowDTO],
        cachedRev: inout UInt64
    ) -> PaneDTO {
        let rowsChanged: Bool
        if let freshRows = raw.rows {
            cachedRows = freshRows
            cachedRev = raw.rows_revision
            rowsChanged = true
        } else {
            rowsChanged = false
        }
        return PaneDTO(
            id: raw.id,
            active: raw.active,
            rows_revision: raw.rows_revision,
            rows_changed: rowsChanged,
            tabs: raw.tabs,
            path: raw.path,
            breadcrumbs: raw.breadcrumbs,
            sort_key: raw.sort_key,
            sort_asc: raw.sort_asc,
            filter_query: raw.filter_query,
            show_hidden: raw.show_hidden,
            is_archive: raw.is_archive,
            loading: raw.loading,
            error: raw.error,
            total_items: raw.total_items,
            visible_items: raw.visible_items,
            selected_count: raw.selected_count,
            selected_bytes: raw.selected_bytes,
            volume_free_bytes: raw.volume_free_bytes,
            can_go_back: raw.can_go_back,
            can_go_forward: raw.can_go_forward,
            can_go_up: raw.can_go_up,
            back_history: raw.back_history,
            forward_history: raw.forward_history,
            git: raw.git,
            selected_set: Set(raw.selected_rows),
            focused_row: raw.focused_row,
            cut_set: Set(raw.cut_rows),
            rows: cachedRows
        )
    }

    func listSubdirs(path: String) -> [SubdirDTO] {
        guard let cStr = path.withCString({ ft_list_subdirs_json($0) }) else {
            return []
        }
        defer { ft_string_free(cStr) }
        let jsonString = String(cString: cStr)
        guard let data = jsonString.data(using: .utf8) else { return [] }
        return (try? decoder.decode([SubdirDTO].self, from: data)) ?? []
    }

    func themeTokens(dark: Bool) -> ThemeTokensDTO {
        if dark, let cached = darkTokensCache { return cached }
        if !dark, let cached = lightTokensCache { return cached }
        if let loaded = Self.loadTokens(dark: dark, decoder: decoder) {
            if dark { darkTokensCache = loaded } else { lightTokensCache = loaded }
            return loaded
        }
        fatalError("Rust ui-tokens FFI failed to serialize ThemeTokens")
    }

    private static func loadTokens(dark: Bool, decoder: JSONDecoder) -> ThemeTokensDTO? {
        guard let cStr = ft_engine_theme_tokens_json(dark) else { return nil }
        defer { ft_string_free(cStr) }
        let jsonString = String(cString: cStr)
        guard let data = jsonString.data(using: .utf8) else { return nil }
        return try? decoder.decode(ThemeTokensDTO.self, from: data)
    }
}

private extension Optional where Wrapped == String {
    func withOptionalCString<R>(_ body: (UnsafePointer<CChar>?) -> R) -> R {
        switch self {
        case .some(let value):
            return value.withCString { body($0) }
        case .none:
            return body(nil)
        }
    }
}
