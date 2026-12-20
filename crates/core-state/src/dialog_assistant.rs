//! Pure state machine for the opt-in Windows file-dialog companion.
//!
//! Only standard Open/Save dialogs the user explicitly selects are modelled. The state
//! layer never opens a dialog, never clicks Open/Save, never uploads and never reads the
//! clipboard by itself: every external action is an explicit user request that returns
//! through a token-gated effect.

use super::{Action, AppState, Effect, FocusTarget, PaneId, PreviewBitmap};
use core_model::VfsPath;

/// Number of browse rows shown per page.
pub const ASSISTANT_BROWSE_PAGE_SIZE: usize = 4;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AssistantTab {
    Places,
    Staging,
    Image,
}

impl AssistantTab {
    pub const ALL: [Self; 3] = [Self::Places, Self::Staging, Self::Image];
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AssistantDialogKind {
    Open,
    SaveAs,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AssistantDialogInfo {
    pub window_id: u64,
    pub title: String,
    pub process_name: String,
    pub pid: u32,
    pub kind: AssistantDialogKind,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AssistantPlace {
    pub pane: PaneId,
    pub tab_title: String,
    pub path: VfsPath,
    pub active: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AssistantBrowseFile {
    pub path: String,
    pub name: String,
    pub size: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct AssistantBrowseState {
    pub loading: bool,
    /// Path the list was loaded from, or `None` for the recent-downloads list.
    pub path: Option<String>,
    pub is_recent: bool,
    pub files: Vec<AssistantBrowseFile>,
    pub total: usize,
    pub truncated: bool,
    pub error: Option<String>,
    pub selected_file: Option<usize>,
    pub page: usize,
}

impl AssistantBrowseState {
    pub fn page_count(&self) -> usize {
        self.files.len().div_ceil(ASSISTANT_BROWSE_PAGE_SIZE).max(1)
    }

    pub fn visible_files(&self) -> Vec<usize> {
        let page = self.page.min(self.page_count().saturating_sub(1));
        self.files
            .iter()
            .enumerate()
            .skip(page.saturating_mul(ASSISTANT_BROWSE_PAGE_SIZE))
            .take(ASSISTANT_BROWSE_PAGE_SIZE)
            .map(|(index, _)| index)
            .collect()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AssistantStagedFile {
    pub path: String,
    pub name: String,
    pub size: u64,
    /// `None` means not checked yet (or the check is stale); `Some(false)` means gone.
    pub valid: Option<bool>,
    pub name_clash: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AssistantImagePreview {
    pub token: u64,
    pub width: u32,
    pub height: u32,
    pub preview: PreviewBitmap,
    pub png_len: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AssistantTempPng {
    pub path: String,
    pub name: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DialogAssistantUiState {
    pub enabled: bool,
    pub open: bool,
    pub tab: AssistantTab,
    pub places: Vec<AssistantPlace>,
    pub selected_place: Option<usize>,
    pub browse: AssistantBrowseState,
    pub candidates: Vec<AssistantDialogInfo>,
    pub enumerating: bool,
    pub attached: Option<AssistantDialogInfo>,
    pub attaching: bool,
    pub dialog_pending: bool,
    pub staging: Vec<AssistantStagedFile>,
    pub selected_staged: Option<usize>,
    pub staging_checking: bool,
    pub image_loading: bool,
    pub image_preview: Option<AssistantImagePreview>,
    pub temp_creating: bool,
    pub temp_png: Option<AssistantTempPng>,
    pub error: Option<String>,
    pub notice: Option<String>,
    enumerate_token: u64,
    attach_token: u64,
    dialog_token: u64,
    browse_token: u64,
    staging_token: u64,
    image_token: u64,
    temp_token: u64,
    token_seq: u64,
    quick_target: Option<(u64, u32, u64)>,
}

impl Default for DialogAssistantUiState {
    fn default() -> Self {
        Self {
            enabled: false,
            open: false,
            tab: AssistantTab::Places,
            places: Vec::new(),
            selected_place: None,
            browse: AssistantBrowseState::default(),
            candidates: Vec::new(),
            enumerating: false,
            attached: None,
            attaching: false,
            dialog_pending: false,
            staging: Vec::new(),
            selected_staged: None,
            staging_checking: false,
            image_loading: false,
            image_preview: None,
            temp_creating: false,
            temp_png: None,
            error: None,
            notice: None,
            enumerate_token: 0,
            attach_token: 0,
            dialog_token: 0,
            browse_token: 0,
            staging_token: 0,
            image_token: 0,
            temp_token: 0,
            token_seq: 0,
            quick_target: None,
        }
    }
}

impl DialogAssistantUiState {
    fn next_token(&mut self) -> u64 {
        self.token_seq = self.token_seq.saturating_add(1);
        self.token_seq
    }

    fn quick_target_valid(&self) -> bool {
        self.quick_target.is_some_and(|(id, pid, token)| {
            self.attach_token == token
                && self.attached.as_ref().is_some_and(|d| {
                    d.kind == AssistantDialogKind::Open && d.window_id == id && d.pid == pid
                })
        })
    }

    fn invalidate_all(&mut self) {
        self.quick_target = None;
        self.image_preview = None;
        self.temp_png = None;
        let token = self.next_token();
        self.enumerate_token = token;
        self.attach_token = token;
        self.dialog_token = token;
        self.browse_token = token;
        self.staging_token = token;
        self.image_token = token;
        self.temp_token = token;
        self.enumerating = false;
        self.attaching = false;
        self.dialog_pending = false;
        self.staging_checking = false;
        self.image_loading = false;
        self.temp_creating = false;
        self.browse.loading = false;
    }

    fn recompute_name_clashes(&mut self) {
        let names: Vec<String> = self
            .staging
            .iter()
            .map(|item| item.name.to_lowercase())
            .collect();
        for (index, item) in self.staging.iter_mut().enumerate() {
            item.name_clash = names
                .iter()
                .enumerate()
                .any(|(other, name)| other != index && name == &item.name.to_lowercase());
        }
    }

    fn place_path(&self, index: usize) -> Option<&VfsPath> {
        self.places.get(index).map(|place| &place.path)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AssistantEffect {
    EnumerateDialogs {
        token: u64,
    },
    AttachDialog {
        token: u64,
        window_id: u64,
    },
    LoadDirectory {
        token: u64,
        path: String,
    },
    LoadRecent {
        token: u64,
    },
    RecheckStaging {
        token: u64,
        paths: Vec<String>,
    },
    Navigate {
        token: u64,
        window_id: u64,
        pid: u32,
        path: String,
    },
    FillFileName {
        token: u64,
        window_id: u64,
        pid: u32,
        path: String,
    },
    CopyPath {
        path: String,
    },
    ReadClipboardImage {
        token: u64,
    },
    CreateTempPng {
        token: u64,
        image_token: u64,
    },
    BeginDrag {
        paths: Vec<String>,
    },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AssistantAction {
    Open,
    Close,
    Escape,
    SetEnabled(bool),
    SelectTab(AssistantTab),
    EnumerateDialogs,
    DialogsLoaded {
        token: u64,
        candidates: Vec<AssistantDialogInfo>,
    },
    DialogsFailed {
        token: u64,
        message: String,
    },
    SelectDialog {
        window_id: u64,
    },
    Attached {
        token: u64,
        dialog: AssistantDialogInfo,
    },
    AttachFailed {
        token: u64,
        message: String,
    },
    Detach,
    DialogClosed,
    SelectPlace(usize),
    LoadPlace(usize),
    LoadRecent,
    BrowseLoaded {
        token: u64,
        files: Vec<AssistantBrowseFile>,
        total: usize,
        truncated: bool,
    },
    BrowseFailed {
        token: u64,
        message: String,
    },
    SelectBrowseFile(usize),
    PageBrowse(i32),
    AddSelectedToStaging,
    RemoveStaged(usize),
    ClearStaged,
    SelectStaged(usize),
    RecheckStaged,
    StagingChecked {
        token: u64,
        valid: Vec<bool>,
    },
    NavigateSelectedPlace,
    JumpToPlace(usize),
    QuickImage,
    FillSelectedStaged,
    UseTempPng,
    CopySelectedPlacePath,
    DialogActionDone {
        token: u64,
    },
    DialogActionFailed {
        token: u64,
        message: String,
    },
    PasteImage,
    ImagePreviewReady {
        token: u64,
        width: u32,
        height: u32,
        preview: PreviewBitmap,
        png_len: usize,
    },
    ImagePreviewFailed {
        token: u64,
        message: String,
    },
    GenerateTempPng,
    TempPngCreated {
        token: u64,
        path: String,
        name: String,
    },
    TempPngFailed {
        token: u64,
        message: String,
    },
    DragStaged,
    DragTempPng,
    DiscardImage,
}

impl AppState {
    pub fn dialog_assistant(&self) -> &DialogAssistantUiState {
        &self.dialog_assistant
    }

    pub fn dialog_assistant_open(&self) -> bool {
        self.dialog_assistant.open
    }

    pub fn rebuild_assistant_places(&mut self) {
        let mut places = Vec::new();
        for (pane, pane_state) in [(PaneId::Left, &self.left), (PaneId::Right, &self.right)] {
            for (index, tab) in pane_state.tabs.iter().enumerate() {
                if tab.path.is_virtual() || tab.path.is_archive() {
                    continue;
                }
                places.push(AssistantPlace {
                    pane,
                    tab_title: tab.title.clone(),
                    path: tab.path.clone(),
                    active: index == pane_state.active_tab,
                });
            }
        }
        // Both visible panes get priority over inactive tabs.
        places.sort_by_key(|p| !p.active);
        let selected_path = self
            .dialog_assistant
            .selected_place
            .and_then(|i| self.dialog_assistant.place_path(i))
            .cloned();
        let mut seen = std::collections::HashSet::new();
        places.retain(|place| seen.insert(place.path.as_canonical_string()));
        self.dialog_assistant.selected_place = places
            .iter()
            .position(|place| Some(&place.path) == selected_path.as_ref());
        self.dialog_assistant.places = places;
        let selected = self.dialog_assistant.selected_place;
        if selected.is_some_and(|index| index >= self.dialog_assistant.places.len()) {
            self.dialog_assistant.selected_place = None;
        }
    }

    pub(crate) fn dispatch_assistant_action(&mut self, action: Action) -> Vec<Effect> {
        let Action::Assistant(action) = action else {
            return Vec::new();
        };
        let mut effects = Vec::new();
        let gate = !matches!(
            action,
            AssistantAction::Open
                | AssistantAction::Close
                | AssistantAction::Escape
                | AssistantAction::SetEnabled(_)
                | AssistantAction::SelectTab(_)
        );
        if gate && (!self.dialog_assistant.open || !self.dialog_assistant.enabled) {
            return effects;
        }
        match action {
            AssistantAction::Open => {
                if self.compare.as_ref().is_some_and(|ui| ui.phase.is_busy()) {
                    return effects;
                }
                self.clear_transient_overlays();
                self.pending_delete = None;
                self.compare = None;
                self.history = None;
                self.focus = FocusTarget::ModalDialog;
                self.dialog_assistant.open = true;
                self.dialog_assistant.error = None;
                self.dialog_assistant.notice = None;
                self.rebuild_assistant_places();
                effects.push(Effect::InvalidateUi);
            }
            AssistantAction::Close | AssistantAction::Escape => {
                if !self.dialog_assistant.open {
                    return effects;
                }
                self.dialog_assistant.open = false;
                self.dialog_assistant.attached = None;
                self.dialog_assistant.candidates.clear();
                self.dialog_assistant.error = None;
                self.dialog_assistant.notice = None;
                self.dialog_assistant.invalidate_all();
                self.focus = FocusTarget::FileList(self.active_pane);
                effects.push(Effect::InvalidateUi);
            }
            AssistantAction::SetEnabled(enabled) => {
                if self.dialog_assistant.enabled == enabled {
                    return effects;
                }
                self.dialog_assistant.enabled = enabled;
                self.dialog_assistant.error = None;
                self.dialog_assistant.notice = None;
                if enabled {
                    self.rebuild_assistant_places();
                } else {
                    self.dialog_assistant.candidates.clear();
                    self.dialog_assistant.attached = None;
                    self.dialog_assistant.invalidate_all();
                }
                effects.push(Effect::InvalidateUi);
            }
            AssistantAction::SelectTab(tab) => {
                self.dialog_assistant.tab = tab;
                effects.push(Effect::InvalidateUi);
            }
            AssistantAction::EnumerateDialogs => {
                self.dialog_assistant.candidates.clear();
                let token = self.dialog_assistant.next_token();
                self.dialog_assistant.enumerate_token = token;
                self.dialog_assistant.enumerating = true;
                self.dialog_assistant.error = None;
                self.dialog_assistant.notice = None;
                effects.push(Effect::Assistant(AssistantEffect::EnumerateDialogs {
                    token,
                }));
                effects.push(Effect::InvalidateUi);
            }
            AssistantAction::DialogsLoaded { token, candidates } => {
                if token != self.dialog_assistant.enumerate_token
                    || !self.dialog_assistant.enumerating
                {
                    return effects;
                }
                self.dialog_assistant.enumerating = false;
                self.dialog_assistant.candidates = candidates;
                if let Some(attached) = self.dialog_assistant.attached.clone() {
                    if !self
                        .dialog_assistant
                        .candidates
                        .iter()
                        .any(|candidate| candidate.window_id == attached.window_id)
                    {
                        self.dialog_assistant.attached = None;
                        self.dialog_assistant.notice =
                            Some("The attached dialog is no longer listed.".into());
                    }
                }
                effects.push(Effect::InvalidateUi);
            }
            AssistantAction::DialogsFailed { token, message } => {
                if token != self.dialog_assistant.enumerate_token
                    || !self.dialog_assistant.enumerating
                {
                    return effects;
                }
                self.dialog_assistant.enumerating = false;
                self.dialog_assistant.error = Some(message);
                effects.push(Effect::InvalidateUi);
            }
            AssistantAction::SelectDialog { window_id } => {
                self.dialog_assistant.quick_target = None;
                let Some(candidate) = self
                    .dialog_assistant
                    .candidates
                    .iter()
                    .find(|candidate| candidate.window_id == window_id)
                    .cloned()
                else {
                    self.dialog_assistant.error =
                        Some("Select a dialog from the current candidate list first.".into());
                    effects.push(Effect::InvalidateUi);
                    return effects;
                };
                self.dialog_assistant.attached = None;
                self.dialog_assistant.dialog_pending = false;
                let token = self.dialog_assistant.next_token();
                self.dialog_assistant.attach_token = token;
                self.dialog_assistant.dialog_token = token;
                self.dialog_assistant.attaching = true;
                self.dialog_assistant.error = None;
                self.dialog_assistant.notice = None;
                effects.push(Effect::Assistant(AssistantEffect::AttachDialog {
                    token,
                    window_id: candidate.window_id,
                }));
                effects.push(Effect::InvalidateUi);
            }
            AssistantAction::Attached { token, dialog } => {
                if token != self.dialog_assistant.attach_token || !self.dialog_assistant.attaching {
                    return effects;
                }
                self.dialog_assistant.attaching = false;
                self.dialog_assistant.attached = Some(dialog);
                self.dialog_assistant.error = None;
                effects.push(Effect::InvalidateUi);
            }
            AssistantAction::AttachFailed { token, message } => {
                if token != self.dialog_assistant.attach_token || !self.dialog_assistant.attaching {
                    return effects;
                }
                self.dialog_assistant.attaching = false;
                self.dialog_assistant.attached = None;
                self.dialog_assistant.error = Some(message);
                effects.push(Effect::InvalidateUi);
            }
            AssistantAction::Detach => {
                self.dialog_assistant.quick_target = None;
                self.dialog_assistant.attached = None;
                self.dialog_assistant.attaching = false;
                self.dialog_assistant.dialog_pending = false;
                let token = self.dialog_assistant.next_token();
                self.dialog_assistant.attach_token = token;
                self.dialog_assistant.dialog_token = token;
                effects.push(Effect::InvalidateUi);
            }
            AssistantAction::DialogClosed => {
                self.dialog_assistant.quick_target = None;
                if self.dialog_assistant.attached.is_none() {
                    return effects;
                }
                let token = self.dialog_assistant.next_token();
                self.dialog_assistant.attach_token = token;
                self.dialog_assistant.dialog_token = token;
                self.dialog_assistant.attached = None;
                self.dialog_assistant.attaching = false;
                self.dialog_assistant.dialog_pending = false;
                self.dialog_assistant.error = Some(
                    "The selected dialog closed. Copy the folder path or select a new dialog."
                        .into(),
                );
                effects.push(Effect::InvalidateUi);
            }
            AssistantAction::SelectPlace(index) => {
                if index < self.dialog_assistant.places.len() {
                    self.dialog_assistant.selected_place = Some(index);
                    effects.push(Effect::InvalidateUi);
                }
            }
            AssistantAction::LoadPlace(index) => {
                let Some(place) = self.dialog_assistant.places.get(index).cloned() else {
                    return effects;
                };
                let token = self.dialog_assistant.next_token();
                self.dialog_assistant.browse_token = token;
                self.dialog_assistant.selected_place = Some(index);
                self.dialog_assistant.browse = AssistantBrowseState {
                    loading: true,
                    path: Some(place.path.as_canonical_string()),
                    ..AssistantBrowseState::default()
                };
                self.dialog_assistant.error = None;
                self.dialog_assistant.notice = None;
                effects.push(Effect::Assistant(AssistantEffect::LoadDirectory {
                    token,
                    path: place.path.as_canonical_string(),
                }));
                effects.push(Effect::InvalidateUi);
            }
            AssistantAction::LoadRecent => {
                let token = self.dialog_assistant.next_token();
                self.dialog_assistant.browse_token = token;
                self.dialog_assistant.browse = AssistantBrowseState {
                    loading: true,
                    path: None,
                    is_recent: true,
                    ..AssistantBrowseState::default()
                };
                self.dialog_assistant.error = None;
                self.dialog_assistant.notice = None;
                effects.push(Effect::Assistant(AssistantEffect::LoadRecent { token }));
                effects.push(Effect::InvalidateUi);
            }
            AssistantAction::BrowseLoaded {
                token,
                files,
                total,
                truncated,
            } => {
                if token != self.dialog_assistant.browse_token
                    || !self.dialog_assistant.browse.loading
                {
                    return effects;
                }
                self.dialog_assistant.browse.loading = false;
                self.dialog_assistant.browse.files = files;
                self.dialog_assistant.browse.total = total;
                self.dialog_assistant.browse.truncated = truncated;
                self.dialog_assistant.browse.selected_file = None;
                self.dialog_assistant.browse.page = 0;
                self.dialog_assistant.browse.error = None;
                effects.push(Effect::InvalidateUi);
            }
            AssistantAction::BrowseFailed { token, message } => {
                if token != self.dialog_assistant.browse_token
                    || !self.dialog_assistant.browse.loading
                {
                    return effects;
                }
                self.dialog_assistant.browse.loading = false;
                self.dialog_assistant.browse.error = Some(message);
                effects.push(Effect::InvalidateUi);
            }
            AssistantAction::SelectBrowseFile(index) => {
                if index < self.dialog_assistant.browse.files.len() {
                    self.dialog_assistant.browse.selected_file = Some(index);
                    effects.push(Effect::InvalidateUi);
                }
            }
            AssistantAction::PageBrowse(delta) => {
                let count = self.dialog_assistant.browse.page_count();
                let page = self.dialog_assistant.browse.page;
                let next = if delta < 0 {
                    page.saturating_sub(delta.unsigned_abs() as usize)
                } else {
                    page.saturating_add(delta as usize)
                }
                .min(count.saturating_sub(1));
                self.dialog_assistant.browse.page = next;
                self.dialog_assistant.browse.selected_file = None;
                effects.push(Effect::InvalidateUi);
            }
            AssistantAction::AddSelectedToStaging => {
                let Some(index) = self.dialog_assistant.browse.selected_file else {
                    return effects;
                };
                let Some(file) = self.dialog_assistant.browse.files.get(index).cloned() else {
                    return effects;
                };
                if self
                    .dialog_assistant
                    .staging
                    .iter()
                    .any(|item| item.path == file.path)
                {
                    self.dialog_assistant.notice = Some("That path is already staged.".into());
                    effects.push(Effect::InvalidateUi);
                    return effects;
                }
                self.dialog_assistant.staging.push(AssistantStagedFile {
                    path: file.path,
                    name: file.name,
                    size: file.size,
                    valid: None,
                    name_clash: false,
                });
                self.dialog_assistant.recompute_name_clashes();
                self.dialog_assistant.selected_staged =
                    Some(self.dialog_assistant.staging.len().saturating_sub(1));
                let token = self.dialog_assistant.next_token();
                self.dialog_assistant.staging_token = token;
                self.dialog_assistant.staging_checking = false;
                self.dialog_assistant.notice = None;
                effects.push(Effect::InvalidateUi);
            }
            AssistantAction::RemoveStaged(index) => {
                if index >= self.dialog_assistant.staging.len() {
                    return effects;
                }
                self.dialog_assistant.staging.remove(index);
                self.dialog_assistant.selected_staged = match self.dialog_assistant.selected_staged
                {
                    Some(selected) if selected == index => None,
                    Some(selected) if selected > index => Some(selected - 1),
                    other => other,
                };
                self.dialog_assistant.recompute_name_clashes();
                let token = self.dialog_assistant.next_token();
                self.dialog_assistant.staging_token = token;
                self.dialog_assistant.staging_checking = false;
                effects.push(Effect::InvalidateUi);
            }
            AssistantAction::ClearStaged => {
                self.dialog_assistant.staging.clear();
                self.dialog_assistant.selected_staged = None;
                let token = self.dialog_assistant.next_token();
                self.dialog_assistant.staging_token = token;
                self.dialog_assistant.staging_checking = false;
                self.dialog_assistant.notice = None;
                effects.push(Effect::InvalidateUi);
            }
            AssistantAction::SelectStaged(index) => {
                if index < self.dialog_assistant.staging.len() {
                    self.dialog_assistant.selected_staged = Some(index);
                    effects.push(Effect::InvalidateUi);
                }
            }
            AssistantAction::RecheckStaged => {
                if self.dialog_assistant.staging.is_empty() {
                    return effects;
                }
                let token = self.dialog_assistant.next_token();
                self.dialog_assistant.staging_token = token;
                self.dialog_assistant.staging_checking = true;
                for item in &mut self.dialog_assistant.staging {
                    item.valid = None;
                }
                effects.push(Effect::Assistant(AssistantEffect::RecheckStaging {
                    token,
                    paths: self
                        .dialog_assistant
                        .staging
                        .iter()
                        .map(|item| item.path.clone())
                        .collect(),
                }));
                effects.push(Effect::InvalidateUi);
            }
            AssistantAction::StagingChecked { token, valid } => {
                if token != self.dialog_assistant.staging_token
                    || !self.dialog_assistant.staging_checking
                    || valid.len() != self.dialog_assistant.staging.len()
                {
                    return effects;
                }
                for (item, state) in self.dialog_assistant.staging.iter_mut().zip(valid) {
                    item.valid = Some(state);
                }
                self.dialog_assistant.staging_checking = false;
                effects.push(Effect::InvalidateUi);
            }
            AssistantAction::JumpToPlace(index) => {
                if index >= self.dialog_assistant.places.len()
                    || self.dialog_assistant.dialog_pending
                    || self.dialog_assistant.quick_target.is_some()
                    || self.dialog_assistant.attached.is_none()
                {
                    return effects;
                }
                self.dialog_assistant.selected_place = Some(index);
                return self.dispatch(Action::Assistant(AssistantAction::NavigateSelectedPlace));
            }
            AssistantAction::NavigateSelectedPlace => {
                if self.dialog_assistant.dialog_pending
                    || self.dialog_assistant.quick_target.is_some()
                {
                    return effects;
                }
                let Some(attached) = self.dialog_assistant.attached.clone() else {
                    self.dialog_assistant.error =
                        Some("Select and attach a standard file dialog before navigating.".into());
                    effects.push(Effect::InvalidateUi);
                    return effects;
                };
                let Some(index) = self.dialog_assistant.selected_place else {
                    self.dialog_assistant.error = Some("Select a folder first.".into());
                    effects.push(Effect::InvalidateUi);
                    return effects;
                };
                let Some(path) = self
                    .dialog_assistant
                    .place_path(index)
                    .map(VfsPath::as_canonical_string)
                else {
                    return effects;
                };
                let token = self.dialog_assistant.next_token();
                self.dialog_assistant.dialog_token = token;
                self.dialog_assistant.dialog_pending = true;
                self.dialog_assistant.error = None;
                self.dialog_assistant.notice = None;
                effects.push(Effect::Assistant(AssistantEffect::Navigate {
                    token,
                    window_id: attached.window_id,
                    pid: attached.pid,
                    path,
                }));
                effects.push(Effect::InvalidateUi);
            }
            AssistantAction::FillSelectedStaged => {
                if (self.dialog_assistant.dialog_pending
                    || self.dialog_assistant.quick_target.is_some())
                    && self
                        .dialog_assistant
                        .attached
                        .as_ref()
                        .is_some_and(|d| d.kind == AssistantDialogKind::Open)
                {
                    return effects;
                }
                self.assistant_fill_selected_file(&mut effects);
            }
            AssistantAction::UseTempPng => {
                if self.dialog_assistant.dialog_pending
                    || self.dialog_assistant.quick_target.is_some()
                {
                    return effects;
                }
                let Some(attached) = self.dialog_assistant.attached.clone() else {
                    self.dialog_assistant.error =
                        Some("Select and attach an Open dialog before filling a filename.".into());
                    effects.push(Effect::InvalidateUi);
                    return effects;
                };
                if attached.kind != AssistantDialogKind::Open {
                    self.dialog_assistant.error = Some(
                        "Save As only navigates to a folder; it never changes the filename.".into(),
                    );
                    effects.push(Effect::InvalidateUi);
                    return effects;
                }
                let Some(temp) = self.dialog_assistant.temp_png.clone() else {
                    return effects;
                };
                let token = self.dialog_assistant.next_token();
                self.dialog_assistant.dialog_token = token;
                self.dialog_assistant.dialog_pending = true;
                self.dialog_assistant.error = None;
                self.dialog_assistant.notice = None;
                effects.push(Effect::Assistant(AssistantEffect::FillFileName {
                    token,
                    window_id: attached.window_id,
                    pid: attached.pid,
                    path: temp.path,
                }));
                effects.push(Effect::InvalidateUi);
            }
            AssistantAction::CopySelectedPlacePath => {
                let Some(index) = self.dialog_assistant.selected_place else {
                    self.dialog_assistant.error = Some("Select a folder first.".into());
                    effects.push(Effect::InvalidateUi);
                    return effects;
                };
                if let Some(path) = self
                    .dialog_assistant
                    .place_path(index)
                    .map(VfsPath::as_canonical_string)
                {
                    effects.push(Effect::Assistant(AssistantEffect::CopyPath { path }));
                    self.dialog_assistant.notice =
                        Some("Copied the folder path. Paste it into the dialog yourself.".into());
                    effects.push(Effect::InvalidateUi);
                }
            }
            AssistantAction::DialogActionDone { token } => {
                if token != self.dialog_assistant.dialog_token
                    || !self.dialog_assistant.dialog_pending
                {
                    return effects;
                }
                self.dialog_assistant.dialog_pending = false;
                self.dialog_assistant.notice = Some("Please confirm Open/Save yourself.".into());
                effects.push(Effect::InvalidateUi);
            }
            AssistantAction::DialogActionFailed { token, message } => {
                if token != self.dialog_assistant.dialog_token
                    || !self.dialog_assistant.dialog_pending
                {
                    return effects;
                }
                self.dialog_assistant.dialog_pending = false;
                self.dialog_assistant.attached = None;
                self.dialog_assistant.error = Some(message);
                effects.push(Effect::InvalidateUi);
            }
            AssistantAction::QuickImage => {
                let ui = &self.dialog_assistant;
                if ui.dialog_pending || ui.attaching || ui.image_loading || ui.temp_creating {
                    return effects;
                }
                let Some(dialog) = ui
                    .attached
                    .as_ref()
                    .filter(|d| d.kind == AssistantDialogKind::Open)
                else {
                    return effects;
                };
                let target = (dialog.window_id, dialog.pid, ui.attach_token);
                let effects = self.dispatch(Action::Assistant(AssistantAction::PasteImage));
                self.dialog_assistant.quick_target = Some(target);
                return effects;
            }
            AssistantAction::PasteImage => {
                self.dialog_assistant.quick_target = None;
                self.dialog_assistant.image_preview = None;
                self.dialog_assistant.temp_png = None;
                self.dialog_assistant.temp_creating = false;
                let token = self.dialog_assistant.next_token();
                self.dialog_assistant.image_token = token;
                self.dialog_assistant.image_loading = true;
                self.dialog_assistant.error = None;
                self.dialog_assistant.notice = None;
                effects.push(Effect::Assistant(AssistantEffect::ReadClipboardImage {
                    token,
                }));
                effects.push(Effect::InvalidateUi);
            }
            AssistantAction::ImagePreviewReady {
                token,
                width,
                height,
                preview,
                png_len,
            } => {
                if token != self.dialog_assistant.image_token
                    || !self.dialog_assistant.image_loading
                {
                    return effects;
                }
                self.dialog_assistant.image_loading = false;
                self.dialog_assistant.image_preview = Some(AssistantImagePreview {
                    token,
                    width,
                    height,
                    preview,
                    png_len,
                });
                if self.dialog_assistant.quick_target_valid() {
                    return self.dispatch(Action::Assistant(AssistantAction::GenerateTempPng));
                }
                self.dialog_assistant.quick_target = None;
                effects.push(Effect::InvalidateUi);
            }
            AssistantAction::ImagePreviewFailed { token, message } => {
                if token != self.dialog_assistant.image_token
                    || !self.dialog_assistant.image_loading
                {
                    return effects;
                }
                self.dialog_assistant.image_loading = false;
                self.dialog_assistant.image_preview = None;
                self.dialog_assistant.quick_target = None;
                self.dialog_assistant.error = Some(message);
                effects.push(Effect::InvalidateUi);
            }
            AssistantAction::GenerateTempPng => {
                if self.dialog_assistant.temp_creating {
                    return effects;
                }
                let Some(preview) = self.dialog_assistant.image_preview.clone() else {
                    return effects;
                };
                let token = self.dialog_assistant.next_token();
                self.dialog_assistant.temp_token = token;
                self.dialog_assistant.temp_creating = true;
                self.dialog_assistant.error = None;
                self.dialog_assistant.notice = None;
                effects.push(Effect::Assistant(AssistantEffect::CreateTempPng {
                    token,
                    image_token: preview.token,
                }));
                effects.push(Effect::InvalidateUi);
            }
            AssistantAction::TempPngCreated { token, path, name } => {
                if token != self.dialog_assistant.temp_token || !self.dialog_assistant.temp_creating
                {
                    return effects;
                }
                self.dialog_assistant.temp_creating = false;
                self.dialog_assistant.temp_png = Some(AssistantTempPng { path, name });
                let fill = self.dialog_assistant.quick_target_valid();
                self.dialog_assistant.quick_target = None;
                if fill && !self.dialog_assistant.dialog_pending {
                    return self.dispatch(Action::Assistant(AssistantAction::UseTempPng));
                }
                effects.push(Effect::InvalidateUi);
            }
            AssistantAction::TempPngFailed { token, message } => {
                if token != self.dialog_assistant.temp_token || !self.dialog_assistant.temp_creating
                {
                    return effects;
                }
                self.dialog_assistant.temp_creating = false;
                self.dialog_assistant.quick_target = None;
                self.dialog_assistant.error = Some(message);
                effects.push(Effect::InvalidateUi);
            }
            AssistantAction::DragStaged => {
                let paths: Vec<String> = self
                    .dialog_assistant
                    .staging
                    .iter()
                    .filter(|item| item.valid != Some(false))
                    .map(|item| item.path.clone())
                    .collect();
                if paths.is_empty() {
                    self.dialog_assistant.error = Some("No staged file can be dragged.".into());
                    effects.push(Effect::InvalidateUi);
                    return effects;
                }
                effects.push(Effect::Assistant(AssistantEffect::BeginDrag { paths }));
            }
            AssistantAction::DragTempPng => {
                let Some(temp) = self.dialog_assistant.temp_png.clone() else {
                    return effects;
                };
                effects.push(Effect::Assistant(AssistantEffect::BeginDrag {
                    paths: vec![temp.path],
                }));
            }
            AssistantAction::DiscardImage => {
                self.dialog_assistant.quick_target = None;
                self.dialog_assistant.image_preview = None;
                self.dialog_assistant.temp_png = None;
                self.dialog_assistant.image_loading = false;
                self.dialog_assistant.temp_creating = false;
                let token = self.dialog_assistant.next_token();
                self.dialog_assistant.image_token = token;
                self.dialog_assistant.temp_token = token;
                self.dialog_assistant.error = None;
                self.dialog_assistant.notice = None;
                effects.push(Effect::InvalidateUi);
            }
        }
        effects
    }

    fn assistant_fill_selected_file(&mut self, effects: &mut Vec<Effect>) {
        let Some(attached) = self.dialog_assistant.attached.clone() else {
            self.dialog_assistant.error =
                Some("Select and attach an Open dialog before filling a filename.".into());
            effects.push(Effect::InvalidateUi);
            return;
        };
        if attached.kind != AssistantDialogKind::Open {
            self.dialog_assistant.error =
                Some("Save As only navigates to a folder; it never changes the filename.".into());
            effects.push(Effect::InvalidateUi);
            return;
        }
        let Some(index) = self.dialog_assistant.selected_staged else {
            self.dialog_assistant.error = Some("Select a staged file first.".into());
            effects.push(Effect::InvalidateUi);
            return;
        };
        let Some(file) = self.dialog_assistant.staging.get(index).cloned() else {
            return;
        };
        if file.valid == Some(false) {
            self.dialog_assistant.error =
                Some("The staged path no longer exists; recheck it.".into());
            effects.push(Effect::InvalidateUi);
            return;
        }
        let token = self.dialog_assistant.next_token();
        self.dialog_assistant.dialog_token = token;
        self.dialog_assistant.dialog_pending = true;
        self.dialog_assistant.error = None;
        self.dialog_assistant.notice = None;
        effects.push(Effect::Assistant(AssistantEffect::FillFileName {
            token,
            window_id: attached.window_id,
            pid: attached.pid,
            path: file.path,
        }));
        effects.push(Effect::InvalidateUi);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core_model::VfsPath;
    use std::sync::Arc;

    type TestResult = Result<(), Box<dyn std::error::Error>>;

    fn fresh_state() -> AppState {
        let (state, _) = AppState::new(
            VfsPath::from_raw("C:/Left/工作"),
            VfsPath::from_raw("C:/Right"),
            None,
        );
        state
    }

    fn dispatch(state: &mut AppState, action: AssistantAction) -> Vec<Effect> {
        state.dispatch(Action::Assistant(action))
    }

    fn enumerate_token(effects: &[Effect]) -> u64 {
        effects
            .iter()
            .find_map(|effect| match effect {
                Effect::Assistant(AssistantEffect::EnumerateDialogs { token }) => Some(*token),
                _ => None,
            })
            .unwrap_or(0)
    }

    fn attach_token(effects: &[Effect]) -> u64 {
        effects
            .iter()
            .find_map(|effect| match effect {
                Effect::Assistant(AssistantEffect::AttachDialog { token, .. }) => Some(*token),
                _ => None,
            })
            .unwrap_or(0)
    }

    fn info(window_id: u64, kind: AssistantDialogKind) -> AssistantDialogInfo {
        AssistantDialogInfo {
            window_id,
            title: "另存为".into(),
            process_name: "notepad.exe".into(),
            pid: 4242,
            kind,
        }
    }

    fn active_state(
        kind: AssistantDialogKind,
        window_id: u64,
    ) -> Result<AppState, Box<dyn std::error::Error>> {
        let mut state = fresh_state();
        dispatch(&mut state, AssistantAction::Open);
        dispatch(&mut state, AssistantAction::SetEnabled(true));
        let effects = dispatch(&mut state, AssistantAction::EnumerateDialogs);
        let token = enumerate_token(&effects);
        if token == 0 {
            return Err(std::io::Error::other("no enumerate effect").into());
        }
        dispatch(
            &mut state,
            AssistantAction::DialogsLoaded {
                token,
                candidates: vec![info(window_id, kind)],
            },
        );
        let effects = dispatch(&mut state, AssistantAction::SelectDialog { window_id });
        let token = attach_token(&effects);
        if token == 0 {
            return Err(std::io::Error::other("no attach effect").into());
        }
        dispatch(
            &mut state,
            AssistantAction::Attached {
                token,
                dialog: info(window_id, kind),
            },
        );
        Ok(state)
    }

    #[test]
    fn default_off_gate_and_disable_clears_attached_dialog() -> TestResult {
        let mut state = fresh_state();
        assert!(!state.dialog_assistant().enabled);
        assert!(!state.dialog_assistant_open());
        dispatch(&mut state, AssistantAction::Open);
        assert!(state.dialog_assistant_open());
        assert_eq!(state.focus, FocusTarget::ModalDialog);
        assert_eq!(state.dialog_assistant().places.len(), 2);
        let effects = dispatch(&mut state, AssistantAction::EnumerateDialogs);
        assert!(!effects
            .iter()
            .any(|effect| matches!(effect, Effect::Assistant(_))));
        dispatch(&mut state, AssistantAction::SetEnabled(true));
        assert!(state.dialog_assistant().enabled);
        let effects = dispatch(&mut state, AssistantAction::EnumerateDialogs);
        let token = enumerate_token(&effects);
        dispatch(
            &mut state,
            AssistantAction::DialogsLoaded {
                token,
                candidates: vec![info(11, AssistantDialogKind::SaveAs)],
            },
        );
        let effects = dispatch(&mut state, AssistantAction::SelectDialog { window_id: 11 });
        dispatch(
            &mut state,
            AssistantAction::Attached {
                token: attach_token(&effects),
                dialog: info(11, AssistantDialogKind::SaveAs),
            },
        );
        assert!(state.dialog_assistant().attached.is_some());

        dispatch(&mut state, AssistantAction::SetEnabled(false));
        assert!(!state.dialog_assistant().enabled);
        assert!(state.dialog_assistant().attached.is_none());
        assert!(state.dialog_assistant().candidates.is_empty());
        let effects = dispatch(&mut state, AssistantAction::EnumerateDialogs);
        assert!(!effects
            .iter()
            .any(|effect| matches!(effect, Effect::Assistant(_))));
        dispatch(&mut state, AssistantAction::SetEnabled(true));
        assert!(state.dialog_assistant().attached.is_none());
        let effects = dispatch(&mut state, AssistantAction::Close);
        assert!(effects.contains(&Effect::InvalidateUi));
        assert!(!state.dialog_assistant_open());
        assert_eq!(state.focus, FocusTarget::FileList(PaneId::Left));
        Ok(())
    }

    #[test]
    fn stale_enumeration_attach_and_dialog_action_replies_are_ignored() -> TestResult {
        let mut state = fresh_state();
        dispatch(&mut state, AssistantAction::Open);
        dispatch(&mut state, AssistantAction::SetEnabled(true));
        let effects = dispatch(&mut state, AssistantAction::EnumerateDialogs);
        let first = enumerate_token(&effects);
        let effects = dispatch(&mut state, AssistantAction::EnumerateDialogs);
        let second = enumerate_token(&effects);
        assert!(second > first);
        dispatch(
            &mut state,
            AssistantAction::DialogsLoaded {
                token: first,
                candidates: vec![info(1, AssistantDialogKind::Open)],
            },
        );
        assert!(state.dialog_assistant().candidates.is_empty());
        dispatch(
            &mut state,
            AssistantAction::DialogsLoaded {
                token: second,
                candidates: vec![info(2, AssistantDialogKind::Open)],
            },
        );
        assert_eq!(state.dialog_assistant().candidates.len(), 1);

        let effects = dispatch(&mut state, AssistantAction::SelectDialog { window_id: 2 });
        let attach = attach_token(&effects);
        dispatch(
            &mut state,
            AssistantAction::Attached {
                token: attach.saturating_add(1),
                dialog: info(2, AssistantDialogKind::Open),
            },
        );
        assert!(state.dialog_assistant().attached.is_none());
        dispatch(
            &mut state,
            AssistantAction::Attached {
                token: attach,
                dialog: info(2, AssistantDialogKind::Open),
            },
        );
        let Some(attached) = state.dialog_assistant().attached.clone() else {
            return Err(std::io::Error::other("expected attachment").into());
        };
        assert_eq!(attached.window_id, 2);
        assert_eq!(attached.kind, AssistantDialogKind::Open);
        dispatch(&mut state, AssistantAction::SelectPlace(0));
        let effects = dispatch(&mut state, AssistantAction::NavigateSelectedPlace);
        let nav_token = effects
            .iter()
            .find_map(|effect| match effect {
                Effect::Assistant(AssistantEffect::Navigate { token, .. }) => Some(*token),
                _ => None,
            })
            .ok_or_else(|| std::io::Error::other("no navigate effect"))?;
        dispatch(
            &mut state,
            AssistantAction::DialogActionFailed {
                token: nav_token.saturating_add(1),
                message: "wrong generation".into(),
            },
        );
        assert!(state.dialog_assistant().attached.is_some());
        assert!(state.dialog_assistant().dialog_pending);
        dispatch(
            &mut state,
            AssistantAction::DialogActionFailed {
                token: nav_token,
                message: "focus changed".into(),
            },
        );
        assert!(state.dialog_assistant().attached.is_none());
        assert!(!state.dialog_assistant().dialog_pending);
        assert_eq!(
            state.dialog_assistant().error.as_deref(),
            Some("focus changed")
        );
        // A detached dialog does not accept navigation until it is selected again.
        let effects = dispatch(&mut state, AssistantAction::NavigateSelectedPlace);
        assert!(!effects
            .iter()
            .any(|effect| matches!(effect, Effect::Assistant(AssistantEffect::Navigate { .. }))));
        Ok(())
    }

    #[test]
    fn save_as_only_navigates_and_open_dialog_allows_one_file_fill() -> TestResult {
        let mut save_as = active_state(AssistantDialogKind::SaveAs, 7)?;
        dispatch(&mut save_as, AssistantAction::SelectPlace(0));
        let effects = dispatch(&mut save_as, AssistantAction::NavigateSelectedPlace);
        let path = effects
            .iter()
            .find_map(|effect| match effect {
                Effect::Assistant(AssistantEffect::Navigate { path, .. }) => Some(path.clone()),
                _ => None,
            })
            .ok_or_else(|| std::io::Error::other("missing navigate effect"))?;
        assert_eq!(path, "C:/Left/工作");
        assert!(save_as.dialog_assistant().dialog_pending);
        // Fill is rejected for Save As before any staged selection is considered.
        let effects = dispatch(&mut save_as, AssistantAction::FillSelectedStaged);
        assert!(!effects.iter().any(|effect| matches!(
            effect,
            Effect::Assistant(AssistantEffect::FillFileName { .. })
        )));
        assert!(save_as
            .dialog_assistant()
            .error
            .as_deref()
            .is_some_and(|message| message.contains("Save As only navigates")));

        let mut open = active_state(AssistantDialogKind::Open, 8)?;
        // Seed one staged file directly through public browse actions.
        let effects = dispatch(&mut open, AssistantAction::LoadPlace(0));
        let browse_token = effects
            .iter()
            .find_map(|effect| match effect {
                Effect::Assistant(AssistantEffect::LoadDirectory { token, .. }) => Some(*token),
                _ => None,
            })
            .ok_or_else(|| std::io::Error::other("no browse effect"))?;
        dispatch(
            &mut open,
            AssistantAction::BrowseLoaded {
                token: browse_token,
                files: vec![AssistantBrowseFile {
                    path: "C:/Left/工作/one.txt".into(),
                    name: "one.txt".into(),
                    size: 5,
                }],
                total: 1,
                truncated: false,
            },
        );
        dispatch(&mut open, AssistantAction::SelectBrowseFile(0));
        dispatch(&mut open, AssistantAction::AddSelectedToStaging);
        dispatch(&mut open, AssistantAction::SelectStaged(0));
        let effects = dispatch(&mut open, AssistantAction::FillSelectedStaged);
        let (token, fill_path, pid) = effects
            .iter()
            .find_map(|effect| match effect {
                Effect::Assistant(AssistantEffect::FillFileName {
                    token, pid, path, ..
                }) => Some((*token, path.clone(), *pid)),
                _ => None,
            })
            .ok_or_else(|| std::io::Error::other("missing fill effect"))?;
        assert_eq!(fill_path, "C:/Left/工作/one.txt");
        assert_eq!(pid, 4242);
        // Completion only clears the pending flag; it does not auto-confirm the dialog.
        dispatch(&mut open, AssistantAction::DialogActionDone { token });
        assert!(!open.dialog_assistant().dialog_pending);
        assert!(open.dialog_assistant().attached.is_some());
        assert!(open
            .dialog_assistant()
            .notice
            .as_deref()
            .is_some_and(|message| message.contains("confirm Open/Save yourself")));
        Ok(())
    }

    #[test]
    fn browse_paging_dedup_same_name_and_staging_recheck() -> TestResult {
        let mut state = fresh_state();
        dispatch(&mut state, AssistantAction::Open);
        dispatch(&mut state, AssistantAction::SetEnabled(true));
        let effects = dispatch(&mut state, AssistantAction::SelectTab(AssistantTab::Places));
        assert!(effects.contains(&Effect::InvalidateUi));
        let effects = dispatch(&mut state, AssistantAction::LoadPlace(0));
        let token = effects
            .iter()
            .find_map(|effect| match effect {
                Effect::Assistant(AssistantEffect::LoadDirectory { token, path }) => {
                    Some((*token, path.clone()))
                }
                _ => None,
            })
            .ok_or_else(|| std::io::Error::other("missing load effect"))?;
        assert_eq!(token.1, "C:/Left/工作");
        let files: Vec<AssistantBrowseFile> = (0..10)
            .map(|index| AssistantBrowseFile {
                path: if index == 1 {
                    "C:/Left/工作/另一处/f0.txt".into()
                } else {
                    format!("C:/Left/工作/f{index}.txt")
                },
                name: if index == 1 {
                    "f0.txt".into()
                } else {
                    format!("f{index}.txt")
                },
                size: 10,
            })
            .collect();
        dispatch(
            &mut state,
            AssistantAction::BrowseLoaded {
                token: token.0,
                files,
                total: 12,
                truncated: true,
            },
        );
        {
            let browse = &state.dialog_assistant().browse;
            assert_eq!(browse.files.len(), 10);
            assert!(browse.truncated);
            assert_eq!(browse.total, 12);
            assert_eq!(browse.page_count(), 3);
            assert_eq!(browse.visible_files().len(), ASSISTANT_BROWSE_PAGE_SIZE);
        }
        dispatch(&mut state, AssistantAction::PageBrowse(1));
        assert_eq!(state.dialog_assistant().browse.page, 1);
        assert_eq!(state.dialog_assistant().browse.visible_files().len(), 4);
        dispatch(&mut state, AssistantAction::PageBrowse(99));
        assert_eq!(state.dialog_assistant().browse.page, 2);
        dispatch(&mut state, AssistantAction::PageBrowse(-99));
        assert_eq!(state.dialog_assistant().browse.page, 0);
        dispatch(&mut state, AssistantAction::SelectBrowseFile(0));
        dispatch(&mut state, AssistantAction::AddSelectedToStaging);
        dispatch(&mut state, AssistantAction::SelectBrowseFile(0));
        dispatch(&mut state, AssistantAction::AddSelectedToStaging);
        assert_eq!(state.dialog_assistant().staging.len(), 1);
        dispatch(&mut state, AssistantAction::SelectBrowseFile(1));
        dispatch(&mut state, AssistantAction::AddSelectedToStaging);
        assert_eq!(state.dialog_assistant().staging.len(), 2);
        assert!(state.dialog_assistant().staging[0].name_clash);
        assert!(state.dialog_assistant().staging[1].name_clash);
        dispatch(&mut state, AssistantAction::SelectBrowseFile(2));
        dispatch(&mut state, AssistantAction::AddSelectedToStaging);
        assert_eq!(state.dialog_assistant().staging.len(), 3);
        assert!(!state.dialog_assistant().staging[2].name_clash);
        dispatch(&mut state, AssistantAction::RemoveStaged(1));
        assert_eq!(state.dialog_assistant().staging.len(), 2);
        assert!(!state.dialog_assistant().staging[0].name_clash);
        assert_eq!(state.dialog_assistant().selected_staged, Some(1));
        dispatch(&mut state, AssistantAction::ClearStaged);
        assert!(state.dialog_assistant().staging.is_empty());
        assert_eq!(state.dialog_assistant().selected_staged, None);

        // Recheck keeps token ownership and protects against a list changed mid-flight.
        dispatch(&mut state, AssistantAction::SelectBrowseFile(0));
        dispatch(&mut state, AssistantAction::AddSelectedToStaging);
        dispatch(&mut state, AssistantAction::SelectBrowseFile(1));
        dispatch(&mut state, AssistantAction::AddSelectedToStaging);
        let effects = dispatch(&mut state, AssistantAction::RecheckStaged);
        let check_token = effects
            .iter()
            .find_map(|effect| match effect {
                Effect::Assistant(AssistantEffect::RecheckStaging { token, paths }) => {
                    Some((*token, paths.clone()))
                }
                _ => None,
            })
            .ok_or_else(|| std::io::Error::other("missing recheck effect"))?;
        assert_eq!(check_token.1.len(), 2);
        assert!(state.dialog_assistant().staging_checking);
        dispatch(
            &mut state,
            AssistantAction::StagingChecked {
                token: check_token.0.saturating_add(1),
                valid: vec![true, true],
            },
        );
        assert!(state.dialog_assistant().staging[0].valid.is_none());
        dispatch(
            &mut state,
            AssistantAction::StagingChecked {
                token: check_token.0,
                valid: vec![true, false],
            },
        );
        assert_eq!(state.dialog_assistant().staging[0].valid, Some(true));
        assert_eq!(state.dialog_assistant().staging[1].valid, Some(false));
        assert!(!state.dialog_assistant().staging_checking);
        let effects = dispatch(&mut state, AssistantAction::DragStaged);
        let dragged = effects
            .iter()
            .find_map(|effect| match effect {
                Effect::Assistant(AssistantEffect::BeginDrag { paths }) => Some(paths.clone()),
                _ => None,
            })
            .ok_or_else(|| std::io::Error::other("missing drag effect"))?;
        assert_eq!(dragged, vec!["C:/Left/工作/f0.txt".to_string()]);
        dispatch(&mut state, AssistantAction::SelectBrowseFile(9));
        dispatch(&mut state, AssistantAction::PageBrowse(1));
        // Loading recent downloads is an explicit request and does not reset staging.
        let effects = dispatch(&mut state, AssistantAction::LoadRecent);
        assert!(effects.iter().any(|effect| matches!(
            effect,
            Effect::Assistant(AssistantEffect::LoadRecent { .. })
        )));
        assert!(state.dialog_assistant().browse.is_recent);
        assert_eq!(state.dialog_assistant().staging.len(), 2);
        Ok(())
    }

    #[test]
    fn image_preview_temp_png_tokens_and_disable_invalidate() -> TestResult {
        let mut state = fresh_state();
        dispatch(&mut state, AssistantAction::Open);
        dispatch(&mut state, AssistantAction::SetEnabled(true));
        let effects = dispatch(&mut state, AssistantAction::PasteImage);
        let image_token = effects
            .iter()
            .find_map(|effect| match effect {
                Effect::Assistant(AssistantEffect::ReadClipboardImage { token }) => Some(*token),
                _ => None,
            })
            .ok_or_else(|| std::io::Error::other("missing clipboard effect"))?;
        assert!(state.dialog_assistant().image_loading);
        let preview = PreviewBitmap {
            width: 2,
            height: 2,
            bgra: Arc::from(vec![0u8; 16]),
        };
        dispatch(
            &mut state,
            AssistantAction::ImagePreviewReady {
                token: image_token,
                width: 24,
                height: 12,
                preview: preview.clone(),
                png_len: 99,
            },
        );
        assert!(state.dialog_assistant().image_preview.is_some());
        assert!(!state.dialog_assistant().image_loading);
        let effects = dispatch(&mut state, AssistantAction::GenerateTempPng);
        let (temp_token, from_image) = effects
            .iter()
            .find_map(|effect| match effect {
                Effect::Assistant(AssistantEffect::CreateTempPng { token, image_token }) => {
                    Some((*token, *image_token))
                }
                _ => None,
            })
            .ok_or_else(|| std::io::Error::other("missing temp png effect"))?;
        assert_eq!(from_image, image_token);
        assert!(state.dialog_assistant().temp_creating);
        dispatch(
            &mut state,
            AssistantAction::TempPngCreated {
                token: temp_token,
                path: "C:/Users/me/AppData/Local/Temp/ft-dialog-x.png".into(),
                name: "ft-dialog-x.png".into(),
            },
        );
        assert!(state.dialog_assistant().temp_png.is_some());
        assert!(!state.dialog_assistant().temp_creating);

        // A fresh paste invalidates preview/temp completion tokens from the old image.
        let effects = dispatch(&mut state, AssistantAction::PasteImage);
        let new_image_token = effects
            .iter()
            .find_map(|effect| match effect {
                Effect::Assistant(AssistantEffect::ReadClipboardImage { token }) => Some(*token),
                _ => None,
            })
            .ok_or_else(|| std::io::Error::other("missing clipboard effect"))?;
        assert!(new_image_token > image_token);
        assert!(state.dialog_assistant().image_preview.is_none());
        assert!(state.dialog_assistant().temp_png.is_none());
        dispatch(
            &mut state,
            AssistantAction::ImagePreviewReady {
                token: image_token,
                width: 1,
                height: 1,
                preview: preview.clone(),
                png_len: 1,
            },
        );
        assert!(state.dialog_assistant().image_preview.is_none());
        dispatch(&mut state, AssistantAction::SetEnabled(false));
        dispatch(
            &mut state,
            AssistantAction::ImagePreviewReady {
                token: new_image_token,
                width: 24,
                height: 12,
                preview,
                png_len: 99,
            },
        );
        assert!(state.dialog_assistant().image_preview.is_none());
        dispatch(&mut state, AssistantAction::SetEnabled(true));
        let effects = dispatch(&mut state, AssistantAction::DiscardImage);
        assert!(effects.contains(&Effect::InvalidateUi));
        assert!(state.dialog_assistant().image_preview.is_none());
        Ok(())
    }

    #[test]
    fn dialog_closed_event_drops_the_attachment() -> TestResult {
        let mut state = active_state(AssistantDialogKind::Open, 9)?;
        assert!(state.dialog_assistant().attached.is_some());
        let effects = dispatch(&mut state, AssistantAction::DialogClosed);
        assert!(effects.contains(&Effect::InvalidateUi));
        assert!(state.dialog_assistant().attached.is_none());
        assert!(!state.dialog_assistant().dialog_pending);
        assert!(state
            .dialog_assistant()
            .error
            .as_deref()
            .is_some_and(|message| message.contains("dialog closed")));
        // Closing an already detached panel must not overwrite an error.
        let effects = dispatch(&mut state, AssistantAction::DialogClosed);
        assert!(effects.is_empty());
        Ok(())
    }

    #[test]
    fn quick_image_pins_the_original_open_dialog() -> TestResult {
        for cancel in [false, true] {
            let mut state = active_state(AssistantDialogKind::Open, 42)?;
            let effects = dispatch(&mut state, AssistantAction::QuickImage);
            assert!(effects.iter().any(|e| matches!(
                e,
                Effect::Assistant(AssistantEffect::ReadClipboardImage { .. })
            )));
            assert!(dispatch(&mut state, AssistantAction::QuickImage).is_empty());
            let token = state.dialog_assistant().image_token;
            let effects = dispatch(
                &mut state,
                AssistantAction::ImagePreviewReady {
                    token,
                    width: 1,
                    height: 1,
                    png_len: 80,
                    preview: PreviewBitmap {
                        width: 1,
                        height: 1,
                        bgra: Arc::from([0u8; 4]),
                    },
                },
            );
            assert!(effects
                .iter()
                .any(|e| matches!(e, Effect::Assistant(AssistantEffect::CreateTempPng { .. }))));
            let token = state.dialog_assistant().temp_token;
            if cancel {
                dispatch(&mut state, AssistantAction::Detach);
            }
            let effects = dispatch(
                &mut state,
                AssistantAction::TempPngCreated {
                    token,
                    path: "C:/shot.png".into(),
                    name: "shot.png".into(),
                },
            );
            assert_eq!(
                effects.iter().any(|e| matches!(
                    e,
                    Effect::Assistant(AssistantEffect::FillFileName { window_id: 42, .. })
                )),
                !cancel
            );
            dispatch(&mut state, AssistantAction::Close);
            assert!(state.dialog_assistant().image_preview.is_none());
        }
        Ok(())
    }

    #[test]
    fn jump_once_in_save_as_never_reads_an_image() -> TestResult {
        let mut state = active_state(AssistantDialogKind::SaveAs, 43)?;
        assert!(dispatch(&mut state, AssistantAction::QuickImage).is_empty());
        assert!(dispatch(&mut state, AssistantAction::JumpToPlace(99)).is_empty());
        let effects = dispatch(&mut state, AssistantAction::JumpToPlace(1));
        assert!(effects.iter().any(|e| matches!(
            e,
            Effect::Assistant(AssistantEffect::Navigate { window_id: 43, .. })
        )));
        assert!(dispatch(&mut state, AssistantAction::JumpToPlace(0)).is_empty());
        Ok(())
    }
}
