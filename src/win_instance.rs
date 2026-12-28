use crate::app::WINDOW_TITLE;
use windows::Win32::Foundation::{
    CloseHandle, ERROR_ACCESS_DENIED, ERROR_ALREADY_EXISTS, GetLastError, HANDLE,
};
use windows::Win32::System::Threading::CreateMutexW;
use windows::Win32::UI::WindowsAndMessaging::{
    FindWindowW, IsIconic, SW_RESTORE, SetForegroundWindow, ShowWindowAsync,
};
use windows::core::{HSTRING, w};

const MUTEX_NAME: &str = r"Local\kaopuuq.draw-sound-player.single-instance";

/// このアプリが1つだけ動いていることを示す。破棄すると、次のアプリが起動できるようになる。
pub struct SingleInstance {
    _mutex: Option<OwnedHandle>,
}

struct OwnedHandle(HANDLE);

impl Drop for OwnedHandle {
    fn drop(&mut self) {
        // SAFETY: CreateMutexWで受け取った有効なハンドルを、ここで1回だけ閉じる。
        let _ = unsafe { CloseHandle(self.0) };
    }
}

impl SingleInstance {
    /// すでに起動中なら`None`を返す。確認そのものに失敗したときは、使えなくなるのを避けて起動を許す。
    pub fn acquire() -> Option<Self> {
        Self::acquire_named(MUTEX_NAME)
    }

    fn acquire_named(name: &str) -> Option<Self> {
        // SAFETY: 名前はNUL終端で、GetLastErrorは作成の直後に呼ぶ。
        let (created, last_error) = unsafe {
            let created = CreateMutexW(None, false, &HSTRING::from(name));
            (created, GetLastError())
        };
        match created {
            Ok(handle) => {
                let mutex = OwnedHandle(handle);
                (last_error != ERROR_ALREADY_EXISTS).then_some(Self {
                    _mutex: Some(mutex),
                })
            }
            // 管理者権限で起動中のアプリが持つミューテックスは開けない。
            Err(err) if err.code() == ERROR_ACCESS_DENIED.to_hresult() => None,
            Err(_) => Some(Self { _mutex: None }),
        }
    }
}

/// 起動中のアプリのウィンドウを、最小化されていれば元に戻して前面に出す。
pub fn show_running_window() {
    // SAFETY: 文字列はNUL終端で、ウィンドウが途中で閉じられても各呼び出しは失敗するだけである。
    unsafe {
        // "Window Class"は、eframeが使うwinitの既定のクラス名。
        if let Ok(hwnd) = FindWindowW(w!("Window Class"), &HSTRING::from(WINDOW_TITLE)) {
            if IsIconic(hwnd).as_bool() {
                let _ = ShowWindowAsync(hwnd, SW_RESTORE);
            }
            let _ = SetForegroundWindow(hwnd);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn second_instance_is_refused_until_first_one_is_released() {
        let name = format!(r"Local\draw-sound-player-test-{}", std::process::id());
        let first = SingleInstance::acquire_named(&name).expect("first instance");
        assert!(SingleInstance::acquire_named(&name).is_none());
        drop(first);
        assert!(SingleInstance::acquire_named(&name).is_some());
    }
}
