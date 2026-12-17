import AppKit
import Foundation

struct RgbaDTO: Decodable {
    let r: CGFloat
    let g: CGFloat
    let b: CGFloat
    let a: CGFloat

    var nsColor: NSColor {
        NSColor(srgbRed: r, green: g, blue: b, alpha: a)
    }

    func withAlpha(_ alpha: CGFloat) -> NSColor {
        NSColor(srgbRed: r, green: g, blue: b, alpha: alpha)
    }
}

struct ThemeTokensDTO: Decodable {
    let dark: Bool
    let surface_backdrop: RgbaDTO
    let surface_canvas: RgbaDTO
    let surface_input: RgbaDTO
    let surface_elevated: RgbaDTO
    let surface_hover: RgbaDTO
    let surface_selected: RgbaDTO
    let surface_selected_unfocused: RgbaDTO
    let border_subtle: RgbaDTO
    let border_strong: RgbaDTO
    let text_primary: RgbaDTO
    let text_secondary: RgbaDTO
    let text_muted: RgbaDTO
    let accent_primary: RgbaDTO
    let status_success: RgbaDTO
    let status_warning: RgbaDTO
    let status_danger: RgbaDTO
    let icon_folder: RgbaDTO
    let icon_code: RgbaDTO
    let icon_media: RgbaDTO
    let icon_archive: RgbaDTO
    let icon_pdf: RgbaDTO
    let spacing_4: CGFloat
    let spacing_8: CGFloat
    let spacing_12: CGFloat
    let radius_sm: CGFloat
    let radius_md: CGFloat
    let titlebar_height: CGFloat
    let toolbar_height: CGFloat
    let status_bar_height: CGFloat
    let sidebar_default_width: CGFloat
}

struct GitPaneDTO: Decodable {
    let branch: String
    let ahead: UInt32
    let behind: UInt32
    let dirty_count: Int
    let repo_root: String
}

struct RawViewModelDTO: Decodable {
    let left: RawPaneDTO
    let right: RawPaneDTO?
    let active_pane: String
    let dark_mode: Bool
    let density: String
    let row_height: CGFloat
    let view_mode: String
    let sidebar_visible: Bool
    let sidebar_width: CGFloat
    let sidebar_entries: [SidebarDTO]
    let preview_pane_open: Bool
    let preview_snippet: PreviewSnippetDTO?
    let toast: ToastDTO?
    let focus: String
    let address_edit: String?
    let inline_rename: InlineRenameDTO?
    let command_palette: CommandPaletteDTO?
    let transfer_jobs: [TransferJobDTO]
    let transfer_drawer_open: Bool
    let can_undo: Bool
    let can_redo: Bool
    let undo_label: String?
    let redo_label: String?
}

struct RawPaneDTO: Decodable {
    let id: String
    let active: Bool
    let rows_revision: UInt64
    let tabs: [TabChipDTO]
    let path: String
    let breadcrumbs: [BreadcrumbDTO]
    let sort_key: String
    let sort_asc: Bool
    let filter_query: String
    let show_hidden: Bool
    let is_archive: Bool
    let loading: Bool
    let error: String?
    let total_items: Int
    let visible_items: Int
    let selected_count: Int
    let selected_bytes: UInt64
    let volume_free_bytes: UInt64?
    let can_go_back: Bool
    let can_go_forward: Bool
    let can_go_up: Bool
    let back_history: [String]
    let forward_history: [String]
    let git: GitPaneDTO?
    let selected_rows: [Int]
    let focused_row: Int?
    let cut_rows: [Int]
    let rows: [RowDTO]?
}

struct ViewModelDTO {
    let left: PaneDTO
    let right: PaneDTO?
    let active_pane: String
    let dark_mode: Bool
    let density: String
    let row_height: CGFloat
    let view_mode: String
    let sidebar_visible: Bool
    let sidebar_width: CGFloat
    let sidebar_entries: [SidebarDTO]
    let preview_pane_open: Bool
    let preview_snippet: PreviewSnippetDTO?
    let toast: ToastDTO?
    let focus: String
    let address_edit: String?
    let inline_rename: InlineRenameDTO?
    let command_palette: CommandPaletteDTO?
    let transfer_jobs: [TransferJobDTO]
    let transfer_drawer_open: Bool
    let can_undo: Bool
    let can_redo: Bool
    let undo_label: String?
    let redo_label: String?

    var activePaneDTO: PaneDTO {
        if active_pane == "right", let r = right {
            return r
        }
        return left
    }
}

struct PaneDTO {
    let id: String
    let active: Bool
    let rows_revision: UInt64
    let rows_changed: Bool
    let tabs: [TabChipDTO]
    let path: String
    let breadcrumbs: [BreadcrumbDTO]
    let sort_key: String
    let sort_asc: Bool
    let filter_query: String
    let show_hidden: Bool
    let is_archive: Bool
    let loading: Bool
    let error: String?
    let total_items: Int
    let visible_items: Int
    let selected_count: Int
    let selected_bytes: UInt64
    let volume_free_bytes: UInt64?
    let can_go_back: Bool
    let can_go_forward: Bool
    let can_go_up: Bool
    let back_history: [String]
    let forward_history: [String]
    let git: GitPaneDTO?
    let selected_set: Set<Int>
    let focused_row: Int?
    let cut_set: Set<Int>
    let rows: [RowDTO]

    func isSelected(_ row: Int) -> Bool {
        selected_set.contains(row)
    }

    func isFocused(_ row: Int) -> Bool {
        focused_row == row
    }

    func isCut(_ row: Int) -> Bool {
        cut_set.contains(row)
    }

    var focusedItem: RowDTO? {
        if let idx = focused_row, idx >= 0, idx < rows.count {
            return rows[idx]
        }
        if let firstSel = selected_set.min(), firstSel >= 0, firstSel < rows.count {
            return rows[firstSel]
        }
        return nil
    }

    var selectedItems: [RowDTO] {
        selected_set.sorted().compactMap { idx in
            (idx >= 0 && idx < rows.count) ? rows[idx] : nil
        }
    }

    func fullPath(for row: RowDTO) -> String {
        if is_archive {
            if path.hasSuffix("!") {
                return path + "/" + row.name
            }
            return path + "/" + row.name
        }
        if path == "/" {
            return "/" + row.name
        }
        if path.hasSuffix("/") {
            return path + row.name
        }
        return path + "/" + row.name
    }
}

struct TabChipDTO: Decodable {
    let id: UInt64
    let title: String
    let active: Bool
    let loading: Bool
}

struct BreadcrumbDTO: Decodable {
    let label: String
    let path: String
}

struct SubdirDTO: Decodable {
    let name: String
    let path: String
}

struct RowDTO: Decodable {
    let row_index: Int
    let name: String
    let extensionName: String
    let is_dir: Bool
    let is_archive: Bool
    let size: UInt64
    let computed_folder_size: UInt64?
    let modified_ns: Int64
    let cloud_status: String
    let git_status: String?
    let selected: Bool
    let focused: Bool
    let is_cut: Bool

    enum CodingKeys: String, CodingKey {
        case row_index, name
        case extensionName = "extension"
        case is_dir, is_archive, size, computed_folder_size, modified_ns, cloud_status, git_status, selected, focused, is_cut
    }
}

struct SidebarDTO: Decodable {
    let section: String
    let label: String
    let path: String
    let icon: String
    let online: Bool
    let usage_ratio: Float?
    let is_custom_pin: Bool
}

struct PreviewSnippetDTO: Decodable {
    let path: String
    let text: String
}

struct ToastDTO: Decodable {
    let level: String
    let text: String
}

struct InlineRenameDTO: Decodable {
    let pane: String
    let original_name: String
    let text: String
    let selection_start: Int
    let selection_end: Int
}

struct CommandPaletteDTO: Decodable {
    let query: String
    let backend_label: String
    let loading: Bool
    let selected: Int
    let results: [PaletteHitDTO]
}

struct PaletteHitDTO: Decodable {
    let name: String
    let parent: String
    let path: String
    let is_dir: Bool
    let size: UInt64
}

struct TransferJobDTO: Decodable {
    let id: UInt64
    let title: String
    let subtitle: String
    let progress: Float
    let bytes_per_sec: UInt64
}

enum FolioFormatters {
    private static let dateFormatter: DateFormatter = {
        let df = DateFormatter()
        df.dateFormat = "yyyy-MM-dd HH:mm"
        return df
    }()

    static let imageExtensions: Set<String> = [
        "png", "jpg", "jpeg", "webp", "gif", "heic", "heif", "tiff", "tif", "bmp", "ico", "icns", "svg", "avif",
    ]
    static let videoExtensions: Set<String> = [
        "mp4", "mov", "m4v", "mkv", "webm", "avi",
    ]
    static let audioExtensions: Set<String> = [
        "mp3", "wav", "m4a", "flac", "aac", "ogg", "aiff",
    ]
    static let codeExtensions: Set<String> = [
        "rs", "swift", "py", "ts", "tsx", "js", "jsx", "c", "cpp", "cc", "h", "hpp", "m", "mm",
        "go", "java", "kt", "rb", "php", "sh", "zsh", "bash", "json", "toml", "yaml", "yml",
        "xml", "html", "css", "scss", "sql", "md", "markdown", "txt", "log", "env", "gitignore",
        "dockerfile", "makefile", "lock", "csv", "ini", "conf",
    ]

    static func formatBytes(_ bytes: UInt64) -> String {
        let units = ["B", "KB", "MB", "GB", "TB"]
        var value = Double(bytes)
        var idx = 0
        while value >= 1024.0 && idx < units.count - 1 {
            value /= 1024.0
            idx += 1
        }
        if idx == 0 {
            return "\(bytes) B"
        }
        return String(format: "%.1f %@", value, units[idx])
    }

    static func formatTimestamp(ns: Int64) -> String {
        guard ns > 0 else { return "—" }
        let seconds = TimeInterval(ns) / 1_000_000_000.0
        return dateFormatter.string(from: Date(timeIntervalSince1970: seconds))
    }

    @MainActor
    static func typeDescription(for row: RowDTO) -> String {
        if row.is_dir { return L10n.t("文件夹", "Folder") }
        if row.is_archive {
            return L10n.t("\(row.extensionName.uppercased()) 压缩包", "\(row.extensionName.uppercased()) Archive")
        }
        if row.extensionName.isEmpty { return L10n.t("文件", "File") }
        return L10n.t("\(row.extensionName.uppercased()) 文件", "\(row.extensionName.uppercased()) File")
    }

    static func supportsRichThumbnail(_ row: RowDTO) -> Bool {
        guard !row.is_dir else { return false }
        let ext = row.extensionName.lowercased()
        return imageExtensions.contains(ext)
            || videoExtensions.contains(ext)
            || ext == "pdf"
            || ext == "psd"
            || ext == "ai"
            || ext == "key"
            || ext == "pages"
            || ext == "numbers"
    }

    static func sfSymbol(for row: RowDTO, tokens: ThemeTokensDTO) -> (name: String, color: NSColor) {
        if row.is_dir {
            return ("folder.fill", tokens.icon_folder.nsColor)
        }
        let ext = row.extensionName.lowercased()
        if row.is_archive || ["zip", "7z", "tar", "gz", "tgz", "rar", "xz", "dmg", "jar", "whl"].contains(ext) {
            return ("archivebox.fill", tokens.icon_archive.nsColor)
        }
        if codeExtensions.contains(ext) {
            return ("chevron.left.forwardslash.chevron.right", tokens.icon_code.nsColor)
        }
        if imageExtensions.contains(ext) {
            return ("photo.fill", tokens.icon_media.nsColor)
        }
        if videoExtensions.contains(ext) {
            return ("film.fill", tokens.icon_media.nsColor)
        }
        if audioExtensions.contains(ext) {
            return ("music.note", tokens.icon_media.nsColor)
        }
        if ext == "pdf" {
            return ("doc.richtext.fill", tokens.icon_pdf.nsColor)
        }
        if ext == "app" {
            return ("app.fill", tokens.accent_primary.nsColor)
        }
        return ("doc", tokens.text_secondary.nsColor)
    }

    static func gitBadge(for status: String?, tokens: ThemeTokensDTO) -> (letter: String, color: NSColor)? {
        guard let status else { return nil }
        switch status {
        case "modified": return ("M", tokens.status_warning.nsColor)
        case "added": return ("A", tokens.status_success.nsColor)
        case "untracked": return ("U", tokens.status_success.nsColor)
        case "deleted": return ("D", tokens.status_danger.nsColor)
        case "renamed": return ("R", tokens.accent_primary.nsColor)
        case "conflict": return ("!", tokens.status_danger.nsColor)
        case "ignored": return ("I", tokens.text_muted.nsColor)
        default: return nil
        }
    }

    static func sidebarSymbol(for icon: String) -> String {
        switch icon {
        case "home": return "house.fill"
        case "desktop": return "desktopcomputer"
        case "documents": return "doc.text.fill"
        case "downloads": return "arrow.down.circle.fill"
        case "folder": return "folder.fill"
        case "removabledrive": return "externaldrive.fill"
        case "cloud": return "icloud.fill"
        case "network": return "externaldrive.connected.to.line.below"
        case "recyclebin": return "trash.fill"
        default: return "internaldrive.fill"
        }
    }
}
