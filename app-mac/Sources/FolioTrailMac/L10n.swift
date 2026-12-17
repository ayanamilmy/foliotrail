import Foundation

/// Centralized Simplified Chinese (default) & English localization for FolioTrail macOS.
/// Persists preference in `UserDefaults` (`ft.lang`) and updates all chrome live.
enum AppLanguage: String {
    case zh = "zh"
    case en = "en"
}

@MainActor
enum L10n {
    private static let key = "ft.lang"

    static var current: AppLanguage {
        get {
            if let raw = UserDefaults.standard.string(forKey: key),
               let lang = AppLanguage(rawValue: raw)
            {
                return lang
            }
            return .zh
        }
        set {
            UserDefaults.standard.set(newValue.rawValue, forKey: key)
        }
    }

    static var isZh: Bool { current == .zh }

    static func toggleLanguage() {
        current = isZh ? .en : .zh
    }

    static func t(_ zh: String, _ en: String) -> String {
        isZh ? zh : en
    }

    // MARK: - Dynamic Translators for Rust Core Strings

    static func density(_ raw: String) -> String {
        guard isZh else { return raw }
        switch raw.lowercased() {
        case "compact": return "紧凑"
        case "comfortable": return "舒适"
        default: return "默认"
        }
    }

    static func searchBackend(_ raw: String) -> String {
        guard isZh else { return raw }
        switch raw {
        case "Spotlight": return "聚焦搜索"
        case "Fast Index": return "极速索引"
        case "Everything IPC": return "Everything"
        default: return raw
        }
    }

    static func sidebarLabel(_ raw: String) -> String {
        guard isZh else { return raw }
        switch raw {
        case "Home": return "个人"
        case "Desktop": return "桌面"
        case "Documents": return "文稿"
        case "Downloads": return "下载"
        case "Applications": return "应用程序"
        case "iCloud Drive": return "iCloud 云盘"
        case "Trash": return "废纸篓"
        case "Volumes": return "全部卷宗"
        default: return raw
        }
    }

    static func tabTitle(_ raw: String) -> String {
        guard isZh else {
            return raw == ".Trash" ? "Trash" : raw
        }
        switch raw {
        case "volumes", "Volumes", "This PC": return "全部卷宗"
        case ".Trash", "Trash": return "废纸篓"
        case "Desktop": return "桌面"
        case "Documents": return "文稿"
        case "Downloads": return "下载"
        case "Applications": return "应用程序"
        default: return raw
        }
    }

    static func translateToast(_ raw: String) -> String {
        guard isZh else { return raw }
        if raw == "Nothing to undo" { return "没有可撤销的操作" }
        if raw == "Nothing to redo" { return "没有可重做的操作" }
        if raw == "No filenames changed" { return "文件名未发生变化" }
        if raw == "Unpinned from Sidebar" { return "已从边栏取消固定" }
        if raw.hasPrefix("Open Split Pane") { return "请先开启双栏视图 (⌘\\) 再复制到另一栏" }
        if raw.hasPrefix("Copied ") && raw.contains("to clipboard") {
            let n = extractFirstInt(raw) ?? "1"
            return "已拷贝 \(n) 个项目到剪贴板"
        }
        if raw.hasPrefix("Cut ") && raw.contains("Esc") {
            let n = extractFirstInt(raw) ?? "1"
            return "已剪切 \(n) 个项目 — 按 Esc 取消"
        }
        if raw.hasPrefix("Copied ") {
            let n = extractFirstInt(raw) ?? "1"
            return "已复制 \(n) 个项目 — 按 ⌘Z 可撤销"
        }
        if raw.hasPrefix("Moved ") && raw.contains("Trash") {
            let n = extractFirstInt(raw) ?? "1"
            return "已将 \(n) 个项目移到废纸篓"
        }
        if raw.hasPrefix("Moved ") {
            let n = extractFirstInt(raw) ?? "1"
            return "已移动 \(n) 个项目 — 按 ⌘Z 可撤销"
        }
        if raw.hasPrefix("Permanently deleted ") {
            let n = extractFirstInt(raw) ?? "1"
            return "已永久删除 \(n) 个项目"
        }
        if raw.hasPrefix("Batch renamed ") {
            let n = extractFirstInt(raw) ?? "1"
            return "已批量重命名 \(n) 个项目 — 按 ⌘Z 可一键撤销"
        }
        if let rest = raw.stripPrefix("Renamed to ") {
            return "已重命名为 \(rest)"
        }
        if let rest = raw.stripPrefix("Created folder ") {
            return "已新建文件夹 \(rest)"
        }
        if let rest = raw.stripPrefix("Created ") {
            return "已创建压缩包 \(rest)"
        }
        if let rest = raw.stripPrefix("Extracted to ") {
            return "已解压到 \(rest)"
        }
        if let rest = raw.stripPrefix("Pinned ") {
            return "已固定 \(rest.replacingOccurrences(of: " to Sidebar", with: "")) 到边栏"
        }
        if let rest = raw.stripPrefix("Safely ejected ") {
            return "已安全推出 \(rest)"
        }
        if let rest = raw.stripPrefix("Undone: ") {
            return "已撤销：\(rest)"
        }
        if let rest = raw.stripPrefix("Redone: ") {
            return "已重做：\(rest)"
        }
        if let rest = raw.stripPrefix("Rename failed: ") { return "重命名失败：\(rest)" }
        if let rest = raw.stripPrefix("Copy failed: ") { return "复制失败：\(rest)" }
        if let rest = raw.stripPrefix("Move failed: ") { return "移动失败：\(rest)" }
        if let rest = raw.stripPrefix("Trash failed: ") { return "移到废纸篓失败：\(rest)" }
        if let rest = raw.stripPrefix("Delete failed: ") { return "删除失败：\(rest)" }
        if let rest = raw.stripPrefix("Extract failed: ") { return "解压失败：\(rest)" }
        if let rest = raw.stripPrefix("Compress failed: ") { return "压缩失败：\(rest)" }
        if let rest = raw.stripPrefix("Batch rename failed: ") { return "批量重命名失败：\(rest)" }
        if let rest = raw.stripPrefix("Undo failed: ") { return "撤销失败：\(rest)" }
        if let rest = raw.stripPrefix("Redo failed: ") { return "重做失败：\(rest)" }
        return raw
    }

    private static func extractFirstInt(_ s: String) -> String? {
        var digits = ""
        for ch in s {
            if ch.isNumber {
                digits.append(ch)
            } else if !digits.isEmpty {
                break
            }
        }
        return digits.isEmpty ? nil : digits
    }
}

private extension String {
    func stripPrefix(_ prefix: String) -> String? {
        guard hasPrefix(prefix) else { return nil }
        return String(dropFirst(prefix.count))
    }
}
