use crate::tools::{ToolPreset, sanitize_tools};
use crate::update::with_suffix;
use serde::{Deserialize, Serialize};
use std::fs::{self, File};
use std::io::{self, ErrorKind, Write};
use std::path::{Path, PathBuf};

pub const DEFAULT_VOLUME_PERCENT: u8 = 20;
pub const DEFAULT_SPEED_VOLUME_STRENGTH: u8 = 50;
pub const DEFAULT_SPEED_PITCH_STRENGTH: u8 = 50;
pub const DEFAULT_PAN_STRENGTH: u8 = 60;

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct AppConfig {
    #[serde(default)]
    pub target_exe: Option<String>,
    #[serde(default)]
    pub target_display_name: Option<String>,
    /// 旧バージョンからの移行専用フィールド（新規保存時は `tools` に格納する）
    #[serde(default, skip_serializing)]
    pub custom_wav_path: Option<PathBuf>,
    #[serde(default = "default_volume_percent")]
    pub volume_percent: u8,
    #[serde(default = "default_true")]
    pub ignore_ui_cursor: bool,
    #[serde(default = "default_true")]
    pub suppress_modifier_keys: bool,
    #[serde(default)]
    pub always_on_top: bool,
    #[serde(default = "default_true")]
    pub speed_volume_enabled: bool,
    #[serde(default = "default_speed_volume_strength")]
    pub speed_volume_strength: u8,
    #[serde(default = "default_true")]
    pub speed_pitch_enabled: bool,
    #[serde(default = "default_speed_pitch_strength")]
    pub speed_pitch_strength: u8,
    #[serde(default = "default_true")]
    pub pan_enabled: bool,
    #[serde(default = "default_pan_strength")]
    pub pan_strength: u8,
    #[serde(default)]
    pub tools: Vec<ToolPreset>,
    #[serde(default)]
    pub active_tool_index: usize,
}

fn default_volume_percent() -> u8 {
    DEFAULT_VOLUME_PERCENT
}

fn default_true() -> bool {
    true
}

fn default_speed_volume_strength() -> u8 {
    DEFAULT_SPEED_VOLUME_STRENGTH
}

fn default_speed_pitch_strength() -> u8 {
    DEFAULT_SPEED_PITCH_STRENGTH
}

fn default_pan_strength() -> u8 {
    DEFAULT_PAN_STRENGTH
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            target_exe: None,
            target_display_name: None,
            custom_wav_path: None,
            volume_percent: DEFAULT_VOLUME_PERCENT,
            ignore_ui_cursor: true,
            suppress_modifier_keys: true,
            always_on_top: false,
            speed_volume_enabled: true,
            speed_volume_strength: DEFAULT_SPEED_VOLUME_STRENGTH,
            speed_pitch_enabled: true,
            speed_pitch_strength: DEFAULT_SPEED_PITCH_STRENGTH,
            pan_enabled: true,
            pan_strength: DEFAULT_PAN_STRENGTH,
            tools: vec![ToolPreset::default_preset()],
            active_tool_index: 0,
        }
    }
}

impl AppConfig {
    pub fn sanitized(mut self) -> Self {
        self.volume_percent = self.volume_percent.min(100);
        self.speed_volume_strength = self.speed_volume_strength.min(100);
        self.speed_pitch_strength = self.speed_pitch_strength.min(100);
        self.pan_strength = self.pan_strength.min(100);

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

        let legacy_wav = self
            .custom_wav_path
            .take()
            .filter(|p| !p.as_os_str().is_empty());
        self.tools = sanitize_tools(self.tools, legacy_wav);
        if self.active_tool_index >= self.tools.len() {
            self.active_tool_index = 0;
        }
        self
    }

    pub fn volume_gain(&self) -> f32 {
        f32::from(self.volume_percent.min(100)) / 100.0
    }

    pub fn active_tool(&self) -> &ToolPreset {
        &self.tools[self.active_tool_index.min(self.tools.len() - 1)]
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ConfigLoadResult {
    pub config: AppConfig,
    pub warning: Option<String>,
    /// 保存してよいか。読み込めなかった元のファイルを退避できなかったときは、上書きして失わせないように`false`にする。
    pub can_save: bool,
}

pub fn default_config_path() -> Option<PathBuf> {
    #[cfg(windows)]
    {
        std::env::var_os("APPDATA")
            .filter(|v| !v.is_empty())
            .map(|appdata| {
                PathBuf::from(appdata)
                    .join("draw-sound-player")
                    .join("config")
                    .join("config.json")
            })
    }

    #[cfg(not(windows))]
    {
        let base = std::env::var_os("XDG_CONFIG_HOME")
            .filter(|v| !v.is_empty())
            .map(PathBuf::from)
            .or_else(|| {
                std::env::var_os("HOME")
                    .filter(|v| !v.is_empty())
                    .map(|home| PathBuf::from(home).join(".config"))
            })?;
        Some(base.join("draw-sound-player").join("config.json"))
    }
}

pub fn load_config(path: &Path) -> ConfigLoadResult {
    let problem = match fs::read(path) {
        Ok(bytes) => match serde_json::from_slice::<AppConfig>(&bytes) {
            Ok(config) => {
                return ConfigLoadResult {
                    config: config.sanitized(),
                    warning: None,
                    can_save: true,
                };
            }
            Err(err) => {
                format!("設定ファイルの形式が正しくないため初期設定で起動しました ({err})")
            }
        },
        Err(err) if err.kind() == ErrorKind::NotFound => {
            return ConfigLoadResult {
                config: AppConfig::default(),
                warning: None,
                can_save: true,
            };
        }
        Err(err) => format!("設定ファイルを読み込めなかったため初期設定で起動しました ({err})"),
    };

    // 初期設定での保存に上書きされる前に、元のファイルを別名で残す。
    let backup = with_suffix(path, ".bak");
    let (warning, can_save) = match fs::rename(path, &backup) {
        Ok(()) => (
            format!(
                "{problem}。元の設定は次のファイルに残しています: {}",
                backup.display()
            ),
            true,
        ),
        Err(_) => (
            format!(
                "{problem}。元の設定を守るため、今回の設定の変更は保存しません。次のファイルを使っているソフトを閉じてから、本ツールを起動し直してください: {}",
                path.display()
            ),
            false,
        ),
    };
    ConfigLoadResult {
        config: AppConfig::default(),
        warning: Some(warning),
        can_save,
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
    write_atomically(path, json.as_bytes())
        .map_err(|err| format!("設定ファイルの保存に失敗しました: {err}"))
}

/// 一時ファイルに書き終えてから名前を変えて置き換える。途中で終了しても、元の内容は壊れない。
fn write_atomically(path: &Path, contents: &[u8]) -> io::Result<()> {
    let tmp = with_suffix(path, ".tmp");
    let write = || {
        let mut file = File::create(&tmp)?;
        file.write_all(contents)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&tmp, path)
    };
    write().inspect_err(|_| {
        let _ = fs::remove_file(&tmp);
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tools::{Modifiers, Shortcut, ShortcutKey, SwitchSoundSetting};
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
        assert!(result.config.speed_volume_enabled);
        assert_eq!(result.config.speed_volume_strength, 50);
        assert!(result.config.speed_pitch_enabled);
        assert_eq!(result.config.speed_pitch_strength, 50);
        assert!(result.config.pan_enabled);
        assert_eq!(result.config.pan_strength, 60);
        assert_eq!(result.config.tools.len(), 1);
        assert!(result.warning.is_none());
    }

    #[test]
    fn save_and_load_roundtrip_preserves_all_settings_and_tools() {
        let path = unique_temp_path("roundtrip");
        let config = AppConfig {
            target_exe: Some("CLIPStudioPaint.exe".to_string()),
            target_display_name: Some("CLIP STUDIO PAINT".to_string()),
            custom_wav_path: None,
            volume_percent: 65,
            ignore_ui_cursor: false,
            suppress_modifier_keys: false,
            always_on_top: true,
            speed_volume_enabled: false,
            speed_volume_strength: 30,
            speed_pitch_enabled: true,
            speed_pitch_strength: 75,
            pan_enabled: true,
            pan_strength: 40,
            tools: vec![
                ToolPreset {
                    name: "Gペン".to_string(),
                    custom_wav_path: Some(PathBuf::from("C:/sounds/gpen.wav")),
                    shortcut: Some(Shortcut {
                        modifier: Modifiers::NONE,
                        key: ShortcutKey::P,
                    }),
                    switch_sound: SwitchSoundSetting::Default,
                    volume_percent: 80,
                },
                ToolPreset {
                    name: "水彩".to_string(),
                    custom_wav_path: Some(PathBuf::from("C:/sounds/watercolor.wav")),
                    shortcut: Some(Shortcut {
                        modifier: Modifiers::from_flags(true, false, true),
                        key: ShortcutKey::B,
                    }),
                    switch_sound: SwitchSoundSetting::Custom(PathBuf::from("C:/sounds/swish.wav")),
                    volume_percent: 150,
                },
            ],
            active_tool_index: 1,
        };

        save_config(&path, &config).expect("save should succeed");
        let loaded = load_config(&path);
        assert_eq!(loaded.config, config);
        assert!(loaded.warning.is_none());

        let _ = fs::remove_dir_all(path.parent().expect("has parent"));
    }

    #[test]
    fn legacy_config_migrates_custom_wav_to_default_tool() {
        let path = unique_temp_path("legacy");
        fs::create_dir_all(path.parent().expect("has parent")).expect("mkdir");
        fs::write(
            &path,
            r#"{"target_exe":"mspaint.exe","custom_wav_path":"C:/old/pencil.wav","volume_percent":35}"#,
        )
        .expect("write");

        let loaded = load_config(&path);
        assert!(loaded.warning.is_none());
        assert_eq!(loaded.config.volume_percent, 35);
        assert_eq!(loaded.config.tools.len(), 1);
        assert_eq!(
            loaded.config.tools[0].custom_wav_path,
            Some(PathBuf::from("C:/old/pencil.wav"))
        );
        assert_eq!(loaded.config.active_tool_index, 0);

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
    fn out_of_range_values_and_blank_strings_are_sanitized() {
        let path = unique_temp_path("sanitize");
        fs::create_dir_all(path.parent().expect("has parent")).expect("mkdir");
        fs::write(
            &path,
            r#"{"target_exe":"   ","target_display_name":"Foo","custom_wav_path":"","volume_percent":250,"speed_volume_strength":150,"speed_pitch_strength":200,"pan_strength":180,"active_tool_index":99}"#,
        )
        .expect("write");

        let loaded = load_config(&path);
        assert_eq!(loaded.config.volume_percent, 100);
        assert_eq!(loaded.config.speed_volume_strength, 100);
        assert_eq!(loaded.config.speed_pitch_strength, 100);
        assert_eq!(loaded.config.pan_strength, 100);
        assert_eq!(loaded.config.active_tool_index, 0);
        assert!(loaded.config.ignore_ui_cursor);
        assert!(loaded.config.target_exe.is_none());
        assert!(loaded.config.target_display_name.is_none());
        assert!(loaded.config.tools[0].custom_wav_path.is_none());
        assert!(loaded.warning.is_none());

        let _ = fs::remove_dir_all(path.parent().expect("has parent"));
    }

    #[test]
    fn config_is_saved_and_loaded_in_folder_with_japanese_and_spaces() {
        let path = unique_temp_path("日本語 ユーザー 名");
        let mut config = AppConfig {
            target_exe: Some("ペイント ソフト.exe".to_string()),
            ..AppConfig::default()
        };
        config.tools[0].custom_wav_path =
            Some(PathBuf::from(r"C:\Users\山田 花子\音源\鉛筆 1.wav"));

        save_config(&path, &config).expect("save should succeed");
        let loaded = load_config(&path);
        assert_eq!(loaded.config, config);
        assert!(loaded.warning.is_none());

        let _ = fs::remove_dir_all(path.parent().expect("has parent"));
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
    fn saving_again_replaces_contents_and_leaves_no_temporary_file() {
        let path = unique_temp_path("overwrite");
        let mut config = AppConfig::default();
        save_config(&path, &config).expect("first save");
        config.volume_percent = 77;
        save_config(&path, &config).expect("second save");

        assert_eq!(load_config(&path).config.volume_percent, 77);
        let dir = path.parent().expect("has parent");
        assert_eq!(file_names(dir), ["config.json"]);
        let _ = fs::remove_dir_all(dir);
    }

    #[test]
    fn failed_save_keeps_previous_contents() {
        let path = unique_temp_path("save-fail");
        save_config(&path, &AppConfig::default()).expect("save");
        let before = fs::read(&path).expect("read");
        // 一時ファイルの名前がフォルダで塞がっている。
        fs::create_dir_all(with_suffix(&path, ".tmp")).expect("mkdir");

        let changed = AppConfig {
            volume_percent: 77,
            ..AppConfig::default()
        };
        assert!(save_config(&path, &changed).is_err());
        assert_eq!(fs::read(&path).expect("read"), before);
        let _ = fs::remove_dir_all(path.parent().expect("has parent"));
    }

    #[test]
    fn broken_config_is_kept_as_backup_even_after_saving_again() {
        for (label, broken) in [
            ("truncated", &b"{\"volume_percent\": 65, \"tools\": ["[..]),
            ("not-utf8", &b"\xff\xfe\x00broken"[..]),
        ] {
            let path = unique_temp_path(label);
            fs::create_dir_all(path.parent().expect("has parent")).expect("mkdir");
            fs::write(&path, broken).expect("write");

            let loaded = load_config(&path);
            assert_eq!(loaded.config, AppConfig::default());
            assert!(
                loaded
                    .warning
                    .is_some_and(|w| w.contains("config.json.bak"))
            );

            save_config(&path, &loaded.config).expect("save");
            let backup = with_suffix(&path, ".bak");
            assert_eq!(fs::read(backup).expect("read backup"), broken);
            assert!(load_config(&path).warning.is_none());
            let _ = fs::remove_dir_all(path.parent().expect("has parent"));
        }
    }

    #[test]
    fn broken_config_still_starts_when_backup_cannot_be_made() {
        let path = unique_temp_path("backup-fail");
        fs::create_dir_all(path.parent().expect("has parent")).expect("mkdir");
        fs::write(&path, "{ invalid json").expect("write");
        // 退避先の名前が、空でないフォルダで塞がっている。
        fs::create_dir_all(with_suffix(&path, ".bak").join("blocked")).expect("mkdir");

        let loaded = load_config(&path);
        assert_eq!(loaded.config, AppConfig::default());
        assert!(loaded.warning.is_some_and(|w| !w.contains(".bak")));
        assert!(!loaded.can_save);
        assert_eq!(fs::read(&path).expect("read"), b"{ invalid json");
        let _ = fs::remove_dir_all(path.parent().expect("has parent"));
    }

    #[test]
    fn config_saved_before_new_settings_existed_gets_their_defaults() {
        let path = unique_temp_path("older-version");
        fs::create_dir_all(path.parent().expect("has parent")).expect("mkdir");
        fs::write(
            &path,
            r#"{"volume_percent":35,"ignore_ui_cursor":false,"tools":[{"name":"Gペン"}]}"#,
        )
        .expect("write");

        let loaded = load_config(&path);
        assert!(loaded.warning.is_none());
        assert_eq!(loaded.config.volume_percent, 35);
        assert!(loaded.config.suppress_modifier_keys);
        assert!(!loaded.config.always_on_top);
        assert_eq!(loaded.config.tools[0].volume_percent, 100);

        let _ = fs::remove_dir_all(path.parent().expect("has parent"));
    }
}
