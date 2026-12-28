use crate::detector::InputSnapshot;
use crate::platform::{InputAccessTracker, RunningApp, exe_names_equal, normalize_running_apps};
use crate::tools::{KeyPressSnapshot, ShortcutKey};
use std::mem::{size_of, size_of_val};
use std::path::Path;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::{
    CloseHandle, ERROR_ACCESS_DENIED, HANDLE, HWND, LPARAM, POINT, RECT,
};
use windows::Win32::Graphics::Gdi::ClientToScreen;
use windows::Win32::Security::{
    GetSidSubAuthority, GetSidSubAuthorityCount, GetTokenInformation, TOKEN_MANDATORY_LABEL,
    TOKEN_QUERY, TokenIntegrityLevel,
};
use windows::Win32::System::Threading::{
    GetCurrentProcess, OpenProcess, OpenProcessToken, PROCESS_NAME_FORMAT,
    PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetActiveWindow, GetAsyncKeyState, VK_CONTROL, VK_ESCAPE, VK_LBUTTON, VK_MENU, VK_SHIFT,
    VK_SPACE,
};
use windows::Win32::UI::WindowsAndMessaging::{
    CURSOR_SHOWING, CURSORINFO, EnumWindows, GUI_INMENUMODE, GUI_INMOVESIZE, GUI_POPUPMENUMODE,
    GUI_SYSTEMMENUMODE, GUITHREADINFO, GWL_EXSTYLE, GetClientRect, GetCursorInfo, GetCursorPos,
    GetForegroundWindow, GetGUIThreadInfo, GetWindowLongW, GetWindowTextLengthW, GetWindowTextW,
    GetWindowThreadProcessId, HCURSOR, IDC_APPSTARTING, IDC_ARROW, IDC_HAND, IDC_HELP, IDC_IBEAM,
    IDC_NO, IDC_SIZEALL, IDC_SIZENESW, IDC_SIZENS, IDC_SIZENWSE, IDC_SIZEWE, IDC_WAIT,
    IsWindowVisible, LoadCursorW, WS_EX_TOOLWINDOW,
};
use windows::core::{BOOL, PCWSTR, PWSTR};

const RUNNING_CHECK_INTERVAL: Duration = Duration::from_millis(500);

struct HandleGuard(HANDLE);

impl Drop for HandleGuard {
    fn drop(&mut self) {
        // SAFETY: OpenProcess や OpenProcessToken で取得した有効なハンドルを解放する。
        unsafe {
            let _ = CloseHandle(self.0);
        }
    }
}

pub fn current_process_exe_name() -> Option<String> {
    std::env::current_exe()
        .ok()
        .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
}

pub fn list_running_apps() -> Vec<RunningApp> {
    let mut raw: Vec<RunningApp> = Vec::new();
    let ptr = (&mut raw as *mut Vec<RunningApp>) as isize;
    // SAFETY: EnumWindows は同期的に完了し、コールバック内でのみ raw へ可変参照する。
    unsafe {
        let _ = EnumWindows(Some(enum_windows_collect), LPARAM(ptr));
    }
    normalize_running_apps(raw, current_process_exe_name().as_deref())
}

pub fn is_escape_down() -> bool {
    is_vk_down(VK_ESCAPE.0)
}

pub fn poll_shortcut_keys(watched_keys: &[ShortcutKey]) -> KeyPressSnapshot {
    if watched_keys.is_empty() {
        return KeyPressSnapshot::default();
    }

    let ctrl = is_vk_down(VK_CONTROL.0);
    let alt = is_vk_down(VK_MENU.0);
    let shift = is_vk_down(VK_SHIFT.0);

    let mut pressed_keys = Vec::new();
    for &key in watched_keys {
        if is_vk_down(key.vk_code()) && !pressed_keys.contains(&key) {
            pressed_keys.push(key);
        }
    }

    KeyPressSnapshot {
        ctrl,
        alt,
        shift,
        pressed_keys,
    }
}

pub struct WindowMonitor {
    last_running_check: Option<Instant>,
    cached_target_exe: Option<String>,
    cached_target_running: bool,
    ui_cursors: Vec<HCURSOR>,
    input_access: InputAccessTracker,
}

impl Default for WindowMonitor {
    fn default() -> Self {
        Self::new()
    }
}

impl WindowMonitor {
    pub fn new() -> Self {
        Self {
            last_running_check: None,
            cached_target_exe: None,
            cached_target_running: false,
            ui_cursors: load_system_ui_cursors(),
            input_access: InputAccessTracker::default(),
        }
    }

    /// 対象ソフトがより強い権限で動いていて、ペンやキーの操作を読み取れないかどうか。
    pub fn is_input_blocked(&self) -> bool {
        self.input_access.is_blocked()
    }

    pub fn poll(&mut self, target_exe: Option<&str>, now_ms: u64) -> InputSnapshot {
        let target_changed = match (self.cached_target_exe.as_deref(), target_exe) {
            (Some(a), Some(b)) => !exe_names_equal(a, b),
            (None, None) => false,
            _ => true,
        };
        if target_changed {
            self.cached_target_exe = target_exe.map(ToOwned::to_owned);
            self.last_running_check = None;
            self.cached_target_running = false;
            self.input_access.reset();
        }

        let cursor_pos = read_cursor_pos();

        let Some(target) = target_exe else {
            return InputSnapshot {
                now_ms,
                target_running: false,
                target_is_foreground: false,
                left_button_down: false,
                cursor_pos,
                in_client_area: false,
                client_rect_x_range: None,
                in_window_move_or_menu: false,
                is_ui_cursor: false,
                suppress_key_down: false,
            };
        };

        let fg = foreground_window_and_exe();
        let fg_target_hwnd = fg
            .as_ref()
            .filter(|(_, exe)| exe_names_equal(exe, target))
            .map(|(hwnd, _)| *hwnd);
        let target_is_foreground = fg_target_hwnd.is_some();

        if target_is_foreground {
            self.cached_target_running = true;
            self.last_running_check = Some(Instant::now());
        } else {
            let needs_refresh = self
                .last_running_check
                .is_none_or(|t| t.elapsed() >= RUNNING_CHECK_INTERVAL);
            if needs_refresh {
                self.cached_target_running = is_app_running(target);
                self.last_running_check = Some(Instant::now());
            }
        }
        self.input_access.update(
            fg_target_hwnd.and_then(process_id),
            self.cached_target_running,
            has_higher_integrity,
        );

        let (
            left_button_down,
            in_client_area,
            client_rect_x_range,
            in_window_move_or_menu,
            is_ui_cursor,
            suppress_key_down,
        ) = if let Some(hwnd) = fg_target_hwnd {
            let (in_client, x_range) = client_area_info(hwnd, cursor_pos);
            (
                is_vk_down(VK_LBUTTON.0),
                in_client,
                x_range,
                is_window_in_move_or_menu(hwnd),
                is_current_cursor_ui(&self.ui_cursors),
                // Shift は直線を引くときなど描画と一緒に使われるため含めない。
                [VK_SPACE, VK_MENU, VK_CONTROL]
                    .iter()
                    .any(|vk| is_vk_down(vk.0)),
            )
        } else {
            (false, false, None, false, false, false)
        };

        InputSnapshot {
            now_ms,
            target_running: self.cached_target_running,
            target_is_foreground,
            left_button_down,
            cursor_pos,
            in_client_area,
            client_rect_x_range,
            in_window_move_or_menu,
            is_ui_cursor,
            suppress_key_down,
        }
    }
}

fn load_system_ui_cursors() -> Vec<HCURSOR> {
    // 十字カーソル（IDC_CROSS）は精密ブラシカーソルとして使われることがあるため除外する。
    const IDS: &[PCWSTR] = &[
        IDC_ARROW,
        IDC_HAND,
        IDC_IBEAM,
        IDC_SIZEALL,
        IDC_SIZENESW,
        IDC_SIZENS,
        IDC_SIZENWSE,
        IDC_SIZEWE,
        IDC_WAIT,
        IDC_APPSTARTING,
        IDC_NO,
        IDC_HELP,
    ];

    IDS.iter()
        .filter_map(|&id| {
            // SAFETY: システム既定の共有カーソルを読み取り専用で取得する（解放不要）。
            unsafe { LoadCursorW(None, id) }.ok()
        })
        .collect()
}

fn is_current_cursor_ui(ui_cursors: &[HCURSOR]) -> bool {
    let mut info = CURSORINFO {
        cbSize: size_of::<CURSORINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: cbSize を初期化した有効な CURSORINFO へのポインタを渡す。
    if unsafe { GetCursorInfo(&mut info) }.is_err() {
        return false;
    }
    if info.flags != CURSOR_SHOWING {
        return false;
    }
    ui_cursors.contains(&info.hCursor)
}

fn client_area_info(hwnd: HWND, pos: (i32, i32)) -> (bool, Option<(i32, i32)>) {
    let mut rect = RECT::default();
    // SAFETY: 有効な RECT へのポインタを渡す。
    if unsafe { GetClientRect(hwnd, &mut rect) }.is_err() {
        return (false, None);
    }
    if rect.right <= rect.left || rect.bottom <= rect.top {
        return (false, None);
    }

    let mut top_left = POINT {
        x: rect.left,
        y: rect.top,
    };
    let mut bottom_right = POINT {
        x: rect.right,
        y: rect.bottom,
    };
    // SAFETY: 有効な POINT 構造体へのポインタを渡す。
    let ok = unsafe {
        ClientToScreen(hwnd, &mut top_left).as_bool()
            && ClientToScreen(hwnd, &mut bottom_right).as_bool()
    };
    if !ok {
        return (false, None);
    }

    let in_area = pos.0 >= top_left.x
        && pos.0 < bottom_right.x
        && pos.1 >= top_left.y
        && pos.1 < bottom_right.y;
    (in_area, Some((top_left.x, bottom_right.x)))
}

fn is_window_in_move_or_menu(hwnd: HWND) -> bool {
    // SAFETY: 対象ウィンドウのスレッド ID を取得する。
    let thread_id = unsafe { GetWindowThreadProcessId(hwnd, None) };
    if thread_id == 0 {
        return false;
    }

    let mut info = GUITHREADINFO {
        cbSize: size_of::<GUITHREADINFO>() as u32,
        ..Default::default()
    };
    // SAFETY: cbSize を初期化した有効な GUITHREADINFO へのポインタを渡す。
    if unsafe { GetGUIThreadInfo(thread_id, &mut info) }.is_err() {
        return false;
    }

    let busy_flags =
        GUI_INMOVESIZE.0 | GUI_INMENUMODE.0 | GUI_POPUPMENUMODE.0 | GUI_SYSTEMMENUMODE.0;
    (info.flags.0 & busy_flags) != 0
}

fn is_app_running(target_exe: &str) -> bool {
    struct SearchState<'a> {
        target: &'a str,
        found: bool,
    }

    unsafe extern "system" fn enum_find_target(hwnd: HWND, lparam: LPARAM) -> BOOL {
        // SAFETY: lparam は is_app_running 内の SearchState への有効なポインタ。
        let state = unsafe { &mut *(lparam.0 as *mut SearchState<'_>) };
        if !is_candidate_window(hwnd) {
            return BOOL(1);
        }
        if let Some(exe) = exe_name_for_hwnd(hwnd)
            && exe_names_equal(&exe, state.target)
        {
            state.found = true;
            return BOOL(0);
        }
        BOOL(1)
    }

    let mut state = SearchState {
        target: target_exe,
        found: false,
    };
    let ptr = (&mut state as *mut SearchState<'_>) as isize;
    // SAFETY: EnumWindows は同期実行されるため state の寿命は十分。
    unsafe {
        let _ = EnumWindows(Some(enum_find_target), LPARAM(ptr));
    }
    state.found
}

unsafe extern "system" fn enum_windows_collect(hwnd: HWND, lparam: LPARAM) -> BOOL {
    if !is_candidate_window(hwnd) {
        return BOOL(1);
    }

    let Some(exe_name) = exe_name_for_hwnd(hwnd) else {
        return BOOL(1);
    };
    let display_name = window_title(hwnd).unwrap_or_else(|| exe_name.clone());

    // SAFETY: lparam は list_running_apps 内の Vec<RunningApp> への有効なポインタ。
    let list = unsafe { &mut *(lparam.0 as *mut Vec<RunningApp>) };
    list.push(RunningApp {
        exe_name,
        display_name,
    });
    BOOL(1)
}

fn is_candidate_window(hwnd: HWND) -> bool {
    // SAFETY: Win32 API への読み取り専用問い合わせ。
    unsafe {
        if !IsWindowVisible(hwnd).as_bool() {
            return false;
        }
        let ex_style = GetWindowLongW(hwnd, GWL_EXSTYLE) as u32;
        if (ex_style & WS_EX_TOOLWINDOW.0) != 0 {
            return false;
        }
        GetWindowTextLengthW(hwnd) > 0
    }
}

fn window_title(hwnd: HWND) -> Option<String> {
    // SAFETY: GetWindowTextLengthW で必要な長さを取得して十分なバッファを確保する。
    unsafe {
        let len = GetWindowTextLengthW(hwnd);
        if len <= 0 {
            return None;
        }
        let mut buf = vec![0u16; (len as usize) + 1];
        let written = GetWindowTextW(hwnd, &mut buf);
        if written <= 0 {
            return None;
        }
        let title = String::from_utf16_lossy(&buf[..written as usize])
            .trim()
            .to_string();
        if title.is_empty() { None } else { Some(title) }
    }
}

fn foreground_window_and_exe() -> Option<(HWND, String)> {
    // SAFETY: GetForegroundWindow は現在の最前面ウィンドウを返す。
    let hwnd = unsafe { GetForegroundWindow() };
    if hwnd.0.is_null() {
        return None;
    }
    let exe = exe_name_for_hwnd(hwnd)?;
    Some((hwnd, exe))
}

fn process_id(hwnd: HWND) -> Option<u32> {
    let mut pid: u32 = 0;
    // SAFETY: pid への有効なポインタを渡す。
    unsafe {
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
    }
    (pid != 0).then_some(pid)
}

/// `pid`が本ツールより高い整合性レベル（管理者権限など）で動いているかどうか。
fn has_higher_integrity(pid: u32) -> bool {
    // SAFETY: 読み取り専用権限でプロセスを開く。
    let Ok(handle) = (unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }) else {
        return false;
    };
    let process = HandleGuard(handle);
    // SAFETY: 自プロセスの擬似ハンドルを返すだけで、解放は要らない。
    let own = integrity_level(unsafe { GetCurrentProcess() });
    match (integrity_level(process.0), own) {
        (Ok(target), Ok(own)) => target > own,
        // 強い権限のプロセスは、権限の情報を読むこと自体を拒む場合がある。
        (Err(err), Ok(_)) => err.code() == ERROR_ACCESS_DENIED.to_hresult(),
        (_, Err(_)) => false,
    }
}

fn integrity_level(process: HANDLE) -> windows::core::Result<u32> {
    let mut token = HANDLE::default();
    // SAFETY: 有効なプロセスハンドルと、ハンドルの書き込み先を渡す。
    unsafe { OpenProcessToken(process, TOKEN_QUERY, &mut token) }?;
    let token = HandleGuard(token);

    // TOKEN_MANDATORY_LABEL と、それが指す SID が続けて書かれる。要素を u64 にして境界をそろえる。
    let mut buf = [0u64; 32];
    let mut written = 0;
    // SAFETY: buf のポインタとバイト数を渡す。成功すると、ラベルの Sid は buf の中の有効な SID を指す。
    unsafe {
        GetTokenInformation(
            token.0,
            TokenIntegrityLevel,
            Some(buf.as_mut_ptr().cast()),
            size_of_val(&buf) as u32,
            &mut written,
        )?;
        let sid = (*buf.as_ptr().cast::<TOKEN_MANDATORY_LABEL>()).Label.Sid;
        let count = *GetSidSubAuthorityCount(sid);
        Ok(*GetSidSubAuthority(sid, u32::from(count).saturating_sub(1)))
    }
}

fn exe_name_for_hwnd(hwnd: HWND) -> Option<String> {
    let pid = process_id(hwnd)?;

    // SAFETY: 読み取り専用権限でプロセスを開く。
    let handle = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.ok()?;
    let _guard = HandleGuard(handle);

    let mut buf = vec![0u16; 1024];
    let mut size = buf.len() as u32;
    // SAFETY: buf のポインタと長さを渡す。
    let ok = unsafe {
        QueryFullProcessImageNameW(
            handle,
            PROCESS_NAME_FORMAT(0),
            PWSTR(buf.as_mut_ptr()),
            &mut size,
        )
    };
    if ok.is_err() || size == 0 {
        return None;
    }

    let full_path = String::from_utf16_lossy(&buf[..size as usize]);
    Path::new(&full_path)
        .file_name()
        .map(|name| name.to_string_lossy().into_owned())
}

fn is_vk_down(vk: u16) -> bool {
    // SAFETY: 指定仮想キーの現在状態を取得する。
    let state = unsafe { GetAsyncKeyState(i32::from(vk)) };
    (state as u16 & 0x8000) != 0
}

/// 画面上のカーソル位置（物理ピクセル）。
pub fn read_cursor_pos() -> (i32, i32) {
    let mut pt = POINT::default();
    // SAFETY: 有効な POINT 構造体へのポインタを渡す。
    if unsafe { GetCursorPos(&mut pt) }.is_ok() {
        (pt.x, pt.y)
    } else {
        (0, 0)
    }
}

pub fn pick_audio_file(title: &str) -> Option<std::path::PathBuf> {
    use std::ffi::OsString;
    use std::os::windows::ffi::OsStringExt;
    use windows::Win32::UI::Controls::Dialogs::{
        GetOpenFileNameW, OFN_FILEMUSTEXIST, OFN_NOCHANGEDIR, OFN_PATHMUSTEXIST, OPENFILENAMEW,
    };
    use windows::core::PCWSTR;

    let filter: Vec<u16> = "音声ファイル (WAV / MP3)\0*.wav;*.mp3\0\0"
        .encode_utf16()
        .collect();
    let title_wide: Vec<u16> = title.encode_utf16().chain(std::iter::once(0)).collect();
    let mut file_buf = vec![0u16; 32_768];

    let mut ofn = OPENFILENAMEW {
        lStructSize: std::mem::size_of::<OPENFILENAMEW>() as u32,
        // 操作ウィンドウを最前面に固定していても、ダイアログがその後ろに隠れないようにする。
        // SAFETY: 引数はなく、このスレッドの前面ウィンドウを返すだけ。
        hwndOwner: unsafe { GetActiveWindow() },
        lpstrFilter: PCWSTR(filter.as_ptr()),
        nFilterIndex: 1,
        lpstrFile: PWSTR(file_buf.as_mut_ptr()),
        nMaxFile: file_buf.len() as u32,
        lpstrTitle: PCWSTR(title_wide.as_ptr()),
        Flags: OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR,
        ..Default::default()
    };

    // SAFETY: filter / title_wide / file_buf は GetOpenFileNameW 実行中ずっと有効であり、
    // すべて NUL 終端（filter は二重 NUL 終端）されている。
    let ok = unsafe { GetOpenFileNameW(&mut ofn) }.as_bool();
    if !ok {
        return None;
    }

    let len = file_buf
        .iter()
        .position(|&c| c == 0)
        .unwrap_or(file_buf.len());
    if len == 0 {
        return None;
    }
    Some(std::path::PathBuf::from(OsString::from_wide(
        &file_buf[..len],
    )))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn process_with_the_same_rights_is_not_reported_as_blocked() {
        let own = integrity_level(unsafe { GetCurrentProcess() }).expect("integrity level");
        assert!(own > 0);
        assert!(!has_higher_integrity(std::process::id()));
    }
}
