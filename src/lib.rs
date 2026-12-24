pub mod audio_data;
pub mod audio_engine;
pub mod config;
pub mod detector;
pub mod platform;
pub mod tools;

#[cfg(windows)]
pub mod app;
#[cfg(windows)]
pub mod audio_output;
#[cfg(windows)]
pub mod win_monitor;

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
}
