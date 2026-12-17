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

struct ViewModelDTO: Decodable {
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

    var activePaneDTO: PaneDTO {
        if active_pane == "right", let r = right {
            return r
        }
        return left
    }
}

struct PaneDTO: Decodable {
    let id: String
    let active: Bool
    let tabs: [TabChipDTO]
    let path: String
    let breadcrumbs: [BreadcrumbDTO]
    let sort_key: String
    let sort_asc: Bool
    let filter_query: String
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
    let rows: [RowDTO]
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

struct RowDTO: Decodable {
    let row_index: Int
    let name: String
    let extensionName: String
    let is_dir: Bool
    let size: UInt64
    let computed_folder_size: UInt64?
    let modified_ns: Int64
    let cloud_status: String
    let selected: Bool
    let focused: Bool
    let is_cut: Bool

    enum CodingKeys: String, CodingKey {
        case row_index, name
        case extensionName = "extension"
        case is_dir, size, computed_folder_size, modified_ns, cloud_status, selected, focused, is_cut
    }
}

struct SidebarDTO: Decodable {
    let section: String
    let label: String
    let path: String
    let icon: String
    let online: Bool
    let usage_ratio: Float?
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

    static func typeDescription(for row: RowDTO) -> String {
        if row.is_dir { return "Folder" }
        if row.extensionName.isEmpty { return "File" }
        return "\(row.extensionName.uppercased()) File"
    }

    static func sfSymbol(for row: RowDTO, tokens: ThemeTokensDTO) -> (name: String, color: NSColor) {
        if row.is_dir {
            return ("folder.fill", tokens.icon_folder.nsColor)
        }
        let ext = row.extensionName.lowercased()
        switch ext {
        case "rs", "swift", "py", "ts", "tsx", "js", "jsx", "c", "cpp", "h", "hpp", "go", "json", "toml", "yaml", "yml", "md":
            return ("chevron.left.forwardslash.chevron.right", tokens.icon_code.nsColor)
        case "png", "jpg", "jpeg", "webp", "gif", "heic", "svg", "mp4", "mov", "mkv", "mp3", "wav":
            return ("photo", tokens.icon_media.nsColor)
        case "zip", "7z", "tar", "gz", "rar", "xz", "dmg":
            return ("archivebox", tokens.icon_archive.nsColor)
        case "pdf":
            return ("doc.richtext", tokens.icon_pdf.nsColor)
        default:
            return ("doc", tokens.text_secondary.nsColor)
        }
    }

    static func sidebarSymbol(for icon: String) -> String {
        switch icon {
        case "home": return "house"
        case "desktop": return "desktopcomputer"
        case "documents": return "doc.text"
        case "downloads": return "arrow.down.circle"
        case "removabledrive": return "externaldrive"
        case "cloud": return "icloud"
        case "network": return "network"
        default: return "internaldrive"
        }
    }
}
