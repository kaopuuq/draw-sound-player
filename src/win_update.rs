use crate::update::{
    LATEST_RELEASE_URL, Version, checksum_url, current_version, extract_exe, newer_version,
    remove_old_exe, replace_error_message, replace_exe, verify_checksum, zip_url,
};
use eframe::egui;
use std::ffi::c_void;
use std::path::PathBuf;
use std::sync::mpsc::{Receiver, channel};
use std::thread;
use windows::Win32::Networking::WinHttp::{
    INTERNET_DEFAULT_HTTPS_PORT, WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, WINHTTP_DISABLE_REDIRECTS,
    WINHTTP_FLAG_SECURE, WINHTTP_OPTION_DISABLE_FEATURE, WINHTTP_QUERY_FLAG_NUMBER,
    WINHTTP_QUERY_LOCATION, WINHTTP_QUERY_STATUS_CODE, WinHttpCloseHandle, WinHttpConnect,
    WinHttpOpen, WinHttpOpenRequest, WinHttpQueryHeaders, WinHttpReadData, WinHttpReceiveResponse,
    WinHttpSendRequest, WinHttpSetOption,
};
use windows::Win32::Security::Cryptography::{BCRYPT_SHA256_ALG_HANDLE, BCryptHash};
use windows::core::{Error, HSTRING, PCWSTR, w};

const HTTP_OK: u32 = 200;

/// 新しいバージョンがあるかを裏で調べる。確認できなかったときも「なし」として扱う。
/// 結果をすぐ表示できるように、終わったら`ctx`の再描画を要求する。
pub fn start_check(ctx: egui::Context) -> Receiver<Option<Version>> {
    let (tx, rx) = channel();
    thread::spawn(move || {
        let newer = current_version().and_then(|current| {
            let page_url = HttpResponse::get(LATEST_RELEASE_URL, Redirect::Stop)
                .and_then(|response| response.location())
                .ok()?;
            newer_version(&page_url, current)
        });
        if let Ok(exe) = std::env::current_exe() {
            remove_old_exe(&exe);
        }
        let _ = tx.send(newer);
        ctx.request_repaint();
    });
    rx
}

/// 新しい`.exe`のダウンロードと置き換えを裏で行い、再起動に使う`.exe`のパスを返す。
/// 最小化中でも結果を受け取れるように、終わったら`ctx`の再描画を要求する。
pub fn start_install(version: Version, ctx: egui::Context) -> Receiver<Result<PathBuf, String>> {
    let (tx, rx) = channel();
    thread::spawn(move || {
        let _ = tx.send(install(version));
        ctx.request_repaint();
    });
    rx
}

fn install(version: Version) -> Result<PathBuf, String> {
    let download = |url: String| {
        HttpResponse::get(&url, Redirect::Follow)
            .and_then(|response| response.body())
            .map_err(|err| format!("新しいバージョンのダウンロードに失敗しました ({err})"))
    };
    let checksum_file = download(checksum_url(version))?;
    let zip = download(zip_url(version))?;
    verify_checksum(&checksum_file, sha256(&zip)?)?;
    let new_exe = extract_exe(&zip)?;
    std::env::current_exe()
        .and_then(|exe| replace_exe(&exe, &new_exe).map(|()| exe))
        .map_err(|err| replace_error_message(&err))
}

fn sha256(data: &[u8]) -> Result<[u8; 32], String> {
    let mut hash = [0; 32];
    // SAFETY: 渡すスライスは呼び出しの間ずっと有効で、出力の長さはSHA-256の32バイトと一致する。
    unsafe { BCryptHash(BCRYPT_SHA256_ALG_HANDLE, None, data, &mut hash) }
        .ok()
        .map_err(|err| format!("ダウンロードしたファイルを確認できませんでした ({err})"))?;
    Ok(hash)
}

struct HttpHandle(*mut c_void);

impl HttpHandle {
    fn new(raw: *mut c_void) -> Result<Self, String> {
        if raw.is_null() {
            Err(Error::from_thread().to_string())
        } else {
            Ok(Self(raw))
        }
    }
}

impl Drop for HttpHandle {
    fn drop(&mut self) {
        // SAFETY: self.0はWinHTTPから受け取った有効なハンドルで、ここで1回だけ閉じる。
        let _ = unsafe { WinHttpCloseHandle(self.0) };
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Redirect {
    Follow,
    Stop,
}

/// GETの応答。ハンドルはフィールドの宣言順に閉じられる。
struct HttpResponse {
    request: HttpHandle,
    _connection: HttpHandle,
    _session: HttpHandle,
}

impl HttpResponse {
    fn get(url: &str, redirect: Redirect) -> Result<Self, String> {
        let (host, path) = url
            .strip_prefix("https://")
            .and_then(|rest| rest.split_once('/'))
            .ok_or_else(|| format!("URLの形式が正しくありません: {url}"))?;
        let host = HSTRING::from(host);
        let path = HSTRING::from(format!("/{path}"));

        // SAFETY: 渡す文字列はすべてNUL終端で、ハンドルとバッファは各呼び出しの間ずっと有効である。
        unsafe {
            let session = HttpHandle::new(WinHttpOpen(
                w!("draw-sound-player"),
                WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY,
                PCWSTR::null(),
                PCWSTR::null(),
                0,
            ))?;
            let connection = HttpHandle::new(WinHttpConnect(
                session.0,
                &host,
                INTERNET_DEFAULT_HTTPS_PORT,
                0,
            ))?;
            let request = HttpHandle::new(WinHttpOpenRequest(
                connection.0,
                w!("GET"),
                &path,
                PCWSTR::null(),
                PCWSTR::null(),
                std::ptr::null(),
                WINHTTP_FLAG_SECURE,
            ))?;
            if redirect == Redirect::Stop {
                WinHttpSetOption(
                    Some(request.0),
                    WINHTTP_OPTION_DISABLE_FEATURE,
                    Some(&WINHTTP_DISABLE_REDIRECTS.to_ne_bytes()),
                )
                .map_err(|err| err.to_string())?;
            }
            WinHttpSendRequest(request.0, None, None, 0, 0, 0).map_err(|err| err.to_string())?;
            WinHttpReceiveResponse(request.0, std::ptr::null_mut())
                .map_err(|err| err.to_string())?;

            Ok(Self {
                request,
                _connection: connection,
                _session: session,
            })
        }
    }

    /// 転送先を示す`Location`ヘッダー。
    fn location(&self) -> Result<String, String> {
        let mut location = [0u16; 2048];
        let mut byte_len = size_of_val(&location) as u32;
        // SAFETY: locationは呼び出しの間ずっと有効で、byte_lenはそのバイト数を表す。
        unsafe {
            WinHttpQueryHeaders(
                self.request.0,
                WINHTTP_QUERY_LOCATION,
                PCWSTR::null(),
                Some(location.as_mut_ptr().cast()),
                &mut byte_len,
                std::ptr::null_mut(),
            )
        }
        .map_err(|err| err.to_string())?;
        // 成功すると、byte_lenには終端のNULを除いたバイト数が入る。
        Ok(String::from_utf16_lossy(
            &location[..byte_len as usize / size_of::<u16>()],
        ))
    }

    fn status(&self) -> Result<u32, String> {
        let mut status = 0u32;
        let mut byte_len = size_of::<u32>() as u32;
        // SAFETY: statusは呼び出しの間ずっと有効で、byte_lenはそのバイト数を表す。
        unsafe {
            WinHttpQueryHeaders(
                self.request.0,
                WINHTTP_QUERY_STATUS_CODE | WINHTTP_QUERY_FLAG_NUMBER,
                PCWSTR::null(),
                Some((&raw mut status).cast()),
                &mut byte_len,
                std::ptr::null_mut(),
            )
        }
        .map_err(|err| err.to_string())?;
        Ok(status)
    }

    fn body(&self) -> Result<Vec<u8>, String> {
        let status = self.status()?;
        if status != HTTP_OK {
            return Err(format!("HTTP {status}"));
        }

        let mut body = Vec::new();
        let mut chunk = vec![0u8; 64 * 1024];
        loop {
            let mut read = 0u32;
            // SAFETY: chunkは呼び出しの間ずっと有効で、その長さを超えて書き込まれることはない。
            unsafe {
                WinHttpReadData(
                    self.request.0,
                    chunk.as_mut_ptr().cast(),
                    chunk.len() as u32,
                    &mut read,
                )
            }
            .map_err(|err| err.to_string())?;
            if read == 0 {
                return Ok(body);
            }
            body.extend_from_slice(&chunk[..read as usize]);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha256_matches_published_test_vector() {
        // FIPS 180-2の例。
        let expected = b"ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
        let hash = sha256(b"abc").expect("sha256");
        assert_eq!(verify_checksum(expected, hash), Ok(()));
    }
}
