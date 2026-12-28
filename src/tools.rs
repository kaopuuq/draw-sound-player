use serde::{Deserialize, Deserializer, Serialize};
use std::collections::HashSet;
use std::fmt;
use std::path::PathBuf;

pub const DEFAULT_TOOL_NAME: &str = "標準ツール";
pub const DEFAULT_TOOL_VOLUME_PERCENT: u16 = 100;
pub const MAX_TOOL_VOLUME_PERCENT: u16 = 200;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default, Serialize)]
pub struct Modifiers {
    #[serde(default)]
    pub ctrl: bool,
    #[serde(default)]
    pub alt: bool,
    #[serde(default)]
    pub shift: bool,
}

impl Modifiers {
    pub const NONE: Self = Self {
        ctrl: false,
        alt: false,
        shift: false,
    };
    pub const CTRL: Self = Self {
        ctrl: true,
        alt: false,
        shift: false,
    };
    pub const ALT: Self = Self {
        ctrl: false,
        alt: true,
        shift: false,
    };
    pub const SHIFT: Self = Self {
        ctrl: false,
        alt: false,
        shift: true,
    };

    pub const fn from_flags(ctrl: bool, alt: bool, shift: bool) -> Self {
        Self { ctrl, alt, shift }
    }

    pub const fn is_empty(self) -> bool {
        !self.ctrl && !self.alt && !self.shift
    }

    pub const fn matches(self, ctrl: bool, alt: bool, shift: bool) -> bool {
        self.ctrl == ctrl && self.alt == alt && self.shift == shift
    }

    pub fn format_prefix(self) -> Option<String> {
        if self.is_empty() {
            return None;
        }
        let mut parts = Vec::with_capacity(3);
        if self.ctrl {
            parts.push("Ctrl");
        }
        if self.alt {
            parts.push("Alt");
        }
        if self.shift {
            parts.push("Shift");
        }
        Some(parts.join("+"))
    }
}

impl fmt::Display for Modifiers {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.format_prefix() {
            Some(prefix) => f.write_str(&prefix),
            None => f.write_str("なし"),
        }
    }
}

impl<'de> Deserialize<'de> for Modifiers {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: serde::Deserializer<'de>,
    {
        #[derive(Deserialize)]
        enum LegacyModifier {
            None,
            Ctrl,
            Alt,
            Shift,
        }

        #[derive(Deserialize)]
        struct ModifiersStruct {
            #[serde(default)]
            ctrl: bool,
            #[serde(default)]
            alt: bool,
            #[serde(default)]
            shift: bool,
        }

        #[derive(Deserialize)]
        #[serde(untagged)]
        enum ModifiersRepr {
            Legacy(LegacyModifier),
            Flags(ModifiersStruct),
        }

        match ModifiersRepr::deserialize(deserializer)? {
            ModifiersRepr::Legacy(LegacyModifier::None) => Ok(Self::NONE),
            ModifiersRepr::Legacy(LegacyModifier::Ctrl) => Ok(Self::CTRL),
            ModifiersRepr::Legacy(LegacyModifier::Alt) => Ok(Self::ALT),
            ModifiersRepr::Legacy(LegacyModifier::Shift) => Ok(Self::SHIFT),
            ModifiersRepr::Flags(f) => Ok(Self::from_flags(f.ctrl, f.alt, f.shift)),
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub enum ShortcutKey {
    A,
    B,
    C,
    D,
    E,
    F,
    G,
    H,
    I,
    J,
    K,
    L,
    M,
    N,
    O,
    P,
    Q,
    R,
    S,
    T,
    U,
    V,
    W,
    X,
    Y,
    Z,
    Digit0,
    Digit1,
    Digit2,
    Digit3,
    Digit4,
    Digit5,
    Digit6,
    Digit7,
    Digit8,
    Digit9,
    Num0,
    Num1,
    Num2,
    Num3,
    Num4,
    Num5,
    Num6,
    Num7,
    Num8,
    Num9,
    NumDivide,
    NumMultiply,
    NumSubtract,
    NumAdd,
    NumDecimal,
    F1,
    F2,
    F3,
    F4,
    F5,
    F6,
    F7,
    F8,
    F9,
    F10,
    F11,
    F12,
}

impl ShortcutKey {
    pub const ALL: &'static [Self] = &[
        Self::A,
        Self::B,
        Self::C,
        Self::D,
        Self::E,
        Self::F,
        Self::G,
        Self::H,
        Self::I,
        Self::J,
        Self::K,
        Self::L,
        Self::M,
        Self::N,
        Self::O,
        Self::P,
        Self::Q,
        Self::R,
        Self::S,
        Self::T,
        Self::U,
        Self::V,
        Self::W,
        Self::X,
        Self::Y,
        Self::Z,
        Self::Digit0,
        Self::Digit1,
        Self::Digit2,
        Self::Digit3,
        Self::Digit4,
        Self::Digit5,
        Self::Digit6,
        Self::Digit7,
        Self::Digit8,
        Self::Digit9,
        Self::Num0,
        Self::Num1,
        Self::Num2,
        Self::Num3,
        Self::Num4,
        Self::Num5,
        Self::Num6,
        Self::Num7,
        Self::Num8,
        Self::Num9,
        Self::NumDivide,
        Self::NumMultiply,
        Self::NumSubtract,
        Self::NumAdd,
        Self::NumDecimal,
        Self::F1,
        Self::F2,
        Self::F3,
        Self::F4,
        Self::F5,
        Self::F6,
        Self::F7,
        Self::F8,
        Self::F9,
        Self::F10,
        Self::F11,
        Self::F12,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::A => "A",
            Self::B => "B",
            Self::C => "C",
            Self::D => "D",
            Self::E => "E",
            Self::F => "F",
            Self::G => "G",
            Self::H => "H",
            Self::I => "I",
            Self::J => "J",
            Self::K => "K",
            Self::L => "L",
            Self::M => "M",
            Self::N => "N",
            Self::O => "O",
            Self::P => "P",
            Self::Q => "Q",
            Self::R => "R",
            Self::S => "S",
            Self::T => "T",
            Self::U => "U",
            Self::V => "V",
            Self::W => "W",
            Self::X => "X",
            Self::Y => "Y",
            Self::Z => "Z",
            Self::Digit0 => "0",
            Self::Digit1 => "1",
            Self::Digit2 => "2",
            Self::Digit3 => "3",
            Self::Digit4 => "4",
            Self::Digit5 => "5",
            Self::Digit6 => "6",
            Self::Digit7 => "7",
            Self::Digit8 => "8",
            Self::Digit9 => "9",
            Self::Num0 => "Num0",
            Self::Num1 => "Num1",
            Self::Num2 => "Num2",
            Self::Num3 => "Num3",
            Self::Num4 => "Num4",
            Self::Num5 => "Num5",
            Self::Num6 => "Num6",
            Self::Num7 => "Num7",
            Self::Num8 => "Num8",
            Self::Num9 => "Num9",
            Self::NumDivide => "Num/",
            Self::NumMultiply => "Num*",
            Self::NumSubtract => "Num-",
            Self::NumAdd => "Num+",
            Self::NumDecimal => "Num.",
            Self::F1 => "F1",
            Self::F2 => "F2",
            Self::F3 => "F3",
            Self::F4 => "F4",
            Self::F5 => "F5",
            Self::F6 => "F6",
            Self::F7 => "F7",
            Self::F8 => "F8",
            Self::F9 => "F9",
            Self::F10 => "F10",
            Self::F11 => "F11",
            Self::F12 => "F12",
        }
    }

    pub fn vk_code(self) -> u16 {
        match self {
            Self::A => 0x41,
            Self::B => 0x42,
            Self::C => 0x43,
            Self::D => 0x44,
            Self::E => 0x45,
            Self::F => 0x46,
            Self::G => 0x47,
            Self::H => 0x48,
            Self::I => 0x49,
            Self::J => 0x4A,
            Self::K => 0x4B,
            Self::L => 0x4C,
            Self::M => 0x4D,
            Self::N => 0x4E,
            Self::O => 0x4F,
            Self::P => 0x50,
            Self::Q => 0x51,
            Self::R => 0x52,
            Self::S => 0x53,
            Self::T => 0x54,
            Self::U => 0x55,
            Self::V => 0x56,
            Self::W => 0x57,
            Self::X => 0x58,
            Self::Y => 0x59,
            Self::Z => 0x5A,
            Self::Digit0 => 0x30,
            Self::Digit1 => 0x31,
            Self::Digit2 => 0x32,
            Self::Digit3 => 0x33,
            Self::Digit4 => 0x34,
            Self::Digit5 => 0x35,
            Self::Digit6 => 0x36,
            Self::Digit7 => 0x37,
            Self::Digit8 => 0x38,
            Self::Digit9 => 0x39,
            Self::Num0 => 0x60,
            Self::Num1 => 0x61,
            Self::Num2 => 0x62,
            Self::Num3 => 0x63,
            Self::Num4 => 0x64,
            Self::Num5 => 0x65,
            Self::Num6 => 0x66,
            Self::Num7 => 0x67,
            Self::Num8 => 0x68,
            Self::Num9 => 0x69,
            Self::NumDivide => 0x6F,
            Self::NumMultiply => 0x6A,
            Self::NumSubtract => 0x6D,
            Self::NumAdd => 0x6B,
            Self::NumDecimal => 0x6E,
            Self::F1 => 0x70,
            Self::F2 => 0x71,
            Self::F3 => 0x72,
            Self::F4 => 0x73,
            Self::F5 => 0x74,
            Self::F6 => 0x75,
            Self::F7 => 0x76,
            Self::F8 => 0x77,
            Self::F9 => 0x78,
            Self::F10 => 0x79,
            Self::F11 => 0x7A,
            Self::F12 => 0x7B,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Shortcut {
    #[serde(default)]
    pub modifier: Modifiers,
    pub key: ShortcutKey,
}

impl fmt::Display for Shortcut {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self.modifier.format_prefix() {
            Some(prefix) => write!(f, "{prefix}+{}", self.key.label()),
            None => write!(f, "{}", self.key.label()),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default, Serialize, Deserialize)]
pub enum SwitchSoundSetting {
    #[default]
    Default,
    Custom(PathBuf),
    None,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ToolPreset {
    pub name: String,
    #[serde(default)]
    pub custom_wav_path: Option<PathBuf>,
    #[serde(default)]
    pub shortcut: Option<Shortcut>,
    #[serde(default)]
    pub switch_sound: SwitchSoundSetting,
    /// 描画音源の音量の倍率。音源ごとの録音音量の差をならすために使う。
    #[serde(
        default = "default_tool_volume_percent",
        deserialize_with = "read_tool_volume_percent"
    )]
    pub volume_percent: u16,
}

fn default_tool_volume_percent() -> u16 {
    DEFAULT_TOOL_VOLUME_PERCENT
}

/// 数値でない値や範囲外の値があっても、設定ファイル全体を読めなくしない。
fn read_tool_volume_percent<'de, D: Deserializer<'de>>(deserializer: D) -> Result<u16, D::Error> {
    let value = serde_json::Value::deserialize(deserializer)?;
    Ok(value.as_f64().map_or(DEFAULT_TOOL_VOLUME_PERCENT, |v| {
        v.round().clamp(0.0, f64::from(MAX_TOOL_VOLUME_PERCENT)) as u16
    }))
}

impl ToolPreset {
    pub fn default_preset() -> Self {
        Self {
            name: DEFAULT_TOOL_NAME.to_string(),
            custom_wav_path: None,
            shortcut: None,
            switch_sound: SwitchSoundSetting::Default,
            volume_percent: DEFAULT_TOOL_VOLUME_PERCENT,
        }
    }

    pub fn volume_gain(&self) -> f32 {
        f32::from(self.volume_percent.min(MAX_TOOL_VOLUME_PERCENT)) / 100.0
    }

    pub fn new_named(name: String) -> Self {
        Self {
            name,
            custom_wav_path: None,
            shortcut: None,
            switch_sound: SwitchSoundSetting::Default,
            volume_percent: DEFAULT_TOOL_VOLUME_PERCENT,
        }
    }
}

pub fn sanitize_tools(mut tools: Vec<ToolPreset>, legacy_wav: Option<PathBuf>) -> Vec<ToolPreset> {
    if tools.is_empty() {
        let mut preset = ToolPreset::default_preset();
        preset.custom_wav_path = legacy_wav.filter(|p| !p.as_os_str().is_empty());
        return vec![preset];
    }

    let mut used_shortcuts: HashSet<Shortcut> = HashSet::new();
    for (idx, tool) in tools.iter_mut().enumerate() {
        let trimmed = tool.name.trim();
        if trimmed.is_empty() {
            tool.name = if idx == 0 {
                DEFAULT_TOOL_NAME.to_string()
            } else {
                format!("ツール {}", idx + 1)
            };
        } else {
            tool.name = trimmed.to_string();
        }
        tool.volume_percent = tool.volume_percent.min(MAX_TOOL_VOLUME_PERCENT);
        tool.custom_wav_path = tool
            .custom_wav_path
            .take()
            .filter(|p| !p.as_os_str().is_empty());
        if let SwitchSoundSetting::Custom(path) = &tool.switch_sound
            && path.as_os_str().is_empty()
        {
            tool.switch_sound = SwitchSoundSetting::Default;
        }
        if let Some(sc) = tool.shortcut
            && !used_shortcuts.insert(sc)
        {
            tool.shortcut = None;
        }
    }

    tools
}

pub fn validate_shortcut_assignment(
    tools: &[ToolPreset],
    target_index: usize,
    new_shortcut: Option<Shortcut>,
) -> Result<(), String> {
    let Some(candidate) = new_shortcut else {
        return Ok(());
    };
    for (idx, tool) in tools.iter().enumerate() {
        if idx != target_index && tool.shortcut == Some(candidate) {
            return Err(format!(
                "ショートカット「{candidate}」はツール「{}」で既に使用されているため設定できません。",
                tool.name
            ));
        }
    }
    Ok(())
}

pub fn delete_tool(
    tools: &mut Vec<ToolPreset>,
    active_index: usize,
    delete_index: usize,
) -> Result<usize, String> {
    if tools.len() <= 1 {
        return Err("最後の 1 件のツールは削除できません。".to_string());
    }
    if delete_index >= tools.len() {
        return Err("削除対象のツールが見つかりません。".to_string());
    }
    tools.remove(delete_index);
    let next_active = if active_index == delete_index {
        delete_index.min(tools.len() - 1)
    } else if active_index > delete_index {
        active_index - 1
    } else {
        active_index
    };
    Ok(next_active)
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct KeyPressSnapshot {
    pub ctrl: bool,
    pub alt: bool,
    pub shift: bool,
    pub pressed_keys: Vec<ShortcutKey>,
}

#[derive(Debug, Default)]
pub struct ShortcutWatcher {
    prev_pressed: HashSet<ShortcutKey>,
}

impl ShortcutWatcher {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn detect_triggered(
        &mut self,
        target_is_foreground: bool,
        paused: bool,
        tools: &[ToolPreset],
        current_active: usize,
        snapshot: &KeyPressSnapshot,
    ) -> Option<usize> {
        let current_pressed: HashSet<ShortcutKey> = snapshot.pressed_keys.iter().copied().collect();

        let mut triggered = None;
        if target_is_foreground && !paused {
            for (idx, tool) in tools.iter().enumerate() {
                let Some(shortcut) = tool.shortcut else {
                    continue;
                };
                if current_pressed.contains(&shortcut.key)
                    && !self.prev_pressed.contains(&shortcut.key)
                    && shortcut
                        .modifier
                        .matches(snapshot.ctrl, snapshot.alt, snapshot.shift)
                {
                    if idx != current_active {
                        triggered = Some(idx);
                    }
                    break;
                }
            }
        }

        self.prev_pressed = current_pressed;
        triggered
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CaptureStepResult {
    Waiting,
    Cancelled,
    Captured(Shortcut),
}

#[derive(Debug, Clone)]
pub struct ShortcutCapture {
    prev_pressed: HashSet<ShortcutKey>,
    prev_escape: bool,
}

impl ShortcutCapture {
    pub fn start(initial_snapshot: &KeyPressSnapshot, initial_escape: bool) -> Self {
        Self {
            prev_pressed: initial_snapshot.pressed_keys.iter().copied().collect(),
            prev_escape: initial_escape,
        }
    }

    pub fn poll(&mut self, snapshot: &KeyPressSnapshot, escape_down: bool) -> CaptureStepResult {
        let current_pressed: HashSet<ShortcutKey> = snapshot.pressed_keys.iter().copied().collect();

        let result = if escape_down && !self.prev_escape {
            CaptureStepResult::Cancelled
        } else if let Some(&new_key) = snapshot
            .pressed_keys
            .iter()
            .find(|k| !self.prev_pressed.contains(k))
        {
            CaptureStepResult::Captured(Shortcut {
                modifier: Modifiers::from_flags(snapshot.ctrl, snapshot.alt, snapshot.shift),
                key: new_key,
            })
        } else {
            CaptureStepResult::Waiting
        };

        self.prev_pressed = current_pressed;
        self.prev_escape = escape_down;
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tool(name: &str, shortcut: Option<Shortcut>) -> ToolPreset {
        ToolPreset {
            name: name.to_string(),
            custom_wav_path: None,
            shortcut,
            switch_sound: SwitchSoundSetting::Default,
            volume_percent: DEFAULT_TOOL_VOLUME_PERCENT,
        }
    }

    #[test]
    fn duplicate_shortcut_assignment_is_rejected() {
        let sc = Shortcut {
            modifier: Modifiers::NONE,
            key: ShortcutKey::P,
        };
        let tools = vec![tool("Gペン", Some(sc)), tool("水彩", None)];

        let err = validate_shortcut_assignment(&tools, 1, Some(sc)).unwrap_err();
        assert!(err.contains("Gペン"));
        assert!(err.contains("P"));

        // 自分自身への同じキー設定や解除は許可される
        assert!(validate_shortcut_assignment(&tools, 0, Some(sc)).is_ok());
        assert!(validate_shortcut_assignment(&tools, 0, None).is_ok());

        // 複数修飾キーの組み合わせは単一修飾キーとは別ショートカットとして許可される
        let ctrl_shift_p = Shortcut {
            modifier: Modifiers::from_flags(true, false, true),
            key: ShortcutKey::P,
        };
        assert!(validate_shortcut_assignment(&tools, 1, Some(ctrl_shift_p)).is_ok());
        assert_eq!(ctrl_shift_p.to_string(), "Ctrl+Shift+P");
    }

    #[test]
    fn cannot_delete_last_remaining_tool_and_updates_active_index() {
        let mut single = vec![tool("標準ツール", None)];
        assert!(delete_tool(&mut single, 0, 0).is_err());
        assert_eq!(single.len(), 1);

        let mut three = vec![tool("A", None), tool("B", None), tool("C", None)];
        let next = delete_tool(&mut three, 2, 1).expect("delete middle");
        assert_eq!(next, 1);
        assert_eq!(three[next].name, "C");

        let next2 = delete_tool(&mut three, 1, 1).expect("delete active tail");
        assert_eq!(next2, 0);
        assert_eq!(three[next2].name, "A");
    }

    #[test]
    fn sanitize_tools_deduplicates_shortcuts_and_migrates_legacy_wav() {
        let migrated = sanitize_tools(Vec::new(), Some(PathBuf::from("C:/pencil.wav")));
        assert_eq!(migrated.len(), 1);
        assert_eq!(migrated[0].name, DEFAULT_TOOL_NAME);
        assert_eq!(
            migrated[0].custom_wav_path,
            Some(PathBuf::from("C:/pencil.wav"))
        );

        let sc = Shortcut {
            modifier: Modifiers::CTRL,
            key: ShortcutKey::B,
        };
        let cleaned = sanitize_tools(vec![tool("A", Some(sc)), tool("  ", Some(sc))], None);
        assert_eq!(cleaned[0].shortcut, Some(sc));
        assert_eq!(cleaned[1].shortcut, None);
        assert_eq!(cleaned[1].name, "ツール 2");
    }

    #[test]
    fn shortcut_watcher_triggers_on_rising_edge_with_exact_modifier_match() {
        let tools = vec![
            tool(
                "Gペン",
                Some(Shortcut {
                    modifier: Modifiers::NONE,
                    key: ShortcutKey::P,
                }),
            ),
            tool(
                "水彩",
                Some(Shortcut {
                    modifier: Modifiers::CTRL,
                    key: ShortcutKey::P,
                }),
            ),
            tool(
                "エアブラシ",
                Some(Shortcut {
                    modifier: Modifiers::from_flags(true, false, true),
                    key: ShortcutKey::P,
                }),
            ),
        ];

        let mut watcher = ShortcutWatcher::new();

        // Ctrl+Shift+P を押すとエアブラシ(2)へ切り替わる（P や Ctrl+P に誤爆しない）
        let ctrl_shift_p = KeyPressSnapshot {
            ctrl: true,
            alt: false,
            shift: true,
            pressed_keys: vec![ShortcutKey::P],
        };
        assert_eq!(
            watcher.detect_triggered(true, false, &tools, 0, &ctrl_shift_p),
            Some(2)
        );

        let empty = KeyPressSnapshot::default();
        assert_eq!(
            watcher.detect_triggered(true, false, &tools, 2, &empty),
            None
        );

        // Ctrl+P を押すと水彩(1)へ切り替わる（単体 P の Gペンには誤爆しない）
        let ctrl_p = KeyPressSnapshot {
            ctrl: true,
            alt: false,
            shift: false,
            pressed_keys: vec![ShortcutKey::P],
        };
        assert_eq!(
            watcher.detect_triggered(true, false, &tools, 2, &ctrl_p),
            Some(1)
        );

        // 押しっぱなしでは再発火しない
        assert_eq!(
            watcher.detect_triggered(true, false, &tools, 1, &ctrl_p),
            None
        );

        // 離して再度 Ctrl+P を押しても、すでに選択中(1)なら None（効果音も鳴らさない）
        assert_eq!(
            watcher.detect_triggered(true, false, &tools, 1, &empty),
            None
        );
        assert_eq!(
            watcher.detect_triggered(true, false, &tools, 1, &ctrl_p),
            None
        );

        // 離して単体 P を押すと Gペン(0)へ戻る
        assert_eq!(
            watcher.detect_triggered(true, false, &tools, 1, &empty),
            None
        );
        let plain_p = KeyPressSnapshot {
            ctrl: false,
            alt: false,
            shift: false,
            pressed_keys: vec![ShortcutKey::P],
        };
        assert_eq!(
            watcher.detect_triggered(true, false, &tools, 1, &plain_p),
            Some(0)
        );

        // 非最前面や一時停止中は発火せず、復帰時に押しっぱなしでも誤発火しない
        assert_eq!(
            watcher.detect_triggered(true, false, &tools, 0, &empty),
            None
        );
        assert_eq!(
            watcher.detect_triggered(false, false, &tools, 0, &ctrl_p),
            None
        );
        assert_eq!(
            watcher.detect_triggered(true, false, &tools, 0, &ctrl_p),
            None
        );
        assert_eq!(
            watcher.detect_triggered(true, false, &tools, 0, &empty),
            None
        );
        assert_eq!(
            watcher.detect_triggered(true, true, &tools, 0, &ctrl_p),
            None
        );
        assert_eq!(
            watcher.detect_triggered(true, false, &tools, 0, &ctrl_p),
            None
        );
    }

    #[test]
    fn numpad_and_top_row_digits_are_distinct() {
        assert_eq!(ShortcutKey::Digit0.vk_code(), 0x30);
        assert_eq!(ShortcutKey::Digit9.vk_code(), 0x39);
        assert_eq!(ShortcutKey::Num0.vk_code(), 0x60);
        assert_eq!(ShortcutKey::Num1.vk_code(), 0x61);
        assert_eq!(ShortcutKey::Num9.vk_code(), 0x69);
        assert_eq!(ShortcutKey::NumDivide.vk_code(), 0x6F);
        assert_eq!(ShortcutKey::NumMultiply.vk_code(), 0x6A);
        assert_eq!(ShortcutKey::NumSubtract.vk_code(), 0x6D);
        assert_eq!(ShortcutKey::NumAdd.vk_code(), 0x6B);
        assert_eq!(ShortcutKey::NumDecimal.vk_code(), 0x6E);
        assert_eq!(ShortcutKey::NumDivide.label(), "Num/");
        assert_eq!(ShortcutKey::NumMultiply.label(), "Num*");
        assert_eq!(ShortcutKey::NumSubtract.label(), "Num-");
        assert_eq!(ShortcutKey::NumAdd.label(), "Num+");
        assert_eq!(ShortcutKey::NumDecimal.label(), "Num.");

        let top_1 = Shortcut {
            modifier: Modifiers::NONE,
            key: ShortcutKey::Digit1,
        };
        let num_1 = Shortcut {
            modifier: Modifiers::NONE,
            key: ShortcutKey::Num1,
        };
        let tools = vec![
            tool("上段1ペン", Some(top_1)),
            tool("テンキー1水彩", Some(num_1)),
        ];

        // 上段 1 とテンキー Num1 は別キーなので重複にならない
        assert!(validate_shortcut_assignment(&tools, 1, Some(num_1)).is_ok());

        let mut watcher = ShortcutWatcher::new();

        // テンキー Num1 を押すとツール 1 へ切り替わる
        let num1_press = KeyPressSnapshot {
            ctrl: false,
            alt: false,
            shift: false,
            pressed_keys: vec![ShortcutKey::Num1],
        };
        assert_eq!(
            watcher.detect_triggered(true, false, &tools, 0, &num1_press),
            Some(1)
        );

        // 離してから上段 Digit1 を押すとツール 0 へ戻る
        assert_eq!(
            watcher.detect_triggered(true, false, &tools, 1, &KeyPressSnapshot::default()),
            None
        );
        let top1_press = KeyPressSnapshot {
            ctrl: false,
            alt: false,
            shift: false,
            pressed_keys: vec![ShortcutKey::Digit1],
        };
        assert_eq!(
            watcher.detect_triggered(true, false, &tools, 1, &top1_press),
            Some(0)
        );
    }

    #[test]
    fn shortcut_capture_handles_initial_held_keys_multiple_modifiers_numpad_and_cancel() {
        // キャプチャ開始時点ですでに押されているキーは無視する
        let held = KeyPressSnapshot {
            ctrl: false,
            alt: false,
            shift: false,
            pressed_keys: vec![ShortcutKey::P],
        };
        let mut capture = ShortcutCapture::start(&held, false);
        assert_eq!(capture.poll(&held, false), CaptureStepResult::Waiting);

        // 修飾キー単体（複数含む）では確定せず待機を続ける
        let ctrl_shift_only = KeyPressSnapshot {
            ctrl: true,
            alt: false,
            shift: true,
            pressed_keys: Vec::new(),
        };
        assert_eq!(
            capture.poll(&ctrl_shift_only, false),
            CaptureStepResult::Waiting
        );

        // 複数修飾キー同時押し + 主キー（Ctrl+Shift+Num+）がそのまま確定する
        let multi_mod = KeyPressSnapshot {
            ctrl: true,
            alt: false,
            shift: true,
            pressed_keys: vec![ShortcutKey::NumAdd],
        };
        assert_eq!(
            capture.poll(&multi_mod, false),
            CaptureStepResult::Captured(Shortcut {
                modifier: Modifiers::from_flags(true, false, true),
                key: ShortcutKey::NumAdd,
            })
        );

        // 3修飾キー（Ctrl+Alt+Shift+F1）も確定する
        let mut capture_all = ShortcutCapture::start(&KeyPressSnapshot::default(), false);
        let triple_mod = KeyPressSnapshot {
            ctrl: true,
            alt: true,
            shift: true,
            pressed_keys: vec![ShortcutKey::F1],
        };
        assert_eq!(
            capture_all.poll(&triple_mod, false),
            CaptureStepResult::Captured(Shortcut {
                modifier: Modifiers::from_flags(true, true, true),
                key: ShortcutKey::F1,
            })
        );

        // 単体キー（Num/）もそのまま確定する
        let mut capture2 = ShortcutCapture::start(&KeyPressSnapshot::default(), false);
        let num_div = KeyPressSnapshot {
            ctrl: false,
            alt: false,
            shift: false,
            pressed_keys: vec![ShortcutKey::NumDivide],
        };
        assert_eq!(
            capture2.poll(&num_div, false),
            CaptureStepResult::Captured(Shortcut {
                modifier: Modifiers::NONE,
                key: ShortcutKey::NumDivide,
            })
        );

        // Esc 押下でキャンセルされる
        let mut capture3 = ShortcutCapture::start(&KeyPressSnapshot::default(), false);
        assert_eq!(
            capture3.poll(&KeyPressSnapshot::default(), true),
            CaptureStepResult::Cancelled
        );
    }

    #[test]
    fn legacy_single_modifier_json_deserializes_to_modifiers_flags() {
        let legacy: Shortcut =
            serde_json::from_str(r#"{"modifier":"Ctrl","key":"P"}"#).expect("legacy ctrl");
        assert_eq!(legacy.modifier, Modifiers::CTRL);
        assert_eq!(legacy.key, ShortcutKey::P);

        let legacy_none: Shortcut =
            serde_json::from_str(r#"{"modifier":"None","key":"Num1"}"#).expect("legacy none");
        assert_eq!(legacy_none.modifier, Modifiers::NONE);

        let multi = Shortcut {
            modifier: Modifiers::from_flags(true, true, true),
            key: ShortcutKey::NumAdd,
        };
        let json = serde_json::to_string(&multi).expect("serialize multi");
        let roundtrip: Shortcut = serde_json::from_str(&json).expect("deserialize multi");
        assert_eq!(roundtrip, multi);
        assert_eq!(roundtrip.to_string(), "Ctrl+Alt+Shift+Num+");
    }

    #[test]
    fn tool_volume_defaults_to_100_and_odd_values_do_not_break_the_tool() {
        let read = |json: &str| -> ToolPreset { serde_json::from_str(json).expect("tool") };
        assert_eq!(read(r#"{"name":"A"}"#).volume_percent, 100);
        for (value, expected) in [
            ("0", 0),
            ("150", 150),
            ("200", 200),
            ("201", 200),
            ("70000", 200),
            ("-5", 0),
            ("49.6", 50),
            ("null", 100),
            (r#""大""#, 100),
        ] {
            let tool = read(&format!(r#"{{"name":"A","volume_percent":{value}}}"#));
            assert_eq!(tool.volume_percent, expected, "{value}");
        }
    }

    #[test]
    fn tool_volume_percent_becomes_gain() {
        let mut preset = ToolPreset::default_preset();
        for (percent, gain) in [(0, 0.0), (50, 0.5), (100, 1.0), (200, 2.0)] {
            preset.volume_percent = percent;
            assert!((preset.volume_gain() - gain).abs() < 1e-6);
        }
    }
}
