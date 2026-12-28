use crate::config::default_config_path;
use std::fs::{self, OpenOptions};
use std::io::{self, Write};
use std::panic::{self, PanicHookInfo};
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

const LOG_FILE_NAME: &str = "crash.log";
/// これを超えたら、次に書くときに古い記録を捨てる。
const MAX_LOG_BYTES: u64 = 64 * 1024;

/// パニックが起きたら、設定ファイルと同じフォルダの`crash.log`に記録する。
pub fn install_panic_hook() {
    let previous = panic::take_hook();
    panic::set_hook(Box::new(move |info| {
        record(&panic_summary(info));
        previous(info);
    }));
}

/// 記録に失敗しても何もしない。異常終了の途中で呼ばれるため、ここで新たな失敗を起こさない。
pub fn record(summary: &str) {
    if let Some(path) = log_path(default_config_path().as_deref()) {
        let entry = format_entry(
            SystemTime::now(),
            option_env!("DRAW_SOUND_PLAYER_VERSION"),
            summary,
        );
        let _ = append(&path, &entry);
    }
}

fn log_path(config_path: Option<&Path>) -> Option<PathBuf> {
    config_path.map(|path| path.with_file_name(LOG_FILE_NAME))
}

fn panic_summary(info: &PanicHookInfo<'_>) -> String {
    let message = info
        .payload_as_str()
        .unwrap_or("（メッセージを取得できませんでした）");
    match info.location() {
        Some(at) => format!(
            "{message}\n場所: {}:{}:{}",
            at.file(),
            at.line(),
            at.column()
        ),
        None => message.to_string(),
    }
}

fn format_entry(now: SystemTime, version: Option<&str>, summary: &str) -> String {
    let version = version.filter(|v| !v.is_empty()).unwrap_or("開発用ビルド");
    format!("[{}] {version}\n{summary}\n\n", format_utc(now))
}

fn format_utc(time: SystemTime) -> String {
    let secs = time
        .duration_since(UNIX_EPOCH)
        .map_or(0, |elapsed| elapsed.as_secs());
    let (year, month, day) = civil_date(secs / 86_400);
    let (hour, minute, second) = (secs / 3600 % 24, secs / 60 % 60, secs % 60);
    format!("{year:04}-{month:02}-{day:02} {hour:02}:{minute:02}:{second:02} UTC")
}

/// 1970年1月1日からの日数を、グレゴリオ暦の年月日に直す。
fn civil_date(mut days: u64) -> (u64, u64, u64) {
    let is_leap =
        |year: u64| year.is_multiple_of(4) && !year.is_multiple_of(100) || year.is_multiple_of(400);
    let mut year = 1970;
    loop {
        let year_days = if is_leap(year) { 366 } else { 365 };
        if days < year_days {
            break;
        }
        days -= year_days;
        year += 1;
    }
    let february = if is_leap(year) { 29 } else { 28 };
    let mut month = 1;
    for month_days in [31, february, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31] {
        if days < month_days {
            break;
        }
        days -= month_days;
        month += 1;
    }
    (year, month, days + 1)
}

fn append(path: &Path, entry: &str) -> io::Result<()> {
    if let Some(parent) = path.parent() {
        fs::create_dir_all(parent)?;
    }
    let too_large = fs::metadata(path).is_ok_and(|meta| meta.len() > MAX_LOG_BYTES);
    OpenOptions::new()
        .create(true)
        .write(true)
        .append(!too_large)
        .truncate(too_large)
        .open(path)?
        .write_all(entry.as_bytes())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn temp_dir(label: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "draw-sound-player-crash-{label}-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn entry_has_time_version_and_summary() {
        let leap_day = UNIX_EPOCH + Duration::from_secs(1_709_210_096);
        let entry = format_entry(
            leap_day,
            Some("v1.2.3"),
            "落ちました\n場所: src/app.rs:10:5",
        );
        assert_eq!(
            entry,
            "[2024-02-29 12:34:56 UTC] v1.2.3\n落ちました\n場所: src/app.rs:10:5\n\n"
        );
    }

    #[test]
    fn dates_are_correct_around_month_and_year_ends() {
        assert_eq!(format_utc(UNIX_EPOCH), "1970-01-01 00:00:00 UTC");
        let at = |secs| format_utc(UNIX_EPOCH + Duration::from_secs(secs));
        assert_eq!(at(951_782_399), "2000-02-28 23:59:59 UTC");
        assert_eq!(at(951_782_400), "2000-02-29 00:00:00 UTC");
        assert_eq!(at(1_798_761_599), "2026-12-31 23:59:59 UTC");
        assert_eq!(at(1_798_761_600), "2027-01-01 00:00:00 UTC");
    }

    #[test]
    fn log_is_placed_next_to_config() {
        assert_eq!(
            log_path(Some(&Path::new("設定").join("config.json"))),
            Some(Path::new("設定").join("crash.log"))
        );
        assert_eq!(log_path(None), None);
    }

    #[test]
    fn entries_are_kept_until_log_grows_too_large() {
        let dir = temp_dir("append");
        let path = dir.join("config").join("crash.log");

        append(&path, "1件目\n").expect("folder is created");
        append(&path, "2件目\n").expect("append");
        assert_eq!(fs::read_to_string(&path).expect("read"), "1件目\n2件目\n");

        fs::write(&path, vec![b'x'; MAX_LOG_BYTES as usize + 1]).expect("write");
        append(&path, "3件目\n").expect("append");
        assert_eq!(fs::read_to_string(&path).expect("read"), "3件目\n");

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn unwritable_log_is_reported_without_panicking() {
        let dir = temp_dir("unwritable");
        // ログの名前がフォルダで塞がっている。
        let path = dir.join("crash.log");
        fs::create_dir_all(&path).expect("mkdir");
        assert!(append(&path, "記録").is_err());
        let _ = fs::remove_dir_all(&dir);
    }
}
