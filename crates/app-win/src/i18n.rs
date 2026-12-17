//! Simplified Chinese (`Zh`, default) and English (`En`) UI localization for `app-win`.

use core_model::{CloudStatus, SortKey};
use core_state::{ContextMenuCommand, SidebarSection};
use ui_tokens::RowDensity;

/// Active UI language for the Windows native shell.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum UiLang {
    #[default]
    Zh,
    En,
}

impl UiLang {
    pub const fn toggle(self) -> Self {
        match self {
            Self::Zh => Self::En,
            Self::En => Self::Zh,
        }
    }

    pub const fn is_zh(self) -> bool {
        matches!(self, Self::Zh)
    }

    /// Short label shown on the toolbar language switch button.
    pub const fn button_label(self) -> &'static str {
        match self {
            Self::Zh => "中",
            Self::En => "EN",
        }
    }
}

pub const fn sidebar_section(lang: UiLang, section: SidebarSection) -> &'static str {
    match (lang, section) {
        (UiLang::Zh, SidebarSection::Pinned) => "快速访问",
        (UiLang::Zh, SidebarSection::Drives) => "此电脑 · 磁盘",
        (UiLang::Zh, SidebarSection::CloudAndNetwork) => "云盘与网络",
        (UiLang::En, SidebarSection::Pinned) => "QUICK ACCESS",
        (UiLang::En, SidebarSection::Drives) => "THIS PC",
        (UiLang::En, SidebarSection::CloudAndNetwork) => "CLOUD & NETWORK",
    }
}

pub fn sidebar_label(lang: UiLang, raw: &str, online: bool) -> String {
    let base = if lang.is_zh() {
        match raw {
            "Home" => "主目录",
            "Desktop" => "桌面",
            "Documents" => "文档",
            "Downloads" => "下载",
            "Pictures" => "图片",
            "Music" => "音乐",
            "Videos" => "视频",
            "Recycle Bin" => "回收站",
            "This PC" | "Volumes" => "此电脑",
            "OneDrive" => "OneDrive 云盘",
            "WSL (Ubuntu)" => "WSL (Ubuntu)",
            "NAS Share" => "网络共享 (NAS)",
            _ => raw,
        }
    } else {
        raw
    };
    if online {
        base.to_owned()
    } else if lang.is_zh() {
        format!("{base} (离线)")
    } else {
        format!("{base} (Offline)")
    }
}

pub fn tab_or_crumb_label(lang: UiLang, raw: &str) -> &str {
    if !lang.is_zh() {
        return raw;
    }
    match raw {
        "This PC" | "Volumes" | "volumes" => "此电脑",
        "Desktop" => "桌面",
        "Documents" => "文档",
        "Downloads" => "下载",
        "Recycle Bin" => "回收站",
        _ => raw,
    }
}

pub const fn filter_placeholder(lang: UiLang) -> &'static str {
    match lang {
        UiLang::Zh => "筛选当前目录 (Ctrl+F)",
        UiLang::En => "Filter folder (Ctrl+F)",
    }
}

pub const fn column_name(lang: UiLang, key: SortKey) -> &'static str {
    match (lang, key) {
        (UiLang::Zh, SortKey::Name) => "名称",
        (UiLang::Zh, SortKey::Modified) => "修改日期",
        (UiLang::Zh, SortKey::Extension) => "类型",
        (UiLang::Zh, SortKey::Size) => "大小",
        (UiLang::En, SortKey::Name) => "Name",
        (UiLang::En, SortKey::Modified) => "Date modified",
        (UiLang::En, SortKey::Extension) => "Type",
        (UiLang::En, SortKey::Size) => "Size",
    }
}

pub const fn loading_directory(lang: UiLang) -> &'static str {
    match lang {
        UiLang::Zh => "正在加载目录...",
        UiLang::En => "Loading directory...",
    }
}

pub const fn empty_folder(lang: UiLang) -> &'static str {
    match lang {
        UiLang::Zh => "此文件夹为空",
        UiLang::En => "This folder is empty",
    }
}

pub const fn kind_folder(lang: UiLang) -> &'static str {
    match lang {
        UiLang::Zh => "文件夹",
        UiLang::En => "Folder",
    }
}

pub const fn kind_file(lang: UiLang) -> &'static str {
    match lang {
        UiLang::Zh => "文件",
        UiLang::En => "File",
    }
}

pub const fn kind_drive(lang: UiLang, removable: bool) -> &'static str {
    match (lang, removable) {
        (UiLang::Zh, false) => "本地磁盘",
        (UiLang::Zh, true) => "移动磁盘",
        (UiLang::En, false) => "Local Disk",
        (UiLang::En, true) => "Removable",
    }
}

pub const fn cloud_tag(lang: UiLang, status: CloudStatus) -> &'static str {
    match (lang, status) {
        (UiLang::Zh, CloudStatus::Local) => "本地",
        (UiLang::Zh, CloudStatus::Pinned) => "始终保留",
        (UiLang::Zh, CloudStatus::Hydrated) => "已同步",
        (UiLang::Zh, CloudStatus::Dehydrated) => "仅云端",
        (UiLang::Zh, CloudStatus::Unknown) => "未知",
        (UiLang::En, CloudStatus::Local) => "Local",
        (UiLang::En, CloudStatus::Pinned) => "Pinned",
        (UiLang::En, CloudStatus::Hydrated) => "Hydrated",
        (UiLang::En, CloudStatus::Dehydrated) => "Cloud",
        (UiLang::En, CloudStatus::Unknown) => "Unknown",
    }
}

pub const fn preview_header(lang: UiLang) -> &'static str {
    match lang {
        UiLang::Zh => "预览",
        UiLang::En => "PREVIEW",
    }
}

pub const fn preview_empty(lang: UiLang) -> &'static str {
    match lang {
        UiLang::Zh => "选中文件以实时预览（空格切换）",
        UiLang::En => "Select a file to preview",
    }
}

pub const fn preview_meta_keys(
    lang: UiLang,
) -> (&'static str, &'static str, &'static str, &'static str) {
    match lang {
        UiLang::Zh => ("类型", "大小", "修改日期", "状态"),
        UiLang::En => ("Kind", "Size", "Modified", "Cloud"),
    }
}

pub fn drive_capacity_line(lang: UiLang, free_str: &str, total_str: &str) -> String {
    match lang {
        UiLang::Zh => format!("可用 {free_str} / 共 {total_str}"),
        UiLang::En => format!("{free_str} free / {total_str}"),
    }
}

pub fn status_items(
    lang: UiLang,
    visible_fmt: &str,
    selected_count: usize,
    selected_fmt: &str,
    selected_size: &str,
) -> String {
    match (lang, selected_count > 0) {
        (UiLang::Zh, true) => {
            format!("{visible_fmt} 个项目   \u{00B7}   已选 {selected_fmt} 项 ({selected_size})")
        }
        (UiLang::Zh, false) => format!("{visible_fmt} 个项目"),
        (UiLang::En, true) => {
            format!("{visible_fmt} items   \u{00B7}   {selected_fmt} selected ({selected_size})")
        }
        (UiLang::En, false) => format!("{visible_fmt} items"),
    }
}

pub fn status_free(lang: UiLang, free_str: &str) -> String {
    match lang {
        UiLang::Zh => format!("可用 {free_str}"),
        UiLang::En => format!("{free_str} free"),
    }
}

pub const fn density_label(lang: UiLang, density: RowDensity) -> &'static str {
    match (lang, density) {
        (UiLang::Zh, RowDensity::Compact) => "紧凑",
        (UiLang::Zh, RowDensity::Default) => "默认",
        (UiLang::Zh, RowDensity::Comfortable) => "舒适",
        (UiLang::En, _) => density.label(),
    }
}

pub const fn transfer_paused(lang: UiLang) -> &'static str {
    match lang {
        UiLang::Zh => "已暂停",
        UiLang::En => "Paused",
    }
}

pub const fn transfer_drawer_hint(lang: UiLang) -> &'static str {
    match lang {
        UiLang::Zh => "Ctrl+Shift+P 暂停/继续     Ctrl+Shift+K 取消",
        UiLang::En => "Ctrl+Shift+P  Pause / resume     Ctrl+Shift+K  Cancel",
    }
}

pub const fn palette_placeholder(lang: UiLang) -> &'static str {
    match lang {
        UiLang::Zh => "全局极速搜文件与文件夹... (Enter 跳转，Esc 关闭)",
        UiLang::En => "Search files & folders instantly... (Enter to jump, Esc to close)",
    }
}

pub const fn palette_empty_msg(lang: UiLang, loading: bool, query_empty: bool) -> &'static str {
    match (lang, loading, query_empty) {
        (UiLang::Zh, true, _) => "正在搜索...",
        (UiLang::Zh, false, true) => "输入文件名或后缀即可跨目录秒搜",
        (UiLang::Zh, false, false) => "未找到匹配的文件",
        (UiLang::En, true, _) => "Searching...",
        (UiLang::En, false, true) => "Type any filename or extension to jump anywhere",
        (UiLang::En, false, false) => "No matching files found",
    }
}

pub fn backend_label(lang: UiLang, raw: &str) -> &str {
    if !lang.is_zh() {
        return raw;
    }
    match raw {
        "Fast Index" => "极速索引",
        "Everything IPC" => "Everything",
        "Spotlight" => "聚焦搜索",
        _ => raw,
    }
}

pub fn context_menu_label(lang: UiLang, cmd: ContextMenuCommand, fallback: &str) -> &str {
    if !lang.is_zh() {
        return fallback;
    }
    match cmd {
        ContextMenuCommand::Open => "打开",
        ContextMenuCommand::OpenInNewTab => "在新标签页中打开",
        ContextMenuCommand::OpenInTerminal => "在此处打开终端",
        ContextMenuCommand::NewFolder => "新建文件夹",
        ContextMenuCommand::Cut => "剪切",
        ContextMenuCommand::Copy => "复制",
        ContextMenuCommand::Paste => "粘贴",
        ContextMenuCommand::Rename => "重命名",
        ContextMenuCommand::Trash => "移入回收站",
        ContextMenuCommand::CopyPath => "复制路径",
        ContextMenuCommand::TogglePreview => "切换预览窗格",
        ContextMenuCommand::Properties => "属性",
        ContextMenuCommand::Shell(_) => fallback,
    }
}

pub fn translate_toast(lang: UiLang, raw: &str) -> String {
    if !lang.is_zh() {
        return raw.to_owned();
    }
    if raw == "Nothing to undo" {
        return "没有可撤销的操作".to_owned();
    }
    if raw == "Nothing to redo" {
        return "没有可重做的操作".to_owned();
    }
    if raw == "No filenames changed" {
        return "文件名未发生变化".to_owned();
    }
    if raw == "Cut cancelled" {
        return "已取消剪切".to_owned();
    }
    if raw.starts_with("Copied ") && raw.contains("to clipboard") {
        let n = first_digits(raw).unwrap_or("1");
        return format!("已复制 {n} 个项目到剪贴板");
    }
    if raw.starts_with("Cut ") && raw.contains("Esc") {
        let n = first_digits(raw).unwrap_or("1");
        return format!("已剪切 {n} 个项目 — 按 Esc 取消");
    }
    if raw.starts_with("Copied ") {
        let n = first_digits(raw).unwrap_or("1");
        return format!("已复制 {n} 个项目 — 按 Ctrl+Z 可撤销");
    }
    if raw.starts_with("Moved ") && raw.contains("Recycle Bin") {
        let n = first_digits(raw).unwrap_or("1");
        return format!("已将 {n} 个项目移入回收站");
    }
    if raw.starts_with("Moved ") {
        let n = first_digits(raw).unwrap_or("1");
        return format!("已移动 {n} 个项目 — 按 Ctrl+Z 可撤销");
    }
    if let Some(rest) = raw.strip_prefix("Renamed to ") {
        return format!("已重命名为 {rest}");
    }
    if let Some(rest) = raw.strip_prefix("Created folder ") {
        return format!("已新建文件夹 {rest}");
    }
    if let Some(rest) = raw.strip_prefix("Undone: ") {
        return format!("已撤销：{rest}");
    }
    if let Some(rest) = raw.strip_prefix("Redone: ") {
        return format!("已重做：{rest}");
    }
    if raw.starts_with("Path copied") {
        return "已复制路径到剪贴板".to_owned();
    }
    raw.to_owned()
}

fn first_digits(s: &str) -> Option<&str> {
    let start = s.find(|c: char| c.is_ascii_digit())?;
    let end = s[start..]
        .find(|c: char| !c.is_ascii_digit())
        .map_or(s.len(), |offset| start + offset);
    Some(&s[start..end])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn translates_core_chrome_and_drive_capacity_for_zh_and_en() {
        assert_eq!(
            sidebar_section(UiLang::Zh, SidebarSection::Drives),
            "此电脑 · 磁盘"
        );
        assert_eq!(
            sidebar_section(UiLang::En, SidebarSection::Drives),
            "THIS PC"
        );
        assert_eq!(
            drive_capacity_line(UiLang::Zh, "125.1 GB", "476.9 GB"),
            "可用 125.1 GB / 共 476.9 GB"
        );
        assert_eq!(
            drive_capacity_line(UiLang::En, "125.1 GB", "476.9 GB"),
            "125.1 GB free / 476.9 GB"
        );
        assert_eq!(
            context_menu_label(
                UiLang::Zh,
                ContextMenuCommand::OpenInTerminal,
                "Open in Terminal"
            ),
            "在此处打开终端"
        );
        assert_eq!(
            translate_toast(UiLang::Zh, "Copied 3 items to clipboard"),
            "已复制 3 个项目到剪贴板"
        );
        assert_eq!(UiLang::Zh.toggle(), UiLang::En);
        assert_eq!(UiLang::En.toggle(), UiLang::Zh);
    }
}
