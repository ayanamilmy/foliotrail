//! Simplified Chinese (`Zh`, default) and English (`En`) UI localization for `app-win`.

use core_model::{CloudStatus, SortKey};
use core_state::{
    AssistantDialogInfo, AssistantDialogKind, AssistantTab, CompareBlockReason, CompareCategory,
    CompareCounts, ComparePhase, ComparePlanConflictKind, ComparePlanConflictView,
    ComparePlanRenameView, ComparePlanView, CompareProgressStage, CompareUnknown,
    ContextMenuCommand, HistoryBranchKind, HistoryChangeCounts, HistoryDiffKind, HistoryGitSummary,
    HistoryMode, HistoryNoteKind, SidebarSection,
};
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
    if raw == "Git changes staged" {
        return "已暂存全部改动（只写 .git/index，未提交）".to_owned();
    }
    if raw == "Git staged changes unstaged" {
        return "已取消全部暂存（未改工作树）".to_owned();
    }
    if let Some(detail) = raw.strip_prefix("Git update failed: ") {
        return format!("Git 操作失败：{detail}");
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
    if raw == "History restored" {
        return "已恢复到这个时间点 — 恢复前的状态已自动保存，可随时撤销".to_owned();
    }
    if raw == "Restore point created" {
        return "已创建还原点".to_owned();
    }
    if raw == "Plans merged" {
        return "已合并两种方案 — 合并前的状态已自动保存".to_owned();
    }
    if raw == "Folder changed — impact refreshed. Confirm again." {
        return "文件夹在预览后发生了变化 — 影响范围已重新刷新，请确认后再继续".to_owned();
    }
    if raw == "Plans changed — merge impact refreshed. Confirm again." {
        return "合并预览后状态发生了变化 — 影响范围已重新刷新，请确认后再继续".to_owned();
    }
    if raw == "Recovery resolved" {
        return "已安全还原到中断前的状态".to_owned();
    }
    if raw == "Recovery accepted — current files were saved" {
        return "已保留当前文件并保存为新的记录".to_owned();
    }
    if raw == "Recovery still needs a decision — original backup was kept." {
        return "仍需要你决定 — 原件备份已保留".to_owned();
    }
    if let Some(rest) = raw.strip_prefix("Recovery copy saved: ") {
        return format!("恢复副本已另存到：{rest}");
    }
    if let Some(rest) = raw.strip_prefix("Recovery failed: ") {
        return format!("恢复处理失败：{rest}");
    }
    if let Some(rest) = raw.strip_prefix("Save-as copy created: ") {
        return format!("已另存一份恢复副本：{rest}");
    }
    if let Some(rest) = raw.strip_prefix("Could not save a copy: ") {
        return format!("另存副本失败：{rest}");
    }
    if raw == "Pinned point" {
        return "已固定这个时间点，清理时会保留它和它的来路".to_owned();
    }
    if raw == "Unpinned point" {
        return "已取消固定；之后清理时可能回收这个时间点".to_owned();
    }
    if let Some(rest) = raw.strip_prefix("Could not change pin: ") {
        return format!("固定状态没有改变：{rest}");
    }
    if raw == "Old history cleaned" {
        return "已清理旧历史".to_owned();
    }
    if raw == "You are already at this state" {
        return "现在就是这个状态，无需恢复".to_owned();
    }
    if let Some(rest) = raw.strip_prefix("History restore failed: ") {
        return format!("恢复失败，文件未被改动：{rest}");
    }
    if let Some(rest) = raw.strip_prefix("Could not create restore point: ") {
        return format!("创建还原点失败：{rest}");
    }
    if let Some(rest) = raw.strip_prefix("Could not merge plans: ") {
        return format!("合并方案失败，文件未被改动：{rest}");
    }
    if let Some(rest) = raw.strip_prefix("Could not clean history: ") {
        return format!("清理旧历史失败：{rest}");
    }
    if let Some(rest) = raw.strip_prefix("File history unavailable: ") {
        return format!("文件历史暂不可用：{rest}");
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

// ---------------------------------------------------------------------------
// File History — ordinary-language copy (no Git jargon).
// ---------------------------------------------------------------------------

pub const fn history_title(lang: UiLang) -> &'static str {
    match lang {
        UiLang::Zh => "文件历史",
        UiLang::En => "File history",
    }
}

pub const fn history_subtitle(lang: UiLang) -> &'static str {
    match lang {
        UiLang::Zh => "像翻相册一样查看过去，点了只看，不会改动现在的文件",
        UiLang::En => "Browse earlier moments like a photo album. Clicking only previews.",
    }
}

pub fn history_git_status_line(lang: UiLang, git: &HistoryGitSummary, latest: &str) -> String {
    let branch = git
        .branch
        .as_deref()
        .filter(|name| !name.is_empty())
        .unwrap_or(&git.head_short);
    let staged = git.staged;
    let unstaged = git.unstaged;
    let untracked = git.untracked;
    let conflicted = git.conflicted;
    let clean = staged + unstaged + untracked + conflicted == 0;
    let latest = if latest.is_empty() { "—" } else { latest };
    match lang {
        UiLang::Zh => {
            let state = if clean {
                "工作区干净".to_owned()
            } else {
                format!(
                    "已暂存 {staged} / 未暂存 {unstaged} / 未跟踪 {untracked} / 冲突 {conflicted}"
                )
            };
            format!("Git 仓库（只读）· 分支 {branch} · {state} · 最近：{latest}")
        }
        UiLang::En => {
            let state = if clean {
                "clean".to_owned()
            } else {
                format!("{staged} staged / {unstaged} unstaged / {untracked} untracked / {conflicted} conflicted")
            };
            format!("Git repo (read-only) · {branch} · {state} · latest: {latest}")
        }
    }
}

pub fn history_git_error_line(lang: UiLang, error: &str) -> String {
    match lang {
        UiLang::Zh => format!("Git 仓库（只读）· 暂时无法读取：{error}"),
        UiLang::En => format!("Git repo (read-only) · could not read: {error}"),
    }
}

pub const fn history_git_actions_button(lang: UiLang) -> &'static str {
    match lang {
        UiLang::Zh => "Git 操作…",
        UiLang::En => "Git actions…",
    }
}

pub const fn history_git_dialog_title(lang: UiLang) -> &'static str {
    match lang {
        UiLang::Zh => "Git 暂存区（显式写入）",
        UiLang::En => "Git staging (explicit writes)",
    }
}

pub fn history_git_dialog_summary(lang: UiLang, git: &HistoryGitSummary) -> String {
    let branch = git
        .branch
        .as_deref()
        .filter(|name| !name.is_empty())
        .unwrap_or(&git.head_short);
    match lang {
        UiLang::Zh => format!(
            "分支 {branch} · 已暂存 {} · 未暂存 {} · 未跟踪 {} · 冲突 {}",
            git.staged, git.unstaged, git.untracked, git.conflicted
        ),
        UiLang::En => format!(
            "Branch {branch} · staged {} · unstaged {} · untracked {} · conflicted {}",
            git.staged, git.unstaged, git.untracked, git.conflicted
        ),
    }
}

pub const fn history_git_dialog_impact(lang: UiLang) -> &'static str {
    match lang {
        UiLang::Zh => "作用范围：只写这个 Git 仓库的暂存区（.git/index）。\n“暂存全部改动”把未暂存与未跟踪路径加入暂存区；不提交、不改工作文件。\n“取消全部暂存”把已暂存路径还原为 HEAD 的 index 内容；工作树保持不变。\n存在冲突时两项都禁用。这些写入不会进入 FolioTrail 文件历史的自动保护点；需要正式提交时请先核对暂存内容。",
        UiLang::En => "Scope: only this Git repository's staging area (.git/index).\nStage all changes adds unstaged and untracked paths to the index; it does not commit or modify working files.\nUnstage all resets staged paths in the index to HEAD; the working tree is unchanged.\nBoth actions are disabled when conflicts exist. These writes do not create a FolioTrail File History protection point; review staged content before making a formal commit.",
    }
}

pub const fn history_git_stage_all_button(lang: UiLang) -> &'static str {
    match lang {
        UiLang::Zh => "暂存全部改动",
        UiLang::En => "Stage all changes",
    }
}

pub const fn history_git_unstage_all_button(lang: UiLang) -> &'static str {
    match lang {
        UiLang::Zh => "取消全部暂存",
        UiLang::En => "Unstage all",
    }
}

pub const fn history_mode(lang: UiLang, mode: HistoryMode) -> &'static str {
    match (lang, mode) {
        (UiLang::Zh, HistoryMode::Timeline) => "时间线",
        (UiLang::Zh, HistoryMode::Branches) => "分支树",
        (UiLang::Zh, HistoryMode::Compare) => "对比",
        (UiLang::En, HistoryMode::Timeline) => "Timeline",
        (UiLang::En, HistoryMode::Branches) => "Plans",
        (UiLang::En, HistoryMode::Compare) => "Compare",
    }
}

pub const fn history_previewing_label(lang: UiLang) -> &'static str {
    match lang {
        UiLang::Zh => "正在查看",
        UiLang::En => "Viewing",
    }
}

pub const fn history_return_now_button(lang: UiLang) -> &'static str {
    match lang {
        UiLang::Zh => "返回现在",
        UiLang::En => "Back to now",
    }
}

pub const fn history_graph_fit(lang: UiLang) -> &'static str {
    match lang {
        UiLang::Zh => "适合",
        UiLang::En => "Fit",
    }
}

pub fn history_graph_fold(lang: UiLang, folded: bool) -> &'static str {
    match (lang, folded) {
        (UiLang::Zh, false) => "只看主线",
        (UiLang::Zh, true) => "展开分支",
        (UiLang::En, false) => "Mainline",
        (UiLang::En, true) => "Expand",
    }
}

pub const fn history_graph_locate(lang: UiLang) -> &'static str {
    match lang {
        UiLang::Zh => "定位当前",
        UiLang::En => "Locate now",
    }
}

pub const fn history_tutorial_open(lang: UiLang) -> &'static str {
    match lang {
        UiLang::Zh => "练习 F1",
        UiLang::En => "Tutorial F1",
    }
}

pub const fn history_tutorial_title(lang: UiLang) -> &'static str {
    match lang {
        UiLang::Zh => "一分钟新手练习 · 虚拟照片",
        UiLang::En => "One-minute tutorial · virtual photos",
    }
}

pub const fn history_tutorial_note(lang: UiLang) -> &'static str {
    match lang {
        UiLang::Zh => "练习模式：只用虚拟照片走一遍流程，不会读取、保存或改动你的文件与 Git 仓库。"
            ,
        UiLang::En => "Practice mode: only virtual photos. Your files and Git repositories are never read, saved or changed.",
    }
}

pub fn history_tutorial_progress(lang: UiLang, step: usize, completed: bool) -> String {
    if completed {
        match lang {
            UiLang::Zh => "完成 · 5 / 5".into(),
            UiLang::En => "Complete · 5 / 5".into(),
        }
    } else {
        match lang {
            UiLang::Zh => format!("步骤 {}/5 · 约一分钟", step + 1),
            UiLang::En => format!("Step {}/5 · about one minute", step + 1),
        }
    }
}

pub fn history_tutorial_instruction(
    lang: UiLang,
    step: core_state::HistoryTutorialStep,
) -> &'static str {
    use core_state::HistoryTutorialStep as S;
    match (lang, step) {
        (UiLang::Zh, S::PreviewYesterday) => "点击高亮按钮，只读预览昨天的照片——不会改动任何文件。",
        (UiLang::En, S::PreviewYesterday) => {
            "Click the highlighted button to preview yesterday read-only. Nothing is changed."
        }
        (UiLang::Zh, S::TryTwoPlans) => {
            "点击高亮按钮，尝试“按日期”和“按地点”两种整理方案；两种都不会立刻移动照片。"
        }
        (UiLang::En, S::TryTwoPlans) => {
            "Click to try two organization plans, by date and by place. Neither moves photos yet."
        }
        (UiLang::Zh, S::CompareBoth) => {
            "点击高亮按钮，对比两份方案并保留两份，确认一张照片都没有丢。"
        }
        (UiLang::En, S::CompareBoth) => {
            "Click to compare both plans and keep both copies. Check that no photo was lost."
        }
        (UiLang::Zh, S::RecoverOne) => {
            "点击高亮按钮，从昨天只找回“海边日落.jpg”这一张，其它照片保持不动。"
        }
        (UiLang::En, S::RecoverOne) => {
            "Click to recover just Sunset.jpg from yesterday. Leave every other photo alone."
        }
        (UiLang::Zh, S::UndoToNow) => "点击高亮按钮，撤销刚才的单张找回，回到练习开始时的现在。",
        (UiLang::En, S::UndoToNow) => {
            "Click to undo that single-file recovery and return to now, where the tutorial began."
        }
    }
}

pub fn history_tutorial_result(lang: UiLang, step: usize) -> &'static str {
    match (lang, step) {
        (UiLang::Zh, 0) => "已打开昨天的只读预览：3 张虚拟照片还是整理前的样子。",
        (UiLang::En, 0) => {
            "Yesterday is open in read-only preview: the three virtual photos are unchanged."
        }
        (UiLang::Zh, 1) => "得到两份方案：按日期、按地点；原虚拟文件夹还没有变化。",
        (UiLang::En, 1) => {
            "Two plans are ready: by date and by place. The original virtual folder is unchanged."
        }
        (UiLang::Zh, 2) => "已对比 3 张虚拟照片：两份方案都保留，原方案没有被覆盖。",
        (UiLang::En, 2) => {
            "Compared three virtual photos: both plans are kept; nothing was overwritten."
        }
        (UiLang::Zh, 3) => "已把“海边日落.jpg”找回为今天的一张；其它照片未动。",
        (UiLang::En, 3) => {
            "Sunset.jpg was recovered for today; every other photo stayed untouched."
        }
        (UiLang::Zh, 4) => "已撤销找回，回到现在的 3 张虚拟照片。练习完成！",
        (UiLang::En, 4) => "Undo returned to now with the three virtual photos. Tutorial complete!",
        _ => "",
    }
}

pub fn history_tutorial_primary(
    lang: UiLang,
    step: core_state::HistoryTutorialStep,
    completed: bool,
) -> &'static str {
    use core_state::HistoryTutorialStep as S;
    if completed {
        return match lang {
            UiLang::Zh => "再练一次",
            UiLang::En => "Practice again",
        };
    }
    match (lang, step) {
        (UiLang::Zh, S::PreviewYesterday) => "预览昨天",
        (UiLang::En, S::PreviewYesterday) => "Preview yesterday",
        (UiLang::Zh, S::TryTwoPlans) => "尝试两种方案",
        (UiLang::En, S::TryTwoPlans) => "Try two plans",
        (UiLang::Zh, S::CompareBoth) => "对比并保留两份",
        (UiLang::En, S::CompareBoth) => "Compare & keep both",
        (UiLang::Zh, S::RecoverOne) => "找回一张照片",
        (UiLang::En, S::RecoverOne) => "Recover one photo",
        (UiLang::Zh, S::UndoToNow) => "撤销并回到现在",
        (UiLang::En, S::UndoToNow) => "Undo to now",
    }
}

pub const fn history_tutorial_back(lang: UiLang) -> &'static str {
    match lang {
        UiLang::Zh => "上一步",
        UiLang::En => "Back",
    }
}

pub const fn history_tutorial_reset(lang: UiLang) -> &'static str {
    match lang {
        UiLang::Zh => "重新开始",
        UiLang::En => "Restart",
    }
}

pub const fn history_tutorial_exit(lang: UiLang) -> &'static str {
    match lang {
        UiLang::Zh => "退出练习",
        UiLang::En => "Exit",
    }
}

pub const fn history_create_point(lang: UiLang) -> &'static str {
    match lang {
        UiLang::Zh => "＋ 创建还原点",
        UiLang::En => "＋ Create restore point",
    }
}

pub const fn history_cleanup(lang: UiLang) -> &'static str {
    match lang {
        UiLang::Zh => "清理旧历史",
        UiLang::En => "Clean up",
    }
}

pub const fn history_main_plan(lang: UiLang) -> &'static str {
    match lang {
        UiLang::Zh => "当前方案",
        UiLang::En => "Current plan",
    }
}

pub const fn history_another_plan(lang: UiLang) -> &'static str {
    match lang {
        UiLang::Zh => "另一种方案",
        UiLang::En => "Another plan",
    }
}

pub const fn history_footer_tip(lang: UiLang) -> &'static str {
    match lang {
        UiLang::Zh => "点击任意节点只预览当时的文件夹 · 恢复前自动创建还原点 · 恢复本身也可撤销",
        UiLang::En => "A click only previews · Every restore saves an automatic restore point · Restores can be undone",
    }
}

pub fn history_storage_line(lang: UiLang, used: &str, saved: &str) -> String {
    match lang {
        UiLang::Zh => format!("历史记录占用 {used}  ·  去重节省 {saved}"),
        UiLang::En => format!("History uses {used}  ·  {saved} saved by dedup"),
    }
}

pub fn history_branch_focus(lang: UiLang, branch_name: &str) -> String {
    match lang {
        UiLang::Zh => format!("现在位于 · {branch_name}"),
        UiLang::En => format!("You are on · {branch_name}"),
    }
}

pub fn history_plan_header(lang: UiLang, branch_name: &str, count: usize) -> String {
    match lang {
        UiLang::Zh => format!("{branch_name}  ·  {count} 个保存记录"),
        UiLang::En => format!("{branch_name}  ·  {count} saved records"),
    }
}

pub const fn history_graph_header(lang: UiLang) -> &'static str {
    match lang {
        UiLang::Zh => "所有方案",
        UiLang::En => "All plans",
    }
}

pub const fn history_note_badge(lang: UiLang, kind: HistoryNoteKind) -> &'static str {
    match (lang, kind) {
        (UiLang::Zh, HistoryNoteKind::Initial) => "开始记录",
        (UiLang::Zh, HistoryNoteKind::RestorePoint) => "★ 手动还原点",
        (UiLang::Zh, HistoryNoteKind::Restore) => "回到过去",
        (UiLang::Zh, HistoryNoteKind::AutoRestorePoint) => "自动还原点",
        (UiLang::Zh, HistoryNoteKind::Merge) => "合并两个方案",
        (UiLang::Zh, HistoryNoteKind::Change) => "",
        (UiLang::En, HistoryNoteKind::Initial) => "History starts here",
        (UiLang::En, HistoryNoteKind::RestorePoint) => "★ Manual restore point",
        (UiLang::En, HistoryNoteKind::Restore) => "Went back",
        (UiLang::En, HistoryNoteKind::AutoRestorePoint) => "Automatic restore point",
        (UiLang::En, HistoryNoteKind::Merge) => "Two plans merged",
        (UiLang::En, HistoryNoteKind::Change) => "",
    }
}

pub const fn history_current_badge(lang: UiLang) -> &'static str {
    match lang {
        UiLang::Zh => "当前位置",
        UiLang::En => "You are here",
    }
}

pub fn history_change_summary(
    lang: UiLang,
    counts: &HistoryChangeCounts,
    only_nonzero: bool,
) -> String {
    let mut parts: Vec<String> = Vec::new();
    let mut push = |n: u32, zh: &str, en: &str| {
        if n > 0 || !only_nonzero {
            parts.push(match lang {
                UiLang::Zh => format!("{zh} {n}"),
                UiLang::En => format!("{en} {n}"),
            });
        }
    };
    push(counts.added, "新增", "added");
    push(counts.removed, "移除", "removed");
    push(counts.modified, "修改", "changed");
    push(counts.renamed, "移动或重命名", "moved");
    parts.join(match lang {
        UiLang::Zh => " · ",
        UiLang::En => " · ",
    })
}

pub const fn history_diff_letter(lang: UiLang, kind: HistoryDiffKind) -> &'static str {
    match (lang, kind) {
        (UiLang::Zh, HistoryDiffKind::Added) => "+",
        (UiLang::Zh, HistoryDiffKind::Removed) => "−",
        (UiLang::Zh, HistoryDiffKind::Modified) => "~",
        (UiLang::Zh, HistoryDiffKind::Renamed) => "→",
        (UiLang::En, HistoryDiffKind::Added) => "+",
        (UiLang::En, HistoryDiffKind::Removed) => "−",
        (UiLang::En, HistoryDiffKind::Modified) => "~",
        (UiLang::En, HistoryDiffKind::Renamed) => "→",
    }
}

pub const fn history_diff_label(lang: UiLang, kind: HistoryDiffKind) -> &'static str {
    match (lang, kind) {
        (UiLang::Zh, HistoryDiffKind::Added) => "新增",
        (UiLang::Zh, HistoryDiffKind::Removed) => "移除",
        (UiLang::Zh, HistoryDiffKind::Modified) => "修改",
        (UiLang::Zh, HistoryDiffKind::Renamed) => "移动或重命名",
        (UiLang::En, HistoryDiffKind::Added) => "Added",
        (UiLang::En, HistoryDiffKind::Removed) => "Removed",
        (UiLang::En, HistoryDiffKind::Modified) => "Changed",
        (UiLang::En, HistoryDiffKind::Renamed) => "Moved or renamed",
    }
}

pub const fn history_preview_empty(lang: UiLang) -> &'static str {
    match lang {
        UiLang::Zh => "这个时间点的文件夹是空的",
        UiLang::En => "This folder was empty at this moment",
    }
}

pub const fn history_preview_loading(lang: UiLang) -> &'static str {
    match lang {
        UiLang::Zh => "正在读取当时的文件夹…",
        UiLang::En => "Loading this saved folder…",
    }
}

pub const fn history_preview_table(lang: UiLang) -> (&'static str, &'static str, &'static str) {
    match lang {
        UiLang::Zh => ("名称", "修改日期", "大小"),
        UiLang::En => ("Name", "Date modified", "Size"),
    }
}

pub const fn history_preview_footer(lang: UiLang) -> &'static str {
    match lang {
        UiLang::Zh => "只读预览 · 不占用你的文件夹空间",
        UiLang::En => "Read-only · nothing in your folder changes",
    }
}

pub fn history_preview_counts(lang: UiLang, files: u64, size: &str) -> String {
    match lang {
        UiLang::Zh => format!("共 {files} 个文件 · {size}"),
        UiLang::En => format!("{files} files · {size}"),
    }
}

pub fn history_root_crumbs(lang: UiLang, folder: &str) -> String {
    if folder.is_empty() {
        match lang {
            UiLang::Zh => "此时间点的文件夹".to_owned(),
            UiLang::En => "Folder at this moment".to_owned(),
        }
    } else {
        format!(
            "{} / {}",
            match lang {
                UiLang::Zh => "此时间点的文件夹",
                UiLang::En => "Folder at this moment",
            },
            folder.replace('/', " / ")
        )
    }
}

pub const fn history_compare_button(lang: UiLang) -> &'static str {
    match lang {
        UiLang::Zh => "与当前对比",
        UiLang::En => "Compare with now",
    }
}

pub const fn history_restore_button(lang: UiLang) -> &'static str {
    match lang {
        UiLang::Zh => "恢复到此时间点",
        UiLang::En => "Restore this moment",
    }
}

pub const fn history_undo_restore_button(lang: UiLang) -> &'static str {
    match lang {
        UiLang::Zh => "撤销这次恢复",
        UiLang::En => "Undo this restore",
    }
}

pub const fn history_merge_button(lang: UiLang) -> &'static str {
    match lang {
        UiLang::Zh => "合并到当前方案",
        UiLang::En => "Merge into current plan",
    }
}

pub const fn history_at_current(lang: UiLang) -> &'static str {
    match lang {
        UiLang::Zh => "现在就在这里",
        UiLang::En => "You are here now",
    }
}

pub const fn history_compare_older(lang: UiLang) -> &'static str {
    match lang {
        UiLang::Zh => "较早",
        UiLang::En => "EARLIER",
    }
}

pub const fn history_compare_newer(lang: UiLang) -> &'static str {
    match lang {
        UiLang::Zh => "较新",
        UiLang::En => "LATER",
    }
}

pub const fn history_compare_swap(lang: UiLang) -> &'static str {
    match lang {
        UiLang::Zh => "对调",
        UiLang::En => "Swap",
    }
}

pub const fn history_compare_table(lang: UiLang) -> (&'static str, &'static str) {
    match lang {
        UiLang::Zh => ("当时", "后来"),
        UiLang::En => ("Earlier", "Later"),
    }
}

pub const fn history_compare_empty(lang: UiLang) -> &'static str {
    match lang {
        UiLang::Zh => "这两个时间点的文件完全相同",
        UiLang::En => "These two moments contain the same files",
    }
}

pub const fn history_compare_loading(lang: UiLang) -> &'static str {
    match lang {
        UiLang::Zh => "正在查看两个时间点的变化…",
        UiLang::En => "Comparing the two moments…",
    }
}

pub fn history_compare_counts(lang: UiLang, counts: &HistoryChangeCounts) -> String {
    history_change_summary(lang, counts, true)
}

pub const fn history_compare_hint(lang: UiLang) -> &'static str {
    match lang {
        UiLang::Zh => "用左右箭头切换时间点；只读对比，不会改动任何文件",
        UiLang::En => "Use the arrows to pick any two moments · read-only comparison",
    }
}

pub const fn history_dialog_checking(lang: UiLang) -> &'static str {
    match lang {
        UiLang::Zh => "正在查看会影响哪些文件…",
        UiLang::En => "Checking which files this will affect…",
    }
}

pub const fn history_dialog_checking_hint(lang: UiLang) -> &'static str {
    match lang {
        UiLang::Zh => "还没有改动任何文件。我们会在你确认前列出全部影响。",
        UiLang::En => {
            "Nothing has been changed yet. The full impact will be shown before you confirm."
        }
    }
}

pub const fn history_restore_dialog_title(lang: UiLang) -> &'static str {
    match lang {
        UiLang::Zh => "恢复到这个时间点？",
        UiLang::En => "Restore to this moment?",
    }
}

pub fn history_restore_dialog_target(lang: UiLang, target: &str, time: &str) -> String {
    match lang {
        UiLang::Zh => format!("{target}  ·  {time}"),
        UiLang::En => format!("{target}  ·  {time}"),
    }
}

pub const fn history_restore_safety(lang: UiLang) -> &'static str {
    match lang {
        UiLang::Zh => "恢复前，我们会先把现在的文件自动保存为一个还原点。恢复完成后，这次恢复本身也可以撤销。",
        UiLang::En => "Before touching anything, the current files are saved as an automatic restore point. The restore itself can then be undone.",
    }
}

pub const fn history_restore_confirm(lang: UiLang) -> &'static str {
    match lang {
        UiLang::Zh => "自动保存并恢复",
        UiLang::En => "Save & restore",
    }
}

pub const fn history_restore_noop_title(lang: UiLang) -> &'static str {
    match lang {
        UiLang::Zh => "这里已经是你现在的文件",
        UiLang::En => "Your files already match this moment",
    }
}

pub const fn history_restore_noop_hint(lang: UiLang) -> &'static str {
    match lang {
        UiLang::Zh => "内容完全相同，不需要恢复，也没有任何文件会被改动。",
        UiLang::En => "Nothing differs, so no restore or file changes are needed.",
    }
}

pub const fn history_restore_undo_title(lang: UiLang) -> &'static str {
    match lang {
        UiLang::Zh => "撤销这次恢复？",
        UiLang::En => "Undo this restore?",
    }
}

pub const fn history_restore_undo_hint(lang: UiLang) -> &'static str {
    match lang {
        UiLang::Zh => "会回到恢复前的状态；撤销前同样会先自动保存现在的文件，所以操作本身仍可撤回。",
        UiLang::En => "This returns to the state before the restore. The current files are automatically saved first, so even this undo can be undone.",
    }
}

pub const fn history_dialog_cancel(lang: UiLang) -> &'static str {
    match lang {
        UiLang::Zh => "先不改动",
        UiLang::En => "Not now",
    }
}

pub const fn history_dialog_understood(lang: UiLang) -> &'static str {
    match lang {
        UiLang::Zh => "知道了",
        UiLang::En => "Got it",
    }
}

pub const fn history_dialog_stop_waiting(lang: UiLang) -> &'static str {
    match lang {
        UiLang::Zh => "取消",
        UiLang::En => "Cancel",
    }
}

pub const fn history_restore_impact(lang: UiLang) -> &'static str {
    match lang {
        UiLang::Zh => "确认后会发生的改变",
        UiLang::En => "What will change after you confirm",
    }
}

pub const fn history_restore_unchanged_hint(lang: UiLang) -> &'static str {
    match lang {
        UiLang::Zh => "没有变化的文件会保持原样，不会重新写入。",
        UiLang::En => "Unchanged files stay untouched and are not rewritten.",
    }
}

pub const fn history_undo_button(lang: UiLang) -> &'static str {
    match lang {
        UiLang::Zh => "撤销这次恢复",
        UiLang::En => "Undo this restore",
    }
}

pub const fn history_merge_dialog_title(lang: UiLang) -> &'static str {
    match lang {
        UiLang::Zh => "把另一种方案合并进来？",
        UiLang::En => "Merge the other plan in?",
    }
}

pub fn history_merge_dialog_target(lang: UiLang, other: &str, current: &str) -> String {
    match lang {
        UiLang::Zh => format!("把「{other}」的变化合并到「{current}」"),
        UiLang::En => format!("Merge changes from “{other}” into “{current}”"),
    }
}

pub fn history_merge_conflict_warning(lang: UiLang, n: usize) -> String {
    match lang {
        UiLang::Zh => format!("有 {n} 个文件两边都改过。合并前必须逐个决定保留哪一边。"),
        UiLang::En => format!(
            "{n} file(s) were changed on both sides. Choose which version to keep before merging."
        ),
    }
}

pub const fn history_merge_clean_hint(lang: UiLang) -> &'static str {
    match lang {
        UiLang::Zh => "没有冲突：两边修改的是不同的文件或不同内容。合并前同样会自动保存当前状态。",
        UiLang::En => "No conflicts: the two plans changed different files. The current state is auto-saved before merging.",
    }
}

pub const fn history_merge_keep_current(lang: UiLang) -> &'static str {
    match lang {
        UiLang::Zh => "冲突时保留现在",
        UiLang::En => "Keep current on conflict",
    }
}

pub const fn history_merge_take_other(lang: UiLang) -> &'static str {
    match lang {
        UiLang::Zh => "冲突时采用所选方案",
        UiLang::En => "Take selected plan on conflict",
    }
}

pub const fn history_merge_confirm(lang: UiLang) -> &'static str {
    match lang {
        UiLang::Zh => "自动保存并合并",
        UiLang::En => "Save & merge",
    }
}

pub const fn history_merge_noop(lang: UiLang) -> &'static str {
    match lang {
        UiLang::Zh => "这个方案还没有可以合并进来的新变化",
        UiLang::En => "This plan has no new changes to merge",
    }
}

pub const fn history_gc_dialog_title(lang: UiLang) -> &'static str {
    match lang {
        UiLang::Zh => "清理旧历史？",
        UiLang::En => "Clean up old history?",
    }
}

pub const fn history_gc_safety(lang: UiLang) -> &'static str {
    match lang {
        UiLang::Zh => "只会移除已弃用方案里再也用不到的旧记录和重复内容。当前方案、所有仍在使用的方案以及所有文件都不受影响。",
        UiLang::En => "Only records and duplicate content that no remaining plan uses are removed. Your current plan, other active plans and all files are never touched.",
    }
}

pub const fn history_gc_confirm(lang: UiLang) -> &'static str {
    match lang {
        UiLang::Zh => "确认清理",
        UiLang::En => "Clean up",
    }
}

pub const fn history_gc_safety_forget(lang: UiLang) -> &'static str {
    match lang {
        UiLang::Zh => "会另外忘掉指向废弃方案的撤销/恢复引用；当前文件不变，但旧的撤销按钮将不再可用。固定时间点仍会保留。",
        UiLang::En => "Undo/restore links into abandoned plans are also forgotten; current files stay unchanged, but those old undo buttons stop working. Pinned points remain protected.",
    }
}

pub const fn history_gc_forget_toggle(lang: UiLang, forget_undo_links: bool) -> &'static str {
    match (lang, forget_undo_links) {
        (UiLang::Zh, false) => "也忘记旧撤销链接",
        (UiLang::Zh, true) => "改为保留撤销链接",
        (UiLang::En, false) => "Also forget undo links",
        (UiLang::En, true) => "Keep undo links instead",
    }
}

pub fn history_gc_summary(
    lang: UiLang,
    snapshots: usize,
    blobs: usize,
    bytes: &str,
    undo_links: usize,
) -> String {
    match lang {
        UiLang::Zh => {
            let mut out =
                format!("将移除 {snapshots} 条旧记录、{blobs} 份未使用的内容，可释放约 {bytes}。");
            if undo_links > 0 {
                out.push_str(&format!(
                    "另有 {undo_links} 个指向已弃用方案的撤销入口会一并消失。"
                ));
            }
            out
        }
        UiLang::En => {
            let mut out = format!("Removes {snapshots} obsolete record(s), {blobs} unused content file(s), freeing about {bytes}.");
            if undo_links > 0 {
                out.push_str(&format!(" {undo_links} undo link(s) pointing into abandoned plans will also be removed."));
            }
            out
        }
    }
}

pub const fn history_gc_noop(lang: UiLang) -> &'static str {
    match lang {
        UiLang::Zh => "没有需要清理的旧历史",
        UiLang::En => "There is no abandoned history to clean up",
    }
}

pub const fn history_dialog_safety_foot(lang: UiLang) -> &'static str {
    match lang {
        UiLang::Zh => "你确认之前，不会改动任何文件。",
        UiLang::En => "No files are changed until you confirm.",
    }
}

pub const fn history_branch_kind_label(lang: UiLang, kind: HistoryBranchKind) -> &'static str {
    match (lang, kind) {
        (UiLang::Zh, HistoryBranchKind::Main) => "当前方案",
        (UiLang::Zh, HistoryBranchKind::Alternative) => "另一种方案",
        (UiLang::Zh, HistoryBranchKind::Manual) => "保存的方案",
        (UiLang::En, HistoryBranchKind::Main) => "Current plan",
        (UiLang::En, HistoryBranchKind::Alternative) => "Another plan",
        (UiLang::En, HistoryBranchKind::Manual) => "Saved plan",
    }
}

pub const fn history_recovery_title(lang: UiLang) -> &'static str {
    match lang {
        UiLang::Zh => "上次操作中断了，接下来由你决定",
        UiLang::En => "The last operation was interrupted — you decide",
    }
}

pub fn history_recovery_backup(lang: UiLang, backup_dir: &str) -> String {
    match lang {
        UiLang::Zh => format!("未改动的原件备份在：{backup_dir}"),
        UiLang::En => format!("Untouched originals are preserved at: {backup_dir}"),
    }
}

pub fn history_recovery_counts(
    lang: UiLang,
    changes: usize,
    ambiguous: usize,
    errors: usize,
) -> String {
    match lang {
        UiLang::Zh => {
            format!("待处理差异 {changes} 项  ·  歧义 {ambiguous} 项  ·  重试错误 {errors} 项")
        }
        UiLang::En => {
            format!("{changes} difference(s)  ·  {ambiguous} ambiguous  ·  {errors} retry error(s)")
        }
    }
}

pub const fn history_recovery_hint(lang: UiLang) -> &'static str {
    match lang {
        UiLang::Zh => "我们只自动撤回了能证明属于上次操作且没有变化的步骤。崩溃后新增或修改的文件原样保留；可先另存当前与原件副本，再选择重试安全还原，或保留现状并继续。",
        UiLang::En => "Only steps proven to belong to the interrupted operation and still unchanged were rolled back. Files added or edited after the crash are left untouched. Save both copies first, then retry the safe rollback or accept the current files explicitly.",
    }
}

pub const fn history_recovery_retry(lang: UiLang) -> &'static str {
    match lang {
        UiLang::Zh => "重试安全还原",
        UiLang::En => "Retry safe rollback",
    }
}

pub const fn history_recovery_accept(lang: UiLang) -> &'static str {
    match lang {
        UiLang::Zh => "保留现状并继续",
        UiLang::En => "Keep current and continue",
    }
}

pub const fn history_recovery_export(lang: UiLang) -> &'static str {
    match lang {
        UiLang::Zh => "另存恢复副本",
        UiLang::En => "Save recovery copies",
    }
}

/// Compact confirmation-card variant; the long tutorial text lives in the help sheet instead.
pub const fn history_restore_safety_short(lang: UiLang) -> &'static str {
    match lang {
        UiLang::Zh => "先自动保存现版，再按清单恢复；恢复本身可撤销。",
        UiLang::En => "Current files are saved first; this restore can be undone.",
    }
}

pub const fn history_restore_selected_title(lang: UiLang) -> &'static str {
    match lang {
        UiLang::Zh => "只找回所选文件？",
        UiLang::En => "Recover only the selected file?",
    }
}

pub fn history_restore_selected_subtitle(
    lang: UiLang,
    paths: &[String],
    target_time: &str,
) -> String {
    let names = paths.join("、");
    match lang {
        UiLang::Zh => format!("只影响：{names} · 其他文件保持不动 · {target_time}"),
        UiLang::En => format!("Only: {names} · everything else stays put · {target_time}"),
    }
}

pub const fn history_restore_selected_confirm(lang: UiLang) -> &'static str {
    match lang {
        UiLang::Zh => "只找回所选文件",
        UiLang::En => "Recover only selected",
    }
}

pub const fn history_save_copy_button(lang: UiLang) -> &'static str {
    match lang {
        UiLang::Zh => "另存副本",
        UiLang::En => "Save a copy",
    }
}

pub const fn history_pin_button(lang: UiLang, pinned: bool) -> &'static str {
    match (lang, pinned) {
        (UiLang::Zh, true) => "★ 已固定",
        (UiLang::Zh, false) => "☆ 固定",
        (UiLang::En, true) => "★ Pinned",
        (UiLang::En, false) => "☆ Pin",
    }
}

/// Virtual tutorial only. Keep historical filenames independent of user data.
pub fn history_practice_tiles(
    lang: UiLang,
    result: Option<usize>,
) -> ([&'static str; 3], [&'static str; 3], [bool; 3]) {
    let zh = matches!(lang, UiLang::Zh);
    let yesterday = if zh {
        ["海边日落.jpg", "西湖_01.jpg", "西湖_02.jpg"]
    } else {
        ["Sunset.jpg", "Lake_01.jpg", "Lake_02.jpg"]
    };
    let current = if zh {
        ["日落_新版.jpg", "西湖_01.jpg", "西湖_02.jpg"]
    } else {
        ["Sunset_edit.jpg", "Lake_01.jpg", "Lake_02.jpg"]
    };
    let plans = if zh {
        ["原文件夹", "按日期", "按地点"]
    } else {
        ["Original", "By date", "By place"]
    };
    match result {
        Some(0) => (yesterday, ["01", "02", "03"], [true; 3]),
        Some(1) => (plans, ["03", "A", "B"], [false, true, true]),
        Some(2) => (plans, ["03", "A  3/3", "B  3/3"], [false, true, true]),
        Some(3) => (yesterday, ["+1", "02", "03"], [true, false, false]),
        _ => (current, ["01", "02", "03"], [true, false, false]),
    }
}

pub const fn assistant_button(lang: UiLang) -> &'static str {
    match lang {
        UiLang::Zh => "对话框助手",
        UiLang::En => "Dialog assistant",
    }
}

pub const fn assistant_window_failed(lang: UiLang) -> &'static str {
    match lang {
        UiLang::Zh => "无法打开文件对话框助手，请检查图形驱动后重试。",
        UiLang::En => {
            "Could not open the file dialog assistant. Check the graphics driver and try again."
        }
    }
}

pub const fn assistant_title(lang: UiLang) -> &'static str {
    match lang {
        UiLang::Zh => "文件对话框助手",
        UiLang::En => "File dialog assistant",
    }
}

pub const fn assistant_subtitle(lang: UiLang) -> &'static str {
    match lang {
        UiLang::Zh => "仅支持标准的打开和另存为对话框",
        UiLang::En => "Standard Windows Open and Save As dialogs",
    }
}

pub const fn assistant_enable_label(lang: UiLang) -> &'static str {
    match lang {
        UiLang::Zh => "本次运行启用助手",
        UiLang::En => "Enable the assistant for this session",
    }
}

pub const fn assistant_disabled_help(lang: UiLang) -> &'static str {
    match lang {
        UiLang::Zh => "默认关闭。勾选上方的开关后，才能查找并由你亲手选择当前标准文件对话框。",
        UiLang::En => "Off by default. Turn on the switch above before finding and explicitly selecting a standard file dialog.",
    }
}

pub const fn assistant_tab(lang: UiLang, tab: AssistantTab) -> &'static str {
    match (lang, tab) {
        (UiLang::Zh, AssistantTab::Places) => "目录位置",
        (UiLang::Zh, AssistantTab::Staging) => "暂存清单",
        (UiLang::Zh, AssistantTab::Image) => "剪贴板图片",
        (UiLang::En, AssistantTab::Places) => "Places",
        (UiLang::En, AssistantTab::Staging) => "Staging",
        (UiLang::En, AssistantTab::Image) => "Image",
    }
}

pub const fn assistant_dialog_kind(lang: UiLang, kind: AssistantDialogKind) -> &'static str {
    match (lang, kind) {
        (UiLang::Zh, AssistantDialogKind::Open) => "打开（可填单个文件）",
        (UiLang::Zh, AssistantDialogKind::SaveAs) => "另存为（仅跳目录）",
        (UiLang::En, AssistantDialogKind::Open) => "Open (single file fill)",
        (UiLang::En, AssistantDialogKind::SaveAs) => "Save As (folder navigation only)",
    }
}

pub fn assistant_attached_line(lang: UiLang, dialog: &AssistantDialogInfo) -> String {
    match lang {
        UiLang::Zh => format!(
            "已连接：{} · {} ({}) · {}",
            dialog.title,
            if dialog.process_name.is_empty() {
                "未知进程"
            } else {
                dialog.process_name.as_str()
            },
            dialog.pid,
            assistant_dialog_kind(lang, dialog.kind)
        ),
        UiLang::En => format!(
            "Attached: {} · {} ({}) · {}",
            dialog.title,
            if dialog.process_name.is_empty() {
                "unknown process"
            } else {
                dialog.process_name.as_str()
            },
            dialog.pid,
            assistant_dialog_kind(lang, dialog.kind)
        ),
    }
}

pub const fn assistant_find_dialogs(lang: UiLang) -> &'static str {
    match lang {
        UiLang::Zh => "查找对话框",
        UiLang::En => "Find dialogs",
    }
}

pub const fn assistant_searching(lang: UiLang) -> &'static str {
    match lang {
        UiLang::Zh => "查找中…",
        UiLang::En => "Searching…",
    }
}

pub const fn assistant_detach(lang: UiLang) -> &'static str {
    match lang {
        UiLang::Zh => "断开",
        UiLang::En => "Detach",
    }
}

pub const fn assistant_no_dialogs(lang: UiLang) -> &'static str {
    match lang {
        UiLang::Zh => "先打开文件对话框，再点查找。",
        UiLang::En => "Open a file dialog, then click Find.",
    }
}

pub const fn assistant_places_title(lang: UiLang) -> &'static str {
    match lang {
        UiLang::Zh => "当前目录和标签页",
        UiLang::En => "Folders in your tabs",
    }
}

pub const fn assistant_load_place(lang: UiLang) -> &'static str {
    match lang {
        UiLang::Zh => "列出文件",
        UiLang::En => "List files",
    }
}

pub const fn assistant_navigate_place(lang: UiLang) -> &'static str {
    match lang {
        UiLang::Zh => "跳到此目录",
        UiLang::En => "Navigate here",
    }
}

pub const fn assistant_copy_place(lang: UiLang) -> &'static str {
    match lang {
        UiLang::Zh => "复制路径",
        UiLang::En => "Copy path",
    }
}

pub const fn assistant_load_recent(lang: UiLang) -> &'static str {
    match lang {
        UiLang::Zh => "最近下载",
        UiLang::En => "Downloads",
    }
}

pub const fn assistant_browse_header(lang: UiLang, recent: bool) -> &'static str {
    match (lang, recent) {
        (UiLang::Zh, true) => "最近下载",
        (UiLang::Zh, false) => "目录文件",
        (UiLang::En, true) => "Downloads",
        (UiLang::En, false) => "Files",
    }
}

pub const fn assistant_browse_empty(lang: UiLang) -> &'static str {
    match lang {
        UiLang::Zh => "选择目录后点「列出文件」，或点「最近下载」。",
        UiLang::En => "Choose a folder and click List files, or try Downloads.",
    }
}

pub const fn assistant_add_staged(lang: UiLang) -> &'static str {
    match lang {
        UiLang::Zh => "加入暂存",
        UiLang::En => "Add to staging",
    }
}

pub const fn assistant_staging_hint(lang: UiLang) -> &'static str {
    match lang {
        UiLang::Zh => "暂存只保存本会话的路径引用；不复制文件、不上传。同名条目会标出，检查后失效路径标红。",
        UiLang::En => "Staging keeps session-only path references; nothing is copied or uploaded. Same-name rows are flagged; failed rechecks are marked.",
    }
}

pub const fn assistant_staging_empty(lang: UiLang) -> &'static str {
    match lang {
        UiLang::Zh => "暂存清单为空",
        UiLang::En => "Staging list is empty",
    }
}

pub const fn assistant_remove_staged(lang: UiLang) -> &'static str {
    match lang {
        UiLang::Zh => "移除所选",
        UiLang::En => "Remove",
    }
}

pub const fn assistant_clear_staged(lang: UiLang) -> &'static str {
    match lang {
        UiLang::Zh => "清空",
        UiLang::En => "Clear",
    }
}

pub const fn assistant_recheck_staged(lang: UiLang) -> &'static str {
    match lang {
        UiLang::Zh => "重新检查路径",
        UiLang::En => "Recheck paths",
    }
}

pub const fn assistant_drag_staged(lang: UiLang) -> &'static str {
    match lang {
        UiLang::Zh => "拖出暂存（全部）",
        UiLang::En => "Drag staged (all)",
    }
}

pub const fn assistant_fill_staged(lang: UiLang) -> &'static str {
    match lang {
        UiLang::Zh => "填入打开文件框（单选）",
        UiLang::En => "Fill filename",
    }
}

pub const fn assistant_image_paste(lang: UiLang) -> &'static str {
    match lang {
        UiLang::Zh => "预览剪贴板图片",
        UiLang::En => "Preview clipboard image",
    }
}

pub const fn assistant_image_note(lang: UiLang) -> &'static str {
    match lang {
        UiLang::Zh => "仅按需读取一次，确认打开前请核对图片。",
        UiLang::En => "Read once on request. Check before opening.",
    }
}

pub const fn assistant_image_empty(lang: UiLang) -> &'static str {
    match lang {
        UiLang::Zh => "还没有图片预览。确认剪贴板里是你的图片后，点上方按钮。",
        UiLang::En => "No image preview yet. Confirm your clipboard holds an image, then click the button above.",
    }
}

pub const fn assistant_generate_png(lang: UiLang) -> &'static str {
    match lang {
        UiLang::Zh => "生成临时 PNG",
        UiLang::En => "Create temp PNG",
    }
}

pub const fn assistant_drag_temp(lang: UiLang) -> &'static str {
    match lang {
        UiLang::Zh => "拖出临时 PNG",
        UiLang::En => "Drag PNG",
    }
}

pub const fn assistant_use_temp(lang: UiLang) -> &'static str {
    match lang {
        UiLang::Zh => "填入打开文件框（单选）",
        UiLang::En => "Fill filename",
    }
}

pub const fn assistant_discard_image(lang: UiLang) -> &'static str {
    match lang {
        UiLang::Zh => "丢弃预览",
        UiLang::En => "Discard",
    }
}

pub const fn assistant_temp_note(lang: UiLang) -> &'static str {
    match lang {
        UiLang::Zh => "临时 PNG 在 24 小时后下次启动时清理。",
        UiLang::En => "Temp PNGs clear at startup after 24 h.",
    }
}

pub const fn assistant_temp_missing(lang: UiLang) -> &'static str {
    match lang {
        UiLang::Zh => "尚未生成临时 PNG。",
        UiLang::En => "No temporary PNG has been created.",
    }
}

pub const fn assistant_action_confirm_note(lang: UiLang) -> &'static str {
    match lang {
        UiLang::Zh => "请在原对话框确认，助手不会自动提交。",
        UiLang::En => "Review and confirm in the original dialog yourself.",
    }
}

pub const fn compare_button(lang: UiLang) -> &'static str {
    match lang {
        UiLang::Zh => "核对与合并",
        UiLang::En => "Compare & merge",
    }
}

pub const fn compare_title(lang: UiLang) -> &'static str {
    match lang {
        UiLang::Zh => "核对与合并",
        UiLang::En => "Compare & merge",
    }
}

pub const fn compare_subtitle(lang: UiLang) -> &'static str {
    match lang {
        UiLang::Zh => "按内容只读核对 · 按路径合并到全新目录 · 不写回两侧，不覆盖，不删除 · 核对不是清盘许可",
        UiLang::En => {
            "Read-only content check · path-based merge into a new folder · never write back, overwrite or delete · a match is not permission to erase"
        }
    }
}

pub const fn compare_question(lang: UiLang, source_is_left: bool) -> &'static str {
    match (lang, source_is_left) {
        (UiLang::Zh, true) => "左边有哪些文件在右边找不到相同内容？",
        (UiLang::Zh, false) => "右边有哪些文件在左边找不到相同内容？",
        (UiLang::En, true) => "Which files on the left have no matching content on the right?",
        (UiLang::En, false) => "Which files on the right have no matching content on the left?",
    }
}

pub const fn compare_scan_button(lang: UiLang) -> &'static str {
    match lang {
        UiLang::Zh => "开始只读核对",
        UiLang::En => "Check files",
    }
}

pub const fn compare_scan_again_button(lang: UiLang) -> &'static str {
    match lang {
        UiLang::Zh => "重新核对",
        UiLang::En => "Check again",
    }
}

pub const fn compare_cancel_button(lang: UiLang) -> &'static str {
    match lang {
        UiLang::Zh => "取消",
        UiLang::En => "Cancel",
    }
}

pub const fn compare_filter_unmatched(lang: UiLang) -> &'static str {
    match lang {
        UiLang::Zh => "只看没找到原内容",
        UiLang::En => "Needs review",
    }
}

pub const fn compare_plan_button(lang: UiLang) -> &'static str {
    match lang {
        UiLang::Zh => "生成合并预览",
        UiLang::En => "Preview merge",
    }
}

pub const fn compare_confirm_button(lang: UiLang) -> &'static str {
    match lang {
        UiLang::Zh => "确认合并并校验",
        UiLang::En => "Merge & verify",
    }
}

pub const fn compare_cancel_merge_button(lang: UiLang) -> &'static str {
    match lang {
        UiLang::Zh => "取消合并",
        UiLang::En => "Cancel merge",
    }
}

pub const fn compare_cancel_plan_button(lang: UiLang) -> &'static str {
    match lang {
        UiLang::Zh => "取消预览",
        UiLang::En => "Cancel preview",
    }
}

pub const fn compare_locate_source_button(lang: UiLang) -> &'static str {
    match lang {
        UiLang::Zh => "定位源",
        UiLang::En => "Locate source",
    }
}

pub const fn compare_locate_target_button(lang: UiLang) -> &'static str {
    match lang {
        UiLang::Zh => "定位目标",
        UiLang::En => "Locate target",
    }
}

pub const fn compare_prev_page(lang: UiLang) -> &'static str {
    match lang {
        UiLang::Zh => "上一页",
        UiLang::En => "Prev",
    }
}

pub const fn compare_next_page(lang: UiLang) -> &'static str {
    match lang {
        UiLang::Zh => "下一页",
        UiLang::En => "Next",
    }
}

pub const fn compare_category(lang: UiLang, category: CompareCategory) -> &'static str {
    match (lang, category) {
        (UiLang::Zh, CompareCategory::Same) => "相同",
        (UiLang::Zh, CompareCategory::Relocated) => "换位置",
        (UiLang::Zh, CompareCategory::Different) => "内容不同",
        (UiLang::Zh, CompareCategory::Missing) => "缺失",
        (UiLang::Zh, CompareCategory::Unknown) => "未知",
        (UiLang::En, CompareCategory::Same) => "Same",
        (UiLang::En, CompareCategory::Relocated) => "Relocated",
        (UiLang::En, CompareCategory::Different) => "Different",
        (UiLang::En, CompareCategory::Missing) => "Missing",
        (UiLang::En, CompareCategory::Unknown) => "Unknown",
    }
}

pub const fn compare_all_tab(lang: UiLang) -> &'static str {
    match lang {
        UiLang::Zh => "全部",
        UiLang::En => "All",
    }
}

pub const fn compare_phase_label(lang: UiLang, phase: ComparePhase) -> &'static str {
    match (lang, phase) {
        (UiLang::Zh, ComparePhase::Ready) => "就绪：核对需你主动开始",
        (UiLang::Zh, ComparePhase::Blocked) => "不能核对：目录不满足要求",
        (UiLang::Zh, ComparePhase::Scanning) => "只读核对中",
        (UiLang::Zh, ComparePhase::Result) => "核对完成",
        (UiLang::Zh, ComparePhase::ScanFailed) => "核对未完成",
        (UiLang::Zh, ComparePhase::ScanCancelled) => "已取消核对",
        (UiLang::Zh, ComparePhase::Planning) => "正在生成合并预览",
        (UiLang::Zh, ComparePhase::PlanReady) => "合并预览就绪，等待复核确认",
        (UiLang::Zh, ComparePhase::PlanFailed) => "预览失败",
        (UiLang::Zh, ComparePhase::PlanCancelled) => "已取消预览",
        (UiLang::Zh, ComparePhase::Merging) => "正在合并并校验",
        (UiLang::Zh, ComparePhase::MergeCancelling) => "正在取消合并",
        (UiLang::Zh, ComparePhase::Merged) => "合并已完成并校验",
        (UiLang::Zh, ComparePhase::MergeFailed) => "合并未完成或未通过校验",
        (UiLang::Zh, ComparePhase::MergeCancelled) => "已取消合并，未发布输出",
        (UiLang::En, ComparePhase::Ready) => "Ready: the read-only check has not started",
        (UiLang::En, ComparePhase::Blocked) => "Blocked: the folders do not qualify",
        (UiLang::En, ComparePhase::Scanning) => "Read-only check running",
        (UiLang::En, ComparePhase::Result) => "Check complete",
        (UiLang::En, ComparePhase::ScanFailed) => "Check incomplete",
        (UiLang::En, ComparePhase::ScanCancelled) => "Check cancelled",
        (UiLang::En, ComparePhase::Planning) => "Building merge preview",
        (UiLang::En, ComparePhase::PlanReady) => "Merge preview ready for review",
        (UiLang::En, ComparePhase::PlanFailed) => "Preview failed",
        (UiLang::En, ComparePhase::PlanCancelled) => "Preview cancelled",
        (UiLang::En, ComparePhase::Merging) => "Merging and verifying",
        (UiLang::En, ComparePhase::MergeCancelling) => "Cancelling merge",
        (UiLang::En, ComparePhase::Merged) => "Merge complete and verified",
        (UiLang::En, ComparePhase::MergeFailed) => "Merge incomplete or verification failed",
        (UiLang::En, ComparePhase::MergeCancelled) => "Merge cancelled; nothing published",
    }
}

pub fn compare_counts_line(lang: UiLang, counts: &CompareCounts) -> String {
    let review = counts.total.saturating_sub(counts.matched());
    match lang {
        UiLang::Zh => format!(
            "待确认 {review} / {}    相同 {} · 移位 {} · 有变 {} · 缺失 {} · 未知 {}",
            counts.total,
            counts.same,
            counts.relocated,
            counts.different,
            counts.missing,
            counts.unknown
        ),
        UiLang::En => format!(
            "Review {review} / {}    Same {} · Moved {} · Changed {} · Missing {} · Unknown {}",
            counts.total,
            counts.same,
            counts.relocated,
            counts.different,
            counts.missing,
            counts.unknown
        ),
    }
}

pub fn compare_progress_line(lang: UiLang, stage: CompareProgressStage, entries: usize) -> String {
    match (lang, stage) {
        (UiLang::Zh, CompareProgressStage::Source) => format!("正在只读扫描来源目录：{entries} 项"),
        (UiLang::Zh, CompareProgressStage::Target) => format!("正在只读扫描目标目录：{entries} 项"),
        (UiLang::Zh, CompareProgressStage::Plan) => format!("正在计算合并计划：{entries} 项"),
        (UiLang::En, CompareProgressStage::Source) => {
            format!("Scanning source (read-only): {entries} entries")
        }
        (UiLang::En, CompareProgressStage::Target) => {
            format!("Scanning target (read-only): {entries} entries")
        }
        (UiLang::En, CompareProgressStage::Plan) => format!("Planning merge: {entries} entries"),
    }
}

pub const fn compare_block_reason(lang: UiLang, reason: CompareBlockReason) -> &'static str {
    match (lang, reason) {
        (UiLang::Zh, CompareBlockReason::SinglePane) => "请先打开双栏并加载左右两个目录",
        (UiLang::Zh, CompareBlockReason::MissingRoot) => "没有可用的左右目录",
        (UiLang::Zh, CompareBlockReason::NotLocal) => "只支持两个本地普通目录",
        (UiLang::Zh, CompareBlockReason::Same) => "源目录和目标目录不能相同",
        (UiLang::Zh, CompareBlockReason::Nested) => "源目录和目标目录不能互相包含",
        (UiLang::En, CompareBlockReason::SinglePane) => {
            "Open the dual-pane layout and load two folders first"
        }
        (UiLang::En, CompareBlockReason::MissingRoot) => "Left or right folder is missing",
        (UiLang::En, CompareBlockReason::NotLocal) => {
            "Only two local ordinary folders are supported"
        }
        (UiLang::En, CompareBlockReason::Same) => "Source and target must be different folders",
        (UiLang::En, CompareBlockReason::Nested) => "Source and target must not contain each other",
    }
}

pub fn compare_shared_warning(lang: UiLang, count: usize) -> String {
    match lang {
        UiLang::Zh => format!(
            "有 {count} 个目标文件被多个源文件匹配：共享内容不等于每个源都有独立备份。"
        ),
        UiLang::En => format!(
            "{count} target files are matched by multiple source files: shared content is not an independent backup per source."
        ),
    }
}

pub const fn compare_no_cleanup_warning(lang: UiLang) -> &'static str {
    match lang {
        UiLang::Zh => "结果只说明按内容是否找到，不是清盘许可；请保留独立备份。",
        UiLang::En => {
            "A content match is not permission to erase anything; keep independent backups."
        }
    }
}

pub const fn compare_metadata_warning(lang: UiLang) -> &'static str {
    match lang {
        UiLang::Zh => "合并只复制文件内容（不含 ACL、ADS、资源叉或权限等元数据），目录另计。",
        UiLang::En => {
            "Merge copies file content only (no ACLs, ADS, resource forks or permissions); folders are counted separately."
        }
    }
}

pub fn compare_plan_summary(lang: UiLang, plan: &ComparePlanView) -> String {
    match lang {
        UiLang::Zh => format!(
            "输出 {} 个普通文件 + {} 个目录（{} 个输出项）· 需要 {} 字节 · 可用 {} 字节 · 同内容合一 {} 个",
            plan.file_count,
            plan.dir_count,
            plan.output_count,
            plan.bytes,
            plan.free_bytes,
            plan.duplicate_outputs
        ),
        UiLang::En => format!(
            "{} regular files + {} folders ({} outputs) · needs {} bytes · {} bytes free · {} merged duplicates",
            plan.file_count,
            plan.dir_count,
            plan.output_count,
            plan.bytes,
            plan.free_bytes,
            plan.duplicate_outputs
        ),
    }
}

pub fn compare_conflict_summary(lang: UiLang, plan: &ComparePlanView) -> String {
    match lang {
        UiLang::Zh => format!(
            "相同内容合一 {} · 大小写冲突 {} · 同路径内容不同 {} · 改名 {} 条",
            plan.conflicts_of(ComparePlanConflictKind::Identical),
            plan.conflicts_of(ComparePlanConflictKind::Case),
            plan.conflicts_of(ComparePlanConflictKind::Different),
            plan.renamed.len()
        ),
        UiLang::En => format!(
            "{} identical merged · {} case conflicts · {} same-path differences · {} renamed",
            plan.conflicts_of(ComparePlanConflictKind::Identical),
            plan.conflicts_of(ComparePlanConflictKind::Case),
            plan.conflicts_of(ComparePlanConflictKind::Different),
            plan.renamed.len()
        ),
    }
}

pub fn compare_rename_line(lang: UiLang, rename: &ComparePlanRenameView) -> String {
    match lang {
        UiLang::Zh => format!("改名 {} → {}", rename.source, rename.output),
        UiLang::En => format!("Renamed {} → {}", rename.source, rename.output),
    }
}

pub fn compare_conflict_line(lang: UiLang, conflict: &ComparePlanConflictView) -> String {
    let kind = match (lang, conflict.kind) {
        (UiLang::Zh, ComparePlanConflictKind::Identical) => "相同合一",
        (UiLang::Zh, ComparePlanConflictKind::Case) => "大小写冲突",
        (UiLang::Zh, ComparePlanConflictKind::Different) => "内容不同",
        (UiLang::En, ComparePlanConflictKind::Identical) => "identical merge",
        (UiLang::En, ComparePlanConflictKind::Case) => "case conflict",
        (UiLang::En, ComparePlanConflictKind::Different) => "content conflict",
    };
    match lang {
        UiLang::Zh => format!("{kind} {} → {}", conflict.source, conflict.output),
        UiLang::En => format!("{kind} {} → {}", conflict.source, conflict.output),
    }
}

pub const fn compare_unknown_note(lang: UiLang, unknown: CompareUnknown) -> &'static str {
    match (lang, unknown) {
        (UiLang::Zh, CompareUnknown::SameIdentity) => "同一文件身份（硬链接）：不算另一份",
        (UiLang::Zh, CompareUnknown::TargetNotFile) => "同路径目标不是普通文件：无法核实",
        (UiLang::En, CompareUnknown::SameIdentity) => {
            "Same file identity (hard link); not another copy"
        }
        (UiLang::En, CompareUnknown::TargetNotFile) => {
            "Same-path target is not a regular file; cannot verify"
        }
    }
}

pub const fn compare_same_identity_note(lang: UiLang) -> &'static str {
    match lang {
        UiLang::Zh => "同路径条目是同一文件身份（硬链接），未计为副本",
        UiLang::En => {
            "The same-path entry is the same file identity (hard link); not counted as a copy"
        }
    }
}

pub const fn compare_output_hint(lang: UiLang) -> &'static str {
    match lang {
        UiLang::Zh => "全新输出目录（绝对路径）",
        UiLang::En => "Brand-new output folder (absolute path)",
    }
}

pub fn compare_merge_progress(lang: UiLang, done: u64, total: u64) -> String {
    match lang {
        UiLang::Zh => format!("已写入并检查 {done} / {total} 字节"),
        UiLang::En => format!("{done} / {total} bytes written and checked"),
    }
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
