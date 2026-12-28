use flate2::Crc;
use flate2::read::DeflateDecoder;
use std::fmt;
use std::fs;
use std::io::{self, Read};
use std::path::{Path, PathBuf};

/// 開くと最新リリースのページ（`…/releases/tag/v1.2.3`）へ転送されるURL。
pub const LATEST_RELEASE_URL: &str = "https://github.com/kaopuuq/draw-sound-player/releases/latest";
const EXE_NAME_IN_ZIP: &str = "draw-sound-player.exe";

/// `v1.2.3`形式のバージョン。リリースのタグ名と、ビルド時に埋め込む値で使う。
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub struct Version(u64, u64, u64);

impl Version {
    pub fn parse(tag: &str) -> Option<Self> {
        let mut parts = tag.strip_prefix('v')?.split('.').map(str::parse);
        let version = Self(
            parts.next()?.ok()?,
            parts.next()?.ok()?,
            parts.next()?.ok()?,
        );
        parts.next().is_none().then_some(version)
    }
}

impl fmt::Display for Version {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "v{}.{}.{}", self.0, self.1, self.2)
    }
}

/// リリース用ビルドで埋め込まれたバージョン。手元のビルドでは`None`になる。
pub fn current_version() -> Option<Version> {
    option_env!("DRAW_SOUND_PLAYER_VERSION").and_then(Version::parse)
}

/// 最新リリースのページのURLからバージョンを読み、`current`より新しければ返す。
pub fn newer_version(latest_page_url: &str, current: Version) -> Option<Version> {
    let (_, tag) = latest_page_url.rsplit_once("/releases/tag/")?;
    Version::parse(tag).filter(|latest| *latest > current)
}

/// 配布用ZIPのURL。ファイル名は`.github/workflows/release.yml`の付け方に合わせる。
pub fn zip_url(version: Version) -> String {
    format!(
        "https://github.com/kaopuuq/draw-sound-player/releases/download/{version}/draw-sound-player-{version}-windows-x64.zip"
    )
}

/// 配布用ZIPから`.exe`を取り出す。
pub fn extract_exe(zip: &[u8]) -> Result<Vec<u8>, String> {
    find_and_inflate(zip, EXE_NAME_IN_ZIP.as_bytes())
        .ok_or_else(|| "ダウンロードしたファイルが壊れています".to_string())
}

/// ZIP末尾の目次から`name`を探して展開し、サイズとCRCが一致したものだけを返す。
fn find_and_inflate(zip: &[u8], name: &[u8]) -> Option<Vec<u8>> {
    let u16_at = |pos: usize| {
        Some(usize::from(u16::from_le_bytes(
            *zip.get(pos..)?.first_chunk()?,
        )))
    };
    let u32_at = |pos: usize| Some(u32::from_le_bytes(*zip.get(pos..)?.first_chunk()?));

    let end = zip.windows(4).rposition(|sig| sig == b"PK\x05\x06")?;
    let mut entry = u32_at(end + 16)? as usize;
    while zip.get(entry..)?.starts_with(b"PK\x01\x02") {
        let name_len = u16_at(entry + 28)?;
        if zip.get(entry + 46..entry + 46 + name_len)? == name {
            let crc = u32_at(entry + 16)?;
            let compressed_len = u32_at(entry + 20)? as usize;
            let original_len = u32_at(entry + 24)? as usize;
            let local = u32_at(entry + 42)? as usize;
            let data = local + 30 + u16_at(local + 26)? + u16_at(local + 28)?;

            let mut out = Vec::new();
            DeflateDecoder::new(zip.get(data..data + compressed_len)?)
                .read_to_end(&mut out)
                .ok()?;
            let mut actual = Crc::new();
            actual.update(&out);
            return (out.len() == original_len && actual.sum() == crc).then_some(out);
        }
        entry += 46 + name_len + u16_at(entry + 30)? + u16_at(entry + 32)?;
    }
    None
}

/// 実行中の`.exe`を新しい内容に置き換える。失敗したら元の`.exe`のまま残す。
pub fn replace_exe(exe: &Path, new_exe: &[u8]) -> io::Result<()> {
    let new_path = with_suffix(exe, ".new");
    let old_path = with_suffix(exe, ".old");
    fs::write(&new_path, new_exe)?;
    swap_files(exe, &new_path, &old_path).inspect_err(|_| {
        let _ = fs::remove_file(&new_path);
    })
}

/// `exe`を`old_path`へ退避して`new_path`を`exe`にする。失敗したら`exe`を元に戻す。
/// Windowsでは実行中の`.exe`を上書きも削除もできないが、名前は変えられる。
fn swap_files(exe: &Path, new_path: &Path, old_path: &Path) -> io::Result<()> {
    fs::rename(exe, old_path)?;
    fs::rename(new_path, exe).inspect_err(|_| {
        let _ = fs::rename(old_path, exe);
    })
}

/// 前回の更新で残った古い`.exe`を消す。
pub fn remove_old_exe(exe: &Path) {
    let _ = fs::remove_file(with_suffix(exe, ".old"));
}

/// パスの末尾に`suffix`を付けた、同じフォルダのパス。
pub(crate) fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut name = path.as_os_str().to_owned();
    name.push(suffix);
    PathBuf::from(name)
}

#[cfg(test)]
mod tests {
    use super::*;

    // Pythonのzipfileで作ったZIP。readme.txt（"hello"）とdraw-sound-player.exe（"new version exe"）を含む。
    const SAMPLE_ZIP: &[u8] = b"\
PK\x03\x04\x14\x00\x00\x00\x08\x00\x00\x00\x99\x5d\x86\xa6\x10\x36\x07\x00\x00\x00\x05\x00\x00\x00\x0a\x00\x00\x00readme.txt\
\xcb\x48\xcd\xc9\xc9\x07\x00\
PK\x03\x04\x14\x00\x00\x00\x08\x00\x00\x00\x99\x5d\xfc\x89\x1b\x87\x11\x00\x00\x00\x0f\x00\x00\x00\x15\x00\x00\x00draw-sound-player.exe\
\xcb\x4b\x2d\x57\x28\x4b\x2d\x2a\xce\xcc\xcf\x53\x48\xad\x48\x05\x00\
PK\x01\x02\x14\x03\x14\x00\x00\x00\x08\x00\x00\x00\x99\x5d\x86\xa6\x10\x36\x07\x00\x00\x00\x05\x00\x00\x00\x0a\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x80\x01\x00\x00\x00\x00readme.txt\
PK\x01\x02\x14\x03\x14\x00\x00\x00\x08\x00\x00\x00\x99\x5d\xfc\x89\x1b\x87\x11\x00\x00\x00\x0f\x00\x00\x00\x15\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x00\x80\x01\x2f\x00\x00\x00draw-sound-player.exe\
PK\x05\x06\x00\x00\x00\x00\x02\x00\x02\x00\x7b\x00\x00\x00\x73\x00\x00\x00\x00\x00";

    fn version(tag: &str) -> Version {
        Version::parse(tag).expect("valid version")
    }

    #[test]
    fn versions_are_compared_as_numbers() {
        assert!(version("v0.10.0") > version("v0.9.9"));
        assert!(version("v1.0.0") > version("v0.99.99"));
        assert!(version("v0.6.4") > version("v0.6.3"));
        assert_eq!(Version::parse("0.6.3"), None);
        assert_eq!(Version::parse("v0.6"), None);
        assert_eq!(Version::parse("v0.6.3-beta"), None);
    }

    #[test]
    fn only_a_newer_release_is_offered() {
        let page = "https://github.com/kaopuuq/draw-sound-player/releases/tag/v0.7.0";
        assert_eq!(
            newer_version(page, version("v0.6.3")),
            Some(version("v0.7.0"))
        );
        assert_eq!(newer_version(page, version("v0.7.0")), None);
        assert_eq!(newer_version(page, version("v0.8.0")), None);
        assert_eq!(
            newer_version("https://github.com/login", version("v0.6.3")),
            None
        );
    }

    #[test]
    fn zip_url_matches_published_asset() {
        assert_eq!(
            zip_url(version("v0.6.3")),
            "https://github.com/kaopuuq/draw-sound-player/releases/download/v0.6.3/draw-sound-player-v0.6.3-windows-x64.zip"
        );
    }

    #[test]
    fn exe_is_extracted_from_zip() {
        assert_eq!(
            extract_exe(SAMPLE_ZIP).as_deref(),
            Ok(&b"new version exe"[..])
        );
    }

    #[test]
    fn broken_zip_is_rejected() {
        let truncated = &SAMPLE_ZIP[..SAMPLE_ZIP.len() / 2];
        assert!(extract_exe(truncated).is_err());

        // 目次の最後の項目（.exe）のCRCだけを変え、中身と食い違わせる。
        let mut crc_mismatch = SAMPLE_ZIP.to_vec();
        let exe_entry = SAMPLE_ZIP
            .windows(4)
            .rposition(|sig| sig == b"PK\x01\x02")
            .expect("central directory entry");
        crc_mismatch[exe_entry + 16] ^= 1;
        assert!(extract_exe(&crc_mismatch).is_err());
    }

    fn temp_dir(label: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "draw-sound-player-update-{label}-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).expect("mkdir");
        dir
    }

    fn file_names(dir: &Path) -> Vec<String> {
        let mut names: Vec<String> = fs::read_dir(dir)
            .expect("read_dir")
            .map(|e| e.expect("entry").file_name().into_string().expect("utf-8"))
            .collect();
        names.sort();
        names
    }

    #[test]
    fn replaced_exe_keeps_its_path_and_old_one_is_removed_later() {
        let dir = temp_dir("replace");
        let exe = dir.join("お絵描き音.exe");
        fs::write(&exe, b"old").expect("write");

        replace_exe(&exe, b"new").expect("replace");
        assert_eq!(fs::read(&exe).expect("read"), b"new");

        remove_old_exe(&exe);
        assert_eq!(file_names(&dir), ["お絵描き音.exe"]);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn exe_stays_as_is_when_replacement_fails() {
        let dir = temp_dir("fail");
        let exe = dir.join("app.exe");
        fs::write(&exe, b"old").expect("write");
        // 退避先の名前がフォルダで塞がっていると、名前の変更に失敗する。
        fs::create_dir_all(dir.join("app.exe.old").join("blocked")).expect("mkdir");

        assert!(replace_exe(&exe, b"new").is_err());
        assert_eq!(fs::read(&exe).expect("read"), b"old");
        assert_eq!(file_names(&dir), ["app.exe", "app.exe.old"]);

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn exe_is_restored_when_new_file_cannot_take_its_place() {
        let dir = temp_dir("restore");
        let exe = dir.join("app.exe");
        fs::write(&exe, b"old").expect("write");
        let missing_new = dir.join("app.exe.new");

        assert!(swap_files(&exe, &missing_new, &dir.join("app.exe.old")).is_err());
        assert_eq!(fs::read(&exe).expect("read"), b"old");
        assert_eq!(file_names(&dir), ["app.exe"]);

        let _ = fs::remove_dir_all(&dir);
    }

    #[cfg(windows)]
    #[test]
    fn running_exe_can_be_replaced() {
        let dir = temp_dir("更新 テスト");
        let exe = dir.join("実行中 app.exe");
        let system_root = std::env::var_os("SystemRoot").expect("SystemRoot");
        fs::copy(
            Path::new(&system_root).join("System32").join("cmd.exe"),
            &exe,
        )
        .expect("copy cmd.exe");
        // 標準入力を開いたままにして、置き換えの間ずっと実行中にする。
        let mut running = std::process::Command::new(&exe)
            .arg("/k")
            .stdin(std::process::Stdio::piped())
            .stdout(std::process::Stdio::null())
            .spawn()
            .expect("spawn");

        let replaced = replace_exe(&exe, b"new");
        let still_running = running.try_wait().expect("try_wait").is_none();
        let _ = running.kill();
        let _ = running.wait();

        replaced.expect("replace");
        assert!(still_running);
        assert_eq!(fs::read(&exe).expect("read"), b"new");

        let _ = fs::remove_dir_all(&dir);
    }
}
