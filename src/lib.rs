pub mod audio_data;
pub mod audio_engine;
pub mod audio_link;
pub mod config;
pub mod crash_log;
pub mod detector;
pub mod pacing;
pub mod platform;
pub mod tools;
pub mod update;

#[cfg(windows)]
pub mod app;
#[cfg(windows)]
pub mod audio_output;
#[cfg(windows)]
pub mod win_instance;
#[cfg(windows)]
pub mod win_monitor;
#[cfg(windows)]
pub mod win_update;

pub fn app_name() -> &'static str {
    "draw-sound-player"
}

#[cfg(test)]
mod tests {
    use super::app_name;

    #[test]
    fn app_name_is_non_empty() {
        assert_eq!(app_name(), "draw-sound-player");
    }

    #[test]
    fn bundled_app_icons_have_valid_headers() {
        const ICON_PNG: &[u8] = include_bytes!("../assets/icon.png");
        const ICON_ICO: &[u8] = include_bytes!("../assets/icon.ico");

        assert!(ICON_PNG.starts_with(b"\x89PNG\r\n\x1a\n"));
        assert!(ICON_ICO.len() >= 22);
        assert_eq!(u16::from_le_bytes([ICON_ICO[0], ICON_ICO[1]]), 0);
        assert_eq!(u16::from_le_bytes([ICON_ICO[2], ICON_ICO[3]]), 1);
        let entry_count = u16::from_le_bytes([ICON_ICO[4], ICON_ICO[5]]);
        assert!(entry_count >= 1);
    }
}
