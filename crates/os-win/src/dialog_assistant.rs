//! Non-invasive, out-of-process companion for the standard Windows file dialog.
//!
//! FolioTrail never injects code and never owns the dialog. The user selects a visible
//! standard open/save dialog; this module validates that exact window and asks UI
//! Automation for the focused address-bar edit. An explicit user action may fill a
//! single Open filename. This module never fills a Save As filename, invokes a
//! confirmation button, or uploads files.
//!
//! Every operation re-validates the HWND, its class, its owning process and the dialog
//! mode. If focus changes, a handle disappears, the dialog is elevated/denied, or the
//! address-bar edit cannot be identified, the operation fails with a structured error
//! and the UI offers the explicit "copy folder path" fallback instead of pretending
//! that automatic navigation succeeded.

#![cfg(windows)]

use std::{
    collections::HashMap,
    path::Path,
    sync::{
        atomic::{AtomicU64, Ordering},
        Mutex, OnceLock,
    },
    thread,
    time::Duration,
};

use thiserror::Error;
use windows::core::{w, BSTR};
use windows::Win32::Foundation::{CloseHandle, HANDLE, HWND, LPARAM, WPARAM};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED,
};
use windows::Win32::System::Threading::{
    OpenProcess, QueryFullProcessImageNameW, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
};
use windows::Win32::UI::Accessibility::{
    CUIAutomation, IUIAutomation, IUIAutomationElement, IUIAutomationValuePattern,
    UIA_EditControlTypeId, UIA_ToolBarControlTypeId, UIA_ValuePatternId,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    SendInput, INPUT, INPUT_0, INPUT_KEYBOARD, KEYBDINPUT, KEYBD_EVENT_FLAGS, KEYEVENTF_KEYUP,
    VIRTUAL_KEY, VK_CONTROL, VK_D, VK_L, VK_MENU, VK_RETURN,
};
use windows::Win32::UI::WindowsAndMessaging::{
    EnumWindows, FindWindowExW, GetClassNameW, GetDlgItem, GetForegroundWindow, GetPropW,
    GetWindowTextLengthW, GetWindowTextW, GetWindowThreadProcessId, IsChild, IsWindow,
    IsWindowVisible, SendMessageTimeoutW, SetForegroundWindow, SetPropW, SMTO_ABORTIFHUNG,
    WM_GETTEXT, WM_SETTEXT,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DialogKind {
    Open,
    SaveAs,
}

static TOKEN_SEQUENCE: AtomicU64 = AtomicU64::new(1);
static ATTACHED_TOKENS: OnceLock<Mutex<HashMap<u64, u64>>> = OnceLock::new();

fn attached_tokens() -> &'static Mutex<HashMap<u64, u64>> {
    ATTACHED_TOKENS.get_or_init(|| Mutex::new(HashMap::new()))
}

/// Marks the selected dialog with a private window property. A recycled HWND has a fresh
/// (empty) property list, so the old selection token cannot match and is rejected as stale.
fn mark_dialog_attached(window_id: u64, hwnd: HWND) -> Result<(), DialogError> {
    let token = TOKEN_SEQUENCE.fetch_add(1, Ordering::Relaxed).max(1);
    let data = HANDLE(token as usize as *mut std::ffi::c_void);
    // SAFETY: setting a private, non-visible window property on the selected live dialog.
    unsafe { SetPropW(hwnd, w!("FolioTrail.DialogAssistantToken"), data) }
        .map_err(map_automation_error)?;
    let mut map = attached_tokens()
        .lock()
        .map_err(|_| DialogError::Automation("attachment token map is unavailable".into()))?;
    map.insert(window_id, token);
    Ok(())
}

fn attachment_token_matches(window_id: u64, hwnd: HWND) -> bool {
    let token = attached_tokens()
        .lock()
        .ok()
        .and_then(|map| map.get(&window_id).copied());
    let Some(token) = token else {
        return false;
    };
    // SAFETY: read-only window property query; an absent property returns NULL.
    let property = unsafe { GetPropW(hwnd, w!("FolioTrail.DialogAssistantToken")) };
    property.0 as usize == token as usize
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DialogInfo {
    /// Opaque HWND value. The state layer keeps it only for the session and re-validates it
    /// before every action (the window can be closed and its value reused).
    pub window_id: u64,
    pub title: String,
    pub process_name: String,
    pub pid: u32,
    pub kind: DialogKind,
}

#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum DialogError {
    #[error("the selected dialog no longer exists")]
    Stale,
    #[error("the selected window is not a standard open/save file dialog")]
    NotStandard,
    #[error("the dialog could not be accessed (permission or elevation mismatch)")]
    PermissionDenied,
    #[error("focus moved away from the selected dialog; select it again or copy the folder path")]
    FocusChanged,
    #[error("the dialog address bar could not be identified safely")]
    AddressBarUnavailable,
    #[error("navigation or filename update could not be verified")]
    VerificationFailed,
    #[error("this action is not supported for the selected dialog mode")]
    Unsupported,
    #[error("Address bar unavailable. Copy the folder path instead.")]
    AutomationUnavailable,
    #[error("UI Automation failed: {0}")]
    Automation(String),
}

fn hwnd_of(window_id: u64) -> Result<HWND, DialogError> {
    if window_id == 0 {
        return Err(DialogError::Stale);
    }
    Ok(HWND(window_id as usize as *mut std::ffi::c_void))
}

fn class_name(hwnd: HWND) -> String {
    let mut buffer = [0u16; 64];
    // SAFETY: `buffer` is writable and its full length is passed to GetClassNameW.
    let length = unsafe { GetClassNameW(hwnd, &mut buffer) };
    if length <= 0 {
        return String::new();
    }
    String::from_utf16_lossy(&buffer[..length as usize])
}

fn window_text(hwnd: HWND) -> String {
    // SAFETY: length is only a hint; GetWindowTextW writes at most the slice length.
    let length = unsafe { GetWindowTextLengthW(hwnd) };
    if length <= 0 {
        return String::new();
    }
    let mut buffer = vec![0u16; length as usize + 1];
    // SAFETY: `buffer` is valid for the duration of the call and NUL terminated after it.
    let read = unsafe { GetWindowTextW(hwnd, &mut buffer) };
    if read <= 0 {
        return String::new();
    }
    String::from_utf16_lossy(&buffer[..read as usize])
}

// Wine 7.7 can overflow the target thread stack on a cross-process
// WM_GETTEXT after WM_SETTEXT on the file picker edit. Do not retrieve the
// contents of that edit on Wine. Native Windows still verifies the exact path.
fn running_on_wine() -> bool {
    use windows::Win32::System::LibraryLoader::{GetModuleHandleW, GetProcAddress};
    // SAFETY: both names are static. We only check for the export.
    unsafe {
        GetModuleHandleW(w!("ntdll.dll")).is_ok_and(|module| {
            GetProcAddress(module, windows::core::s!("wine_get_version")).is_some()
        })
    }
}

fn field_len(control: HWND) -> Option<usize> {
    let mut len = 0;
    // SAFETY: WM_GETTEXTLENGTH has no pointer parameters. The result stays local.
    let sent = unsafe {
        SendMessageTimeoutW(
            control,
            windows::Win32::UI::WindowsAndMessaging::WM_GETTEXTLENGTH,
            WPARAM(0),
            LPARAM(0),
            SMTO_ABORTIFHUNG,
            500,
            Some(&mut len),
        )
    };
    (sent.0 != 0).then_some(len)
}

// GetWindowTextW cannot read an edit owned by another process. Distinguish an
// empty field from a timeout, denied message or truncated filename.
fn field_text(control: HWND) -> Option<String> {
    let mut buffer = vec![0u16; 4096];
    let mut read = 0usize;
    // SAFETY: USER32 marshals WM_GETTEXT across processes. The writable buffer
    // contains exactly the advertised number of UTF-16 units including the NUL.
    let sent = unsafe {
        SendMessageTimeoutW(
            control,
            WM_GETTEXT,
            WPARAM(buffer.len()),
            LPARAM(buffer.as_mut_ptr() as isize),
            SMTO_ABORTIFHUNG,
            500,
            Some(&mut read),
        )
    };
    if sent.0 == 0 || read >= buffer.len() - 1 {
        return None;
    }
    String::from_utf16(&buffer[..read]).ok()
}

fn filename_control(hwnd: HWND) -> Option<HWND> {
    // SAFETY: only descend through the standard filename combo, never the
    // unrelated search or address fields.
    let mut field = unsafe { GetDlgItem(hwnd, 0x047c).ok()? };
    for class in [w!("ComboBox"), w!("Edit")] {
        // SAFETY: the parent handle is borrowed and the class string is static.
        if let Ok(child) = unsafe { FindWindowExW(field, HWND::default(), class, None) } {
            field = child;
        }
    }
    matches!(
        class_name(field).as_str(),
        "Edit" | "ComboBox" | "ComboBoxEx32"
    )
    .then_some(field)
}

fn dialog_kind(hwnd: HWND) -> Option<DialogKind> {
    let title = window_text(hwnd);
    // SAFETY: standard file dialogs own an IDOK child; reading its caption is read-only.
    let button = unsafe { GetDlgItem(hwnd, 1).ok() }
        .and_then(field_text)
        .unwrap_or_default();
    let text = format!("{title} {button}").to_lowercase();
    if text.contains("save") || text.contains("保存") || text.contains("另存") {
        Some(DialogKind::SaveAs)
    } else if text.contains("open") || text.contains("打开") {
        Some(DialogKind::Open)
    } else {
        None
    }
}

fn process_name(pid: u32) -> String {
    // SAFETY: OpenProcess returns a kernel handle on success; it is closed before return.
    let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.ok();
    let Some(handle) = handle else {
        return String::new();
    };
    let mut buffer = vec![0u16; 1024];
    let mut length = buffer.len() as u32;
    // SAFETY: the buffer length matches `length`; the function writes at most that many units.
    let ok = unsafe {
        QueryFullProcessImageNameW(
            handle,
            PROCESS_NAME_WIN32,
            windows::core::PWSTR(buffer.as_mut_ptr()),
            &mut length,
        )
    }
    .is_ok();
    // SAFETY: the handle is exclusively owned by this function and not used afterwards.
    let _ = unsafe { CloseHandle(handle) };
    if !ok || length == 0 {
        return String::new();
    }
    let path = String::from_utf16_lossy(&buffer[..length as usize]);
    Path::new(&path)
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
        .unwrap_or(path)
}

pub fn is_file_dialog(hwnd: HWND) -> bool {
    class_name(hwnd) == "#32770" && filename_control(hwnd).is_some() && dialog_kind(hwnd).is_some()
}

fn inspect_dialog(hwnd: HWND) -> Option<DialogInfo> {
    // SAFETY: read-only window queries.
    if !unsafe { IsWindowVisible(hwnd) }.as_bool() {
        return None;
    }
    if class_name(hwnd) != "#32770" || filename_control(hwnd).is_none() {
        return None;
    }
    let kind = dialog_kind(hwnd)?;
    let mut pid = 0u32;
    // SAFETY: the out-pointer is valid for this call.
    unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid as *mut u32)) };
    if pid == 0 {
        return None;
    }
    Some(DialogInfo {
        window_id: hwnd.0 as usize as u64,
        title: window_text(hwnd),
        process_name: process_name(pid),
        pid,
        kind,
    })
}

unsafe extern "system" fn enum_callback(
    hwnd: HWND,
    lparam: LPARAM,
) -> windows::Win32::Foundation::BOOL {
    // Never let a Rust panic cross the FFI boundary.
    let _ = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        if let Some(info) = inspect_dialog(hwnd) {
            // SAFETY: the caller passes a pointer to a live Vec<DialogInfo> for this enumeration.
            let list = &mut *(lparam.0 as *mut Vec<DialogInfo>);
            list.push(info);
        }
    }));
    windows::Win32::Foundation::BOOL(1)
}

/// Lists currently visible, identifiable standard open/save dialogs. This is read-only.
pub fn enumerate_dialogs() -> Vec<DialogInfo> {
    let mut dialogs: Vec<DialogInfo> = Vec::new();
    let pointer = &mut dialogs as *mut Vec<DialogInfo> as isize;
    // SAFETY: EnumWindows invokes the callback synchronously while `dialogs` is alive.
    let _ = unsafe { EnumWindows(Some(enum_callback), LPARAM(pointer)) };
    dialogs.sort_by(|left, right| {
        left.pid
            .cmp(&right.pid)
            .then_with(|| left.window_id.cmp(&right.window_id))
    });
    dialogs
}

struct ComGuard {
    initialized: bool,
}

impl ComGuard {
    fn new() -> Self {
        // SAFETY: balance this call with CoUninitialize in Drop when it succeeded.
        let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        Self {
            initialized: hr.0 >= 0,
        }
    }
}

impl Drop for ComGuard {
    fn drop(&mut self) {
        if self.initialized {
            // SAFETY: paired with a successful CoInitializeEx on this same thread.
            unsafe { CoUninitialize() };
        }
    }
}

fn map_automation_error(error: windows::core::Error) -> DialogError {
    // E_ACCESSDENIED: UIPI / elevation boundary. Everything else is an explicit failure,
    // never silently treated as success.
    if error.code().0 == 0x8007_0005u32 as i32 {
        DialogError::PermissionDenied
    } else if error.code().0 == 0x8004_0154u32 as i32 {
        DialogError::AutomationUnavailable
    } else {
        DialogError::Automation(error.to_string())
    }
}

fn automation() -> Result<IUIAutomation, DialogError> {
    // SAFETY: CUIAutomation is an in-process COM class registered by Windows.
    unsafe { CoCreateInstance(&CUIAutomation, None, CLSCTX_INPROC_SERVER) }
        .map_err(map_automation_error)
}

/// Validates a user-selected candidate and performs a read-only UI Automation access check.
pub fn attach_dialog(window_id: u64) -> Result<DialogInfo, DialogError> {
    let hwnd = hwnd_of(window_id)?;
    // SAFETY: read-only validity checks; no messages are sent.
    if !unsafe { IsWindow(hwnd) }.as_bool() {
        return Err(DialogError::Stale);
    }
    let info = inspect_dialog(hwnd).ok_or(DialogError::NotStandard)?;
    let _com = ComGuard::new();
    match automation() {
        Ok(automation) => {
            // SAFETY: hwnd was just validated as a live #32770 window.
            let _root =
                unsafe { automation.ElementFromHandle(hwnd) }.map_err(map_automation_error)?;
        }
        // A missing COM class is distinct from permission denial. Legacy Open
        // controls support USER32 filename fill without UIA. Never send keys here.
        Err(DialogError::AutomationUnavailable) if info.kind == DialogKind::Open => {
            let field = filename_control(hwnd).ok_or(DialogError::NotStandard)?;
            if class_name(field) != "Edit"
                || field_len(field).is_none()
                || unsafe { GetDlgItem(hwnd, 1) }.is_err()
            {
                return Err(DialogError::NotStandard);
            }
        }
        Err(error) => return Err(error),
    }
    if inspect_dialog(hwnd).as_ref() != Some(&info) {
        return Err(DialogError::Stale);
    }
    mark_dialog_attached(window_id, hwnd)?;
    Ok(info)
}

/// Release only our own property. A reused HWND may already belong to a new dialog.
pub fn release_dialog(window_id: u64) {
    let Ok(mut map) = attached_tokens().lock() else {
        return;
    };
    let Some(token) = map.remove(&window_id) else {
        return;
    };
    let Ok(hwnd) = hwnd_of(window_id) else { return };
    // SAFETY: the property is an integer token, never a pointer to dereference.
    unsafe {
        let key = w!("FolioTrail.DialogAssistantToken");
        if GetPropW(hwnd, key).0 as usize == token as usize {
            let _ = windows::Win32::UI::WindowsAndMessaging::RemovePropW(hwnd, key);
        }
    }
}

/// Cheap Win32-only liveness check used by the panel timer to follow the dialog closing.
/// It never sends messages or invokes UI Automation.
pub fn dialog_alive(window_id: u64, expected_pid: u32) -> bool {
    let Ok(hwnd) = hwnd_of(window_id) else {
        return false;
    };
    // SAFETY: read-only validity check for the selected window.
    if !unsafe { IsWindow(hwnd) }.as_bool() {
        return false;
    }
    let mut pid = 0u32;
    // SAFETY: valid out-pointer for this call.
    unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid as *mut u32)) };
    pid == expected_pid
        && class_name(hwnd) == "#32770"
        && filename_control(hwnd).is_some()
        && attachment_token_matches(window_id, hwnd)
}

fn validate_attached(window_id: u64, expected_pid: u32) -> Result<(HWND, DialogInfo), DialogError> {
    let hwnd = hwnd_of(window_id)?;
    // SAFETY: read-only validity checks.
    if !unsafe { IsWindow(hwnd) }.as_bool() {
        return Err(DialogError::Stale);
    }
    let info = inspect_dialog(hwnd).ok_or(DialogError::NotStandard)?;
    if info.pid != expected_pid || !attachment_token_matches(window_id, hwnd) {
        return Err(DialogError::Stale);
    }
    Ok((hwnd, info))
}

fn ensure_foreground(hwnd: HWND) -> Result<(), DialogError> {
    // SAFETY: GetForegroundWindow has no preconditions.
    if unsafe { GetForegroundWindow() } == hwnd {
        return Ok(());
    }
    // The user just clicked the FolioTrail panel, so our process currently owns the
    // foreground and raising the user-selected dialog is allowed; Windows may still refuse.
    // SAFETY: hwnd is a live top-level window.
    let _ = unsafe { SetForegroundWindow(hwnd) };
    for _ in 0..12 {
        thread::sleep(Duration::from_millis(25));
        // SAFETY: read-only foreground query.
        if unsafe { GetForegroundWindow() } == hwnd {
            return Ok(());
        }
    }
    Err(DialogError::FocusChanged)
}

fn key_input(vk: VIRTUAL_KEY, up: bool) -> INPUT {
    INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 {
            ki: KEYBDINPUT {
                wVk: vk,
                wScan: 0,
                dwFlags: if up {
                    KEYEVENTF_KEYUP
                } else {
                    KEYBD_EVENT_FLAGS(0)
                },
                time: 0,
                dwExtraInfo: 0,
            },
        },
    }
}

fn send_chord(modifier: VIRTUAL_KEY, key: VIRTUAL_KEY) -> bool {
    let inputs = [
        key_input(modifier, false),
        key_input(key, false),
        key_input(key, true),
        key_input(modifier, true),
    ];
    // SAFETY: the INPUT array is fully initialized and the size matches its element type.
    let sent = unsafe { SendInput(&inputs, std::mem::size_of::<INPUT>() as i32) };
    sent == inputs.len() as u32
}

fn send_key(key: VIRTUAL_KEY) -> bool {
    let inputs = [key_input(key, false), key_input(key, true)];
    // SAFETY: the INPUT array is fully initialized and the size matches its element type.
    let sent = unsafe { SendInput(&inputs, std::mem::size_of::<INPUT>() as i32) };
    sent == inputs.len() as u32
}

fn is_address_edit(automation: &IUIAutomation, element: &IUIAutomationElement, hwnd: HWND) -> bool {
    let mut pid = 0;
    // SAFETY: borrowed target, read-only PID and native handle queries.
    unsafe { GetWindowThreadProcessId(hwnd, Some(&mut pid)) };
    // SAFETY: read-only UIA query on a live element.
    if pid == 0 || unsafe { element.CurrentProcessId() }.ok() != Some(pid as i32) {
        return false;
    }
    // SAFETY: native handles are borrowed. Reject filename controls even if
    // their parent or an unrelated dialog title happens to contain "address".
    if let Ok(edit) = unsafe { element.CurrentNativeWindowHandle() } {
        if !edit.0.is_null()
            && (filename_control(hwnd) == Some(edit)
            // SAFETY: read-only test on borrowed handles.
            || !unsafe { IsChild(hwnd, edit) }.as_bool())
        {
            return false;
        }
    }
    // SAFETY: all calls are read-only UI Automation queries on the selected dialog.
    if unsafe { element.CurrentControlType() }.ok() != Some(UIA_EditControlTypeId) {
        return false;
    }
    let Ok(pattern) =
        (unsafe { element.GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId) })
    else {
        return false;
    };
    // SAFETY: the pattern belongs to the current element.
    if unsafe { pattern.CurrentIsReadOnly() }
        .map(|value| value.as_bool())
        .unwrap_or(true)
    {
        return false;
    }
    let Ok(walker) = (unsafe { automation.ControlViewWalker() }) else {
        return false;
    };
    let mut current = element.clone();
    for _ in 0..7 {
        // SAFETY: the walker and elements are live UI Automation objects.
        let Ok(parent) = (unsafe { walker.GetParentElement(&current) }) else {
            break;
        };
        // SAFETY: read-only property query.
        if unsafe { parent.CurrentNativeWindowHandle() }.ok() == Some(hwnd) {
            break;
        }
        // SAFETY: read-only property query.
        if unsafe { parent.CurrentControlType() }.ok() == Some(UIA_ToolBarControlTypeId) {
            return true;
        }
        // SAFETY: read-only property query.
        let name = unsafe { parent.CurrentName() }
            .map(|name| name.to_string().to_lowercase())
            .unwrap_or_default();
        if name.contains("address") || name.contains("地址") {
            return true;
        }
        current = parent;
    }
    false
}

fn focused_address_edit(
    automation: &IUIAutomation,
    hwnd: HWND,
) -> Result<Option<IUIAutomationElement>, DialogError> {
    for _ in 0..14 {
        thread::sleep(Duration::from_millis(50));
        // SAFETY: read-only foreground query.
        if unsafe { GetForegroundWindow() } != hwnd {
            return Err(DialogError::FocusChanged);
        }
        // SAFETY: read-only UIA query for the system-focused element.
        let Ok(element) = (unsafe { automation.GetFocusedElement() }) else {
            continue;
        };
        if is_address_edit(automation, &element, hwnd) {
            return Ok(Some(element));
        }
    }
    Ok(None)
}

fn set_address_value(element: &IUIAutomationElement, path: &str) -> Result<(), DialogError> {
    // SAFETY: the focused address edit exposes a readable/writable ValuePattern.
    let pattern =
        unsafe { element.GetCurrentPatternAs::<IUIAutomationValuePattern>(UIA_ValuePatternId) }
            .map_err(map_automation_error)?;
    // SAFETY: read-only property query.
    if unsafe { pattern.CurrentIsReadOnly() }
        .map(|value| value.as_bool())
        .unwrap_or(true)
    {
        return Err(DialogError::AddressBarUnavailable);
    }
    // SAFETY: BSTR owns a copy of the path for the duration of the call.
    unsafe { pattern.SetValue(&BSTR::from(path)) }.map_err(map_automation_error)?;
    // SAFETY: read-only property query.
    let actual = unsafe { pattern.CurrentValue() }.map_err(map_automation_error)?;
    if actual != path {
        return Err(DialogError::VerificationFailed);
    }
    Ok(())
}

/// Navigates the selected dialog to an absolute folder by setting its address-bar edit
/// and confirming with Enter. The Open/Save button is never invoked. On return the
/// dialog is still foreground and (for Save As) its original file name is unchanged.
pub fn navigate_to(window_id: u64, expected_pid: u32, path: &str) -> Result<(), DialogError> {
    if path.is_empty() || path.contains('\0') || !Path::new(path).is_absolute() {
        return Err(DialogError::Unsupported);
    }
    let (hwnd, info) = validate_attached(window_id, expected_pid)?;
    if !Path::new(path).is_dir() {
        return Err(DialogError::Unsupported);
    }
    let native_path = path.replace('/', "\\");
    let path = native_path.as_str();
    let original_name = filename_control(hwnd).and_then(field_text);
    if info.kind == DialogKind::SaveAs && original_name.is_none() {
        return Err(DialogError::VerificationFailed);
    }
    let _com = ComGuard::new();
    ensure_foreground(hwnd)?;
    let automation = automation()?;
    // SAFETY: hwnd was validated as a live standard dialog.
    let _root = unsafe { automation.ElementFromHandle(hwnd) }.map_err(map_automation_error)?;

    // Alt+D is the documented Explorer address-bar shortcut; Ctrl+L is a fallback.
    let mut address_element = None;
    for (modifier, key) in [(VK_MENU, VK_D), (VK_CONTROL, VK_L)] {
        // SAFETY: read-only foreground query before synthetic keyboard input.
        if unsafe { GetForegroundWindow() } != hwnd {
            return Err(DialogError::FocusChanged);
        }
        if !send_chord(modifier, key) {
            return Err(DialogError::FocusChanged);
        }
        if let Some(element) = focused_address_edit(&automation, hwnd)? {
            address_element = Some(element);
            break;
        }
    }
    let Some(element) = address_element else {
        return Err(DialogError::AddressBarUnavailable);
    };
    set_address_value(&element, path)?;
    // SAFETY: read-only foreground query; focus must not have moved while editing.
    if unsafe { GetForegroundWindow() } != hwnd {
        return Err(DialogError::FocusChanged);
    }
    // SAFETY: read-only UIA query for the system-focused element.
    let Ok(focused) = (unsafe { automation.GetFocusedElement() }) else {
        return Err(DialogError::AddressBarUnavailable);
    };
    if !is_address_edit(&automation, &focused, hwnd) {
        return Err(DialogError::AddressBarUnavailable);
    }
    // SAFETY: both UIA elements belong to this automation instance. Recheck
    // identity and foreground immediately before sending the navigation key.
    if !unsafe { automation.CompareElements(&element, &focused) }.is_ok_and(|same| same.as_bool())
        || !dialog_alive(window_id, expected_pid)
        // SAFETY: read-only foreground query.
        || unsafe { GetForegroundWindow() } != hwnd
        || !send_key(VK_RETURN)
    {
        return Err(DialogError::FocusChanged);
    }
    thread::sleep(Duration::from_millis(350));
    // SAFETY: read-only validity/foreground queries after the navigation request.
    if !unsafe { IsWindow(hwnd) }.as_bool() {
        return Err(DialogError::Stale);
    }
    // SAFETY: read-only foreground query.
    if unsafe { GetForegroundWindow() } != hwnd {
        return Err(DialogError::FocusChanged);
    }
    let (_, after_info) = validate_attached(window_id, expected_pid)?;
    if after_info.kind != info.kind {
        return Err(DialogError::Stale);
    }
    if info.kind == DialogKind::SaveAs {
        let Some(before) = original_name else {
            return Err(DialogError::VerificationFailed);
        };
        let Some(after) = filename_control(hwnd).and_then(field_text) else {
            return Err(DialogError::VerificationFailed);
        };
        if before != after {
            return Err(DialogError::VerificationFailed);
        }
    }
    Ok(())
}

fn send_text(handle: HWND, text: &str) -> bool {
    let wide: Vec<u16> = text.encode_utf16().chain(std::iter::once(0)).collect();
    let mut result = 0usize;
    // SAFETY: WM_SETTEXT is marshalled by USER32 for another process; the wide buffer
    // stays alive for the entire call. The window is the already validated filename edit.
    let sent = unsafe {
        SendMessageTimeoutW(
            handle,
            WM_SETTEXT,
            WPARAM(0),
            LPARAM(wide.as_ptr() as isize),
            SMTO_ABORTIFHUNG,
            1500,
            Some(&mut result as *mut usize),
        )
    };
    sent.0 != 0 && result != 0
}

/// Fills the filename field of an Open (not Save As) dialog with exactly one selected file.
/// This is an explicit single-selection degradation: it never builds multi-path lists,
/// never confirms the dialog and never triggers an upload.
pub fn set_file_name(window_id: u64, expected_pid: u32, path: &str) -> Result<(), DialogError> {
    if path.is_empty() || path.contains('\0') || !Path::new(path).is_absolute() {
        return Err(DialogError::Unsupported);
    }
    let (hwnd, info) = validate_attached(window_id, expected_pid)?;
    if info.kind != DialogKind::Open {
        return Err(DialogError::Unsupported);
    }
    let field = filename_control(hwnd).ok_or(DialogError::NotStandard)?;
    if !send_text(field, path) {
        return Err(DialogError::VerificationFailed);
    }
    let verified = if running_on_wine() {
        field_len(field) == Some(path.encode_utf16().count())
    } else {
        field_text(field).as_deref() == Some(path)
    };
    if verified && dialog_alive(window_id, expected_pid) {
        return Ok(());
    }
    Err(DialogError::VerificationFailed)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileEntry {
    pub path: String,
    pub name: String,
    pub size: u64,
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct DirListing {
    pub files: Vec<FileEntry>,
    pub total: usize,
    pub truncated: bool,
}

fn skip_special(meta: &std::fs::Metadata) -> bool {
    if !meta.is_file() || meta.file_type().is_symlink() {
        return true;
    }
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        if meta.file_attributes() & (0x400 | 0x1000 | 0x40000 | 0x400000) != 0 {
            return true;
        }
    }
    false
}

fn directory_files(path: &Path, limit: usize, sort_by_time: bool) -> Result<DirListing, String> {
    let mut rows: Vec<(String, String, u64, std::time::SystemTime)> = Vec::new();
    let read = std::fs::read_dir(path).map_err(|error| error.to_string())?;
    for entry in read {
        let Ok(entry) = entry else { continue };
        let Ok(metadata) = std::fs::symlink_metadata(entry.path()) else {
            continue;
        };
        if skip_special(&metadata) {
            continue;
        }
        let name = entry.file_name().to_string_lossy().into_owned();
        let path = entry.path().to_string_lossy().into_owned();
        let modified = metadata.modified().unwrap_or(std::time::UNIX_EPOCH);
        rows.push((path, name, metadata.len(), modified));
    }
    let total = rows.len();
    if sort_by_time {
        rows.sort_by(|left, right| {
            right
                .3
                .cmp(&left.3)
                .then_with(|| left.1.to_lowercase().cmp(&right.1.to_lowercase()))
        });
    } else {
        rows.sort_by(|left, right| {
            left.1
                .to_lowercase()
                .cmp(&right.1.to_lowercase())
                .then_with(|| left.1.cmp(&right.1))
        });
    }
    rows.truncate(limit);
    let files = rows
        .into_iter()
        .map(|(path, name, size, _)| FileEntry { path, name, size })
        .collect::<Vec<_>>();
    let truncated = total > files.len();
    Ok(DirListing {
        files,
        total,
        truncated,
    })
}

/// Read-only listing of regular files in one explicitly selected user folder.
pub fn list_directory_files(path: &str, limit: usize) -> Result<DirListing, String> {
    let path = Path::new(path);
    if path.as_os_str().is_empty() || !path.is_absolute() {
        return Err("the folder path is not absolute".into());
    }
    directory_files(path, limit.min(200), false)
}

/// Lists recent regular files in the current user's Downloads folder. Called only after
/// the user explicitly clicks "Load recent downloads".
pub fn list_recent_downloads(limit: usize) -> Result<DirListing, String> {
    let profile = std::env::var_os("USERPROFILE")
        .map(std::path::PathBuf::from)
        .ok_or_else(|| "Downloads folder is unavailable".to_string())?;
    let downloads = profile.join("Downloads");
    if !downloads.is_dir() {
        return Err("Downloads folder is unavailable".into());
    }
    directory_files(&downloads, limit.min(60), true)
}

/// Rechecks staged path references without reading or hydrating their contents.
pub fn check_staged_paths(paths: &[String]) -> Vec<bool> {
    paths
        .iter()
        .map(|path| {
            let path = Path::new(path);
            if !path.is_absolute() {
                return false;
            }
            std::fs::symlink_metadata(path)
                .map(|metadata| !skip_special(&metadata))
                .unwrap_or(false)
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{process::Command, time::Instant};
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateWindowExW, DestroyWindow, DispatchMessageW, PeekMessageW, MSG, PM_REMOVE, WS_POPUP,
    };

    #[test]
    fn cross_process_filename_round_trip() -> Result<(), Box<dyn std::error::Error>> {
        const KEY: &str = "FOLIOTRAIL_TEST_EDIT";
        const PATH: &str = r"C:\示例 目录\预算 🐾.txt";
        if let Ok(value) = std::env::var(KEY) {
            let (id, owner) = value.split_once(':').ok_or("invalid test handle")?;
            let edit = HWND(id.parse::<usize>()? as *mut _);
            let mut pid = 0;
            // SAFETY: valid output pointer. Only use the fixture's hidden edit.
            unsafe { GetWindowThreadProcessId(edit, Some(&mut pid)) };
            assert_eq!(pid, owner.parse::<u32>()?);
            assert_eq!(class_name(edit), "Edit");
            assert_eq!(field_text(edit).as_deref(), Some("FolioTrail test"));
            assert!(send_text(edit, PATH));
            assert_eq!(field_text(edit).as_deref(), Some(PATH));
            return Ok(());
        }
        // SAFETY: built-in hidden EDIT control on this test thread with static strings.
        let edit = unsafe {
            CreateWindowExW(
                Default::default(),
                w!("Edit"),
                w!("FolioTrail test"),
                WS_POPUP,
                0,
                0,
                100,
                24,
                None,
                None,
                None,
                None,
            )
        }?;
        let mut child = Command::new(std::env::current_exe()?)
            .args([
                "--exact",
                "dialog_assistant::tests::cross_process_filename_round_trip",
            ])
            .env(KEY, format!("{}:{}", edit.0 as usize, std::process::id()))
            .spawn()?;
        let start = Instant::now();
        let ok = loop {
            if let Some(status) = child.try_wait()? {
                break status.success();
            }
            if start.elapsed() > Duration::from_secs(20) {
                let _ = child.kill();
                let _ = child.wait();
                break false;
            }
            let mut msg = MSG::default();
            // SAFETY: pump the fixture thread so synchronous USER32 messages run.
            unsafe {
                while PeekMessageW(&mut msg, edit, 0, 0, PM_REMOVE).as_bool() {
                    DispatchMessageW(&msg);
                }
            }
            thread::sleep(Duration::from_millis(5));
        };
        let actual = field_text(edit);
        // SAFETY: the fixture is owned by this thread and the child has exited.
        unsafe { DestroyWindow(edit) }?;
        assert!(ok);
        assert_eq!(actual.as_deref(), Some(PATH));
        Ok(())
    }

    /// Opt-in because this creates visible system dialogs on an interactive desktop.
    #[test]
    #[ignore = "requires a Windows desktop with common dialogs"]
    fn common_dialog_round_trip() -> Result<(), Box<dyn std::error::Error>> {
        exercise_common_dialog(true)
    }

    #[test]
    #[ignore = "requires visible Win32 common dialogs, exercises the USER32 control layer only"]
    fn common_dialog_controls() -> Result<(), Box<dyn std::error::Error>> {
        exercise_common_dialog(false)
    }

    fn exercise_common_dialog(with_uia: bool) -> Result<(), Box<dyn std::error::Error>> {
        use windows::core::{HSTRING, PCWSTR, PWSTR};
        use windows::Win32::UI::Controls::Dialogs::{
            GetOpenFileNameW, GetSaveFileNameW, OFN_DONTADDTORECENT, OFN_EXPLORER, OFN_NOCHANGEDIR,
            OPENFILENAMEW,
        };
        use windows::Win32::UI::WindowsAndMessaging::{FindWindowW, PostMessageW, WM_CLOSE};
        const MODE: &str = "FOLIOTRAIL_TEST_COMMON_DIALOG";
        if let Ok(mode) = std::env::var(MODE) {
            let mut file = [0u16; 1024];
            for (dst, src) in file.iter_mut().zip("draft.txt".encode_utf16()) {
                *dst = src;
            }
            let title = HSTRING::from(format!("FolioTrail {mode} {}", std::process::id()));
            let dir = HSTRING::from(std::env::current_dir()?.as_os_str());
            let mut options = OPENFILENAMEW {
                lStructSize: std::mem::size_of::<OPENFILENAMEW>() as u32,
                lpstrFile: PWSTR(file.as_mut_ptr()),
                nMaxFile: file.len() as u32,
                lpstrTitle: PCWSTR(title.as_ptr()),
                lpstrInitialDir: PCWSTR(dir.as_ptr()),
                Flags: OFN_EXPLORER | OFN_NOCHANGEDIR | OFN_DONTADDTORECENT,
                ..Default::default()
            };
            // SAFETY: all buffers live through this synchronous modal call.
            let accepted = unsafe {
                if mode == "Open" {
                    GetOpenFileNameW(&mut options)
                } else {
                    GetSaveFileNameW(&mut options)
                }
            };
            assert!(
                !accepted.as_bool(),
                "the assistant must never accept a dialog"
            );
            return Ok(());
        }
        struct Fixture(std::process::Child);
        impl Drop for Fixture {
            fn drop(&mut self) {
                if matches!(self.0.try_wait(), Ok(None)) {
                    let _ = self.0.kill();
                    let _ = self.0.wait();
                }
            }
        }
        let dir = tempfile::tempdir()?;
        let file = dir.path().join("示例 01.txt");
        std::fs::write(&file, b"unchanged")?;
        let path = file.to_str().ok_or("expected Unicode fixture path")?;
        for (mode, kind) in [("Open", DialogKind::Open), ("Save As", DialogKind::SaveAs)] {
            let mut child = Fixture(
                Command::new(std::env::current_exe()?)
                    .args([
                        "--ignored",
                        "--exact",
                        "dialog_assistant::tests::common_dialog_round_trip",
                    ])
                    .current_dir(dir.path())
                    .env(MODE, mode)
                    .spawn()?,
            );
            let pid = child.0.id();
            let title = HSTRING::from(format!("FolioTrail {mode} {pid}"));
            let start = Instant::now();
            let hwnd = loop {
                if child.0.try_wait()?.is_some() || start.elapsed() > Duration::from_secs(15) {
                    return Err("fixture did not create a visible common dialog".into());
                }
                thread::sleep(Duration::from_millis(80));
                // SAFETY: the title is unique to our test process. Verify PID before access.
                if let Ok(h) = unsafe { FindWindowW(w!("#32770"), PCWSTR(title.as_ptr())) } {
                    let mut owner = 0;
                    // SAFETY: valid PID output pointer and read-only visibility check.
                    unsafe {
                        GetWindowThreadProcessId(h, Some(&mut owner));
                    }
                    // SAFETY: read-only query on a handle found above.
                    if owner == pid && unsafe { IsWindowVisible(h) }.as_bool() {
                        break h;
                    }
                }
            };
            let id = hwnd.0 as usize as u64;
            let info = inspect_dialog(hwnd).ok_or("filename control not recognized")?;
            assert_eq!(info.kind, kind);
            let edit = filename_control(hwnd).ok_or("missing filename field")?;
            let original = field_text(edit).ok_or("unreadable filename")?;
            assert_eq!(original, "draft.txt");
            if with_uia {
                attach_dialog(id)?;
            } else {
                // Test fixture only. Check the controls independently of COM registration.
                mark_dialog_attached(id, hwnd)?;
            }
            assert!(dialog_alive(id, pid));
            assert!(set_file_name(id, pid.wrapping_add(1), path).is_err());
            assert_eq!(field_text(edit).as_deref(), Some(original.as_str()));
            match kind {
                DialogKind::Open => {
                    set_file_name(id, pid, path)?;
                    assert_eq!(field_text(edit).as_deref(), Some(path));
                }
                DialogKind::SaveAs => {
                    assert!(matches!(
                        set_file_name(id, pid, path),
                        Err(DialogError::Unsupported)
                    ));
                    assert_eq!(field_text(edit).as_deref(), Some(original.as_str()));
                }
            }
            assert!(dialog_alive(id, pid));
            release_dialog(id);
            assert!(!dialog_alive(id, pid));
            assert!(set_file_name(id, pid, path).is_err());
            // SAFETY: target is the same test child. Never press Enter or click IDOK.
            let mut owner = 0;
            // SAFETY: the output PID lives for this call.
            unsafe {
                GetWindowThreadProcessId(hwnd, Some(&mut owner));
            }
            assert_eq!(owner, pid);
            // SAFETY: cancel only the validated disposable fixture.
            unsafe {
                PostMessageW(hwnd, WM_CLOSE, WPARAM(0), LPARAM(0))?;
            }
            let wait = Instant::now();
            loop {
                if let Some(status) = child.0.try_wait()? {
                    assert!(status.success());
                    break;
                }
                if wait.elapsed() > Duration::from_secs(5) {
                    return Err("fixture did not close".into());
                }
                thread::sleep(Duration::from_millis(50));
            }
            assert_eq!(std::fs::read(&file)?, b"unchanged");
        }
        Ok(())
    }
}
