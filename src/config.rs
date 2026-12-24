use serde::{Deserialize, Serialize};
use std::fs;
use std::io::ErrorKind;
use std::path::{Path, PathBuf};

pub const DEFAULT_VOLUME_PERCENT: u8 = 20;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppConfig {
    #[serde(default)]
    pub target_exe: Option<String>,
    #[serde(default)]
    pub target_display_name: Option<String>,
    #[serde(default)]
    pub custom_wav_path: Option<PathBuf>,
    #[serde(default = "default_volume_percent")]
    pub volume_percent: u8,
    #[serde(default = "default_ignore_ui_cursor")]
    pub ignore_ui_cursor: bool,
}

fn default_volume_percent() -> u8 {
    DEFAULT_VOLUME_PERCENT
}

fn default_ignore_ui_cursor() -> bool {
    true
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            target_exe: None,
            target_display_name: None,
            custom_wav_path: None,
            volume_percent: DEFAULT_VOLUME_PERCENT,
            ignore_ui_cursor: true,
        }
    }
}

impl AppConfig {
    pub fn sanitized(mut self) -> Self {
        self.volume_percent = self.volume_percent.min(100);
        self.target_exe = self
            .target_exe
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        if self.target_exe.is_none() {
            self.target_display_name = None;
        } else {
            self.target_display_name = self
                .target_display_name
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty());
        }
        self.custom_wav_path = self.custom_wav_path.filter(|p| !p.as_os_str().is_empty());
        self
    }

    pub fn volume_gain(&self) -> f32 {
        f32::from(self.volume_percent.min(100)) / 100.0
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfigLoadResult {
    pub config: AppConfig,
    pub warning: Option<String>,
}

pub fn default_config_path() -> Option<PathBuf> {
    directories::ProjectDirs::from("", "", "draw-sound-player")
        .map(|dirs| dirs.config_dir().join("config.json"))
}

pub fn load_config(path: &Path) -> ConfigLoadResult {
    match fs::read_to_string(path) {
        Ok(text) => match serde_json::from_str::<AppConfig>(&text) {
            Ok(config) => ConfigLoadResult {
                config: config.sanitized(),
                warning: None,
            },
            Err(err) => ConfigLoadResult {
                config: AppConfig::default(),
                warning: Some(format!(
                    "設定ファイルの形式が正しくないため初期設定で起動しました ({err})"
                )),
            },
        },
        Err(err) if err.kind() == ErrorKind::NotFound => ConfigLoadResult {
            config: AppConfig::default(),
            warning: None,
        },
        Err(err) => ConfigLoadResult {
            config: AppConfig::default(),
            warning: Some(format!(
                "設定ファイルを読み込めなかったため初期設定で起動しました ({err})"
            )),
        },
    }
}

pub fn save_config(path: &Path, config: &AppConfig) -> Result<(), String> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)
            .map_err(|err| format!("設定フォルダの作成に失敗しました: {err}"))?;
    }
    let clean = config.clone().sanitized();
    let json = serde_json::to_string_pretty(&clean)
        .map_err(|err| format!("設定の変換に失敗しました: {err}"))?;
    fs::write(path, json).map_err(|err| format!("設定ファイルの保存に失敗しました: {err}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn unique_temp_path(label: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("system time before unix epoch")
            .as_nanos();
        std::env::temp_dir()
            .join(format!("draw-sound-player-test-{label}-{nanos}"))
            .join("config.json")
    }

    #[test]
    fn missing_config_returns_default_without_warning() {
        let path = unique_temp_path("missing");
        let result = load_config(&path);
        assert_eq!(result.config, AppConfig::default());
        assert_eq!(result.config.volume_percent, 20);
        assert!(result.warning.is_none());
    }

    #[test]
    fn save_and_load_roundtrip_preserves_settings() {
        let path = unique_temp_path("roundtrip");
        let config = AppConfig {
            target_exe: Some("CLIPStudioPaint.exe".to_string()),
            target_display_name: Some("CLIP STUDIO PAINT".to_string()),
            custom_wav_path: Some(PathBuf::from("C:/sounds/pencil.wav")),
            volume_percent: 65,
            ignore_ui_cursor: false,
        };

        save_config(&path, &config).expect("save should succeed");
        let loaded = load_config(&path);
        assert_eq!(loaded.config, config);
        assert!(loaded.warning.is_none());

        let _ = fs::remove_dir_all(path.parent().expect("has parent"));
    }

    #[test]
    fn broken_json_falls_back_to_default_with_warning() {
        let path = unique_temp_path("broken");
        fs::create_dir_all(path.parent().expect("has parent")).expect("mkdir");
        fs::write(&path, "{ invalid json").expect("write");

        let loaded = load_config(&path);
        assert_eq!(loaded.config, AppConfig::default());
        assert!(loaded.warning.is_some());

        let _ = fs::remove_dir_all(path.parent().expect("has parent"));
    }

    #[test]
    fn out_of_range_volume_and_blank_strings_are_sanitized() {
        let path = unique_temp_path("sanitize");
        fs::create_dir_all(path.parent().expect("has parent")).expect("mkdir");
        fs::write(
            &path,
            r#"{"target_exe":"   ","target_display_name":"Foo","custom_wav_path":"","volume_percent":250}"#,
        )
        .expect("write");

        let loaded = load_config(&path);
        assert_eq!(loaded.config.volume_percent, 100);
        assert!(loaded.config.ignore_ui_cursor);
        assert!(loaded.config.target_exe.is_none());
        assert!(loaded.config.target_display_name.is_none());
        assert!(loaded.config.custom_wav_path.is_none());
        assert!(loaded.warning.is_none());

        let _ = fs::remove_dir_all(path.parent().expect("has parent"));
    }
}
