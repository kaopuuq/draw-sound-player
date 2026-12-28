use crate::audio_data::{
    AudioClip, MAX_SWITCH_SECONDS, default_audio_clip, default_switch_clip, load_audio_from_path,
    load_draw_loop, resolve_draw_loop, resolve_switch_sound, single_dropped_audio_file,
};
use crate::audio_output::AudioHandle;
use crate::config::{AppConfig, default_config_path, load_config, save_config};
use crate::detector::{
    AppStatus, DEFAULT_INACTIVITY_GRACE_MS, DrawingDetector, ModulationSettings,
};
use crate::pacing::{ACTIVE_POLL_INTERVAL, ShownState, ShownStateWatcher, poll_interval};
use crate::platform::{RunningApp, exe_names_equal};
use crate::tools::{
    CaptureStepResult, DEFAULT_TOOL_NAME, MAX_TOOL_VOLUME_PERCENT, Modifiers, Shortcut,
    ShortcutCapture, ShortcutKey, ShortcutWatcher, SwitchSoundSetting, ToolPreset, delete_tool,
    validate_shortcut_assignment,
};
use crate::update::Version;
use crate::win_instance::SingleInstance;
use crate::win_monitor::{
    WindowMonitor, is_escape_down, list_running_apps, pick_audio_file, poll_shortcut_keys,
    read_cursor_pos,
};
use crate::win_update::{start_check, start_install};
use eframe::egui;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

const INPUT_BLOCKED_MESSAGE: &str = "対象のペイントソフトが管理者権限で動いているため、ペンの動きを検知できません。ペイントソフトを通常の権限で開き直すか、このツールを一度閉じてから、右クリックの「管理者として実行」で開き直してください";
pub const WINDOW_TITLE: &str = "Draw Sound Player";
const UI_FILE_DRAG_REPAINT_INTERVAL: Duration = Duration::from_millis(33);
const UI_CAPTURE_REPAINT_INTERVAL: Duration = Duration::from_millis(16);
const TAB_TRANSITION_DURATION: Duration = Duration::from_millis(200);
const SUB_FADE_DURATION: Duration = Duration::from_millis(160);
const HOVER_ANIM_SECONDS: f32 = 0.14;
const STATE_ANIM_SECONDS: f32 = 0.18;
const APP_ICON_PNG: &[u8] = include_bytes!("../assets/icon.png");

// 明るく爽やかな「ソーダミント」基調のカラーパレット
const COLOR_BG: egui::Color32 = egui::Color32::from_rgb(240, 250, 248);
const COLOR_HEADER_BG: egui::Color32 = egui::Color32::from_rgb(255, 255, 255);
const COLOR_CARD_BG: egui::Color32 = egui::Color32::from_rgb(255, 255, 255);
const COLOR_INSET_BG: egui::Color32 = egui::Color32::from_rgb(236, 247, 245);
const COLOR_CONTROL_BG: egui::Color32 = egui::Color32::from_rgb(239, 249, 247);
const COLOR_CONTROL_HOVER: egui::Color32 = egui::Color32::from_rgb(222, 245, 240);
const COLOR_CONTROL_ACTIVE: egui::Color32 = egui::Color32::from_rgb(204, 239, 232);
const COLOR_BORDER: egui::Color32 = egui::Color32::from_rgb(211, 237, 231);
const COLOR_BORDER_STRONG: egui::Color32 = egui::Color32::from_rgb(180, 223, 214);
const COLOR_DIVIDER: egui::Color32 = egui::Color32::from_rgb(228, 244, 240);

const COLOR_TEXT_PRIMARY: egui::Color32 = egui::Color32::from_rgb(41, 66, 68);
const COLOR_TEXT_SECONDARY: egui::Color32 = egui::Color32::from_rgb(84, 115, 117);
const COLOR_TEXT_MUTED: egui::Color32 = egui::Color32::from_rgb(126, 157, 159);

const COLOR_ACCENT: egui::Color32 = egui::Color32::from_rgb(47, 184, 162);
const COLOR_ACCENT_HOVER: egui::Color32 = egui::Color32::from_rgb(38, 166, 146);
const COLOR_ACCENT_SOFT: egui::Color32 = egui::Color32::from_rgb(224, 247, 243);
const COLOR_ACCENT_SOFT_HOVER: egui::Color32 = egui::Color32::from_rgb(206, 241, 235);
const COLOR_ACCENT_BORDER: egui::Color32 = egui::Color32::from_rgb(122, 214, 198);
const COLOR_ACCENT_TEXT: egui::Color32 = egui::Color32::from_rgb(23, 122, 106);
const COLOR_ON_ACCENT: egui::Color32 = egui::Color32::from_rgb(255, 255, 255);

const COLOR_TEST_ACTIVE: egui::Color32 = egui::Color32::from_rgb(91, 154, 245);
const COLOR_TEST_HOVER: egui::Color32 = egui::Color32::from_rgb(72, 138, 236);
const COLOR_TEST_BORDER: egui::Color32 = egui::Color32::from_rgb(64, 130, 224);
const COLOR_PAUSED_ACTIVE: egui::Color32 = egui::Color32::from_rgb(239, 169, 67);
const COLOR_PAUSED_HOVER: egui::Color32 = egui::Color32::from_rgb(228, 154, 48);
const COLOR_PAUSED_BORDER: egui::Color32 = egui::Color32::from_rgb(217, 144, 41);

const COLOR_DANGER_BG: egui::Color32 = egui::Color32::from_rgb(255, 241, 242);
const COLOR_DANGER_HOVER: egui::Color32 = egui::Color32::from_rgb(255, 226, 230);
const COLOR_DANGER_BORDER: egui::Color32 = egui::Color32::from_rgb(245, 188, 194);
const COLOR_DANGER_TEXT: egui::Color32 = egui::Color32::from_rgb(196, 61, 75);

const COLOR_TOGGLE_OFF: egui::Color32 = egui::Color32::from_rgb(207, 229, 225);
const COLOR_TOGGLE_OFF_HOVER: egui::Color32 = egui::Color32::from_rgb(190, 219, 214);
const COLOR_SOFT_SHADOW: egui::Color32 =
    egui::Color32::from_rgba_unmultiplied_const(41, 120, 110, 18);
const COLOR_CARD_SHADOW: egui::Color32 =
    egui::Color32::from_rgba_unmultiplied_const(38, 108, 100, 14);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum ActiveTab {
    #[default]
    Main,
    Tools,
    Advanced,
}

impl ActiveTab {
    const ALL: [Self; 3] = [Self::Main, Self::Tools, Self::Advanced];

    fn index(self) -> usize {
        match self {
            Self::Main => 0,
            Self::Tools => 1,
            Self::Advanced => 2,
        }
    }

    fn label(self) -> &'static str {
        match self {
            Self::Main => "メイン",
            Self::Tools => "ツール設定",
            Self::Advanced => "詳細設定",
        }
    }
}

#[derive(Clone)]
struct LoadedTool {
    preset: ToolPreset,
    draw_clip: Arc<AudioClip>,
    switch_clip: Option<Arc<AudioClip>>,
}

enum UpdateState {
    None,
    Checking(Receiver<Option<Version>>),
    Available(Version),
    Installing(Version, Receiver<Result<PathBuf, String>>),
}

struct SharedMonitorState {
    target_exe: Option<String>,
    paused: bool,
    ignore_ui_cursor: bool,
    suppress_modifier_keys: bool,
    test_playing: bool,
    capturing_shortcut: bool,
    modulation: ModulationSettings,
    tools: Vec<LoadedTool>,
    active_tool_index: usize,
    active_tool_changed_by_shortcut: bool,
    status: AppStatus,
    input_blocked: bool,
}

fn load_app_icon() -> Option<egui::IconData> {
    eframe::icon_data::from_png_bytes(APP_ICON_PNG).ok()
}

pub fn run_gui(instance: SingleInstance) -> Result<(), eframe::Error> {
    let mut viewport = egui::ViewportBuilder::default()
        .with_inner_size([450.0, 520.0])
        .with_min_inner_size([390.0, 380.0]);
    if let Some(icon) = load_app_icon() {
        viewport = viewport.with_icon(Arc::new(icon));
    }

    let native_options = eframe::NativeOptions {
        viewport,
        ..Default::default()
    };

    eframe::run_native(
        WINDOW_TITLE,
        native_options,
        Box::new(|cc| {
            install_japanese_font(&cc.egui_ctx);
            apply_soda_mint_theme(&cc.egui_ctx);
            cc.egui_ctx.options_mut(|opts| {
                // キー入力設定時に Ctrl+Q で終了したり Ctrl+Num+ 等で UI 拡大率が変わるのを防ぐ
                opts.zoom_with_keyboard = false;
                opts.quit_shortcuts.clear();
            });
            let app = DrawSoundApp::new(instance, &cc.egui_ctx);
            if app.config.always_on_top {
                app.apply_window_level(&cc.egui_ctx);
            }
            Ok(Box::new(app))
        }),
    )
}

struct DrawSoundApp {
    active_tab: ActiveTab,
    tab_transition_start: Option<Instant>,
    tab_transition_dir: f32,
    tool_edit_fade_start: Option<Instant>,
    error_fade_start: Option<Instant>,
    had_error: bool,
    config_path: Option<PathBuf>,
    config: AppConfig,
    loaded_tools: Vec<LoadedTool>,
    shortcut_capture: Option<ShortcutCapture>,
    capture_preview_modifier: Option<String>,
    running_apps: Vec<RunningApp>,
    audio: Arc<AudioHandle>,
    shared: Arc<Mutex<SharedMonitorState>>,
    stop_flag: Arc<AtomicBool>,
    monitor_thread: Option<JoinHandle<()>>,
    error_message: Option<String>,
    /// ツール設定タブに表示中の切替効果音の欄。ファイルのドロップ先の判定に使う。
    switch_sound_area: Option<egui::Rect>,
    update: UpdateState,
    instance: Option<SingleInstance>,
}

impl DrawSoundApp {
    fn new(instance: SingleInstance, ctx: &egui::Context) -> Self {
        let mut config_path = default_config_path();
        let mut error_messages: Vec<String> = Vec::new();

        let mut config = if let Some(path) = config_path.as_deref() {
            let loaded = load_config(path);
            if let Some(warn) = loaded.warning {
                error_messages.push(warn);
            }
            if !loaded.can_save {
                config_path = None;
            }
            loaded.config
        } else {
            AppConfig::default()
        };

        let mut config_modified = false;
        let mut loaded_tools = Vec::with_capacity(config.tools.len());
        for tool in &mut config.tools {
            let resolved_draw = resolve_draw_loop(tool.custom_wav_path.as_deref());
            if resolved_draw.fell_back_to_default {
                tool.custom_wav_path = None;
                config_modified = true;
                if let Some(err) = resolved_draw.error_message {
                    error_messages.push(format!("「{}」: {err}", tool.name));
                }
            }

            let resolved_switch = resolve_switch_sound(&tool.switch_sound);
            if resolved_switch.fell_back_to_default {
                tool.switch_sound = resolved_switch.effective_setting;
                config_modified = true;
                if let Some(err) = resolved_switch.error_message {
                    error_messages.push(format!("「{}」: {err}", tool.name));
                }
            }

            loaded_tools.push(LoadedTool {
                preset: tool.clone(),
                draw_clip: resolved_draw.clip,
                switch_clip: resolved_switch.clip,
            });
        }

        if config_modified && let Some(path) = config_path.as_deref() {
            let _ = save_config(path, &config);
        }

        let active_idx = config
            .active_tool_index
            .min(loaded_tools.len().saturating_sub(1));
        config.active_tool_index = active_idx;

        let initial_clip = Arc::clone(&loaded_tools[active_idx].draw_clip);
        let audio = Arc::new(AudioHandle::start(
            initial_clip,
            config.tools[active_idx].volume_gain(),
            config.volume_gain(),
        ));

        let initial_status = if config.target_exe.is_some() {
            AppStatus::WaitingForTargetApp
        } else {
            AppStatus::NoTargetSelected
        };

        let modulation = modulation_from_config(&config);
        let shared = Arc::new(Mutex::new(SharedMonitorState {
            target_exe: config.target_exe.clone(),
            paused: false,
            ignore_ui_cursor: config.ignore_ui_cursor,
            suppress_modifier_keys: config.suppress_modifier_keys,
            test_playing: false,
            capturing_shortcut: false,
            modulation,
            tools: loaded_tools.clone(),
            active_tool_index: active_idx,
            active_tool_changed_by_shortcut: false,
            status: initial_status,
            input_blocked: false,
        }));
        let stop_flag = Arc::new(AtomicBool::new(false));
        let monitor_thread = spawn_monitor_thread(
            Arc::clone(&shared),
            Arc::clone(&audio),
            Arc::clone(&stop_flag),
            ctx.clone(),
        );

        let running_apps = list_running_apps();
        let error_message = if error_messages.is_empty() {
            None
        } else {
            Some(error_messages.join("\n"))
        };

        Self {
            active_tab: ActiveTab::Main,
            tab_transition_start: None,
            tab_transition_dir: 1.0,
            tool_edit_fade_start: None,
            error_fade_start: None,
            had_error: false,
            config_path,
            config,
            loaded_tools,
            shortcut_capture: None,
            capture_preview_modifier: None,
            running_apps,
            audio,
            shared,
            stop_flag,
            monitor_thread: Some(monitor_thread),
            error_message,
            switch_sound_area: None,
            update: UpdateState::Checking(start_check(ctx.clone())),
            instance: Some(instance),
        }
    }

    fn start_shortcut_capture(&mut self) {
        let initial = poll_shortcut_keys(ShortcutKey::ALL);
        let initial_escape = is_escape_down();
        self.shortcut_capture = Some(ShortcutCapture::start(&initial, initial_escape));
        self.capture_preview_modifier = None;
        self.error_message = None;
        if let Ok(mut guard) = self.shared.lock() {
            guard.capturing_shortcut = true;
        }
    }

    fn stop_shortcut_capture(&mut self) {
        self.shortcut_capture = None;
        self.capture_preview_modifier = None;
        if let Ok(mut guard) = self.shared.lock() {
            guard.capturing_shortcut = false;
        }
    }

    fn poll_shortcut_capture(&mut self, window_focused: bool) {
        if self.shortcut_capture.is_none() {
            return;
        }
        if !window_focused {
            self.stop_shortcut_capture();
            return;
        }

        let snap = poll_shortcut_keys(ShortcutKey::ALL);
        let escape_down = is_escape_down();

        let mods = Modifiers::from_flags(snap.ctrl, snap.alt, snap.shift);
        self.capture_preview_modifier =
            mods.format_prefix().map(|prefix| format!("{prefix} + ..."));

        let result = self
            .shortcut_capture
            .as_mut()
            .map(|c| c.poll(&snap, escape_down))
            .unwrap_or(CaptureStepResult::Waiting);

        match result {
            CaptureStepResult::Waiting => {}
            CaptureStepResult::Cancelled => {
                self.stop_shortcut_capture();
            }
            CaptureStepResult::Captured(shortcut) => {
                self.stop_shortcut_capture();
                self.try_set_active_shortcut(Some(shortcut));
            }
        }
    }

    fn switch_tab(&mut self, tab: ActiveTab) {
        if self.active_tab == tab {
            return;
        }
        self.stop_shortcut_capture();
        let idx = self.config.active_tool_index;
        self.normalize_tool_name(idx);
        self.sync_tools_to_shared();
        self.tab_transition_dir = if tab.index() > self.active_tab.index() {
            1.0
        } else {
            -1.0
        };
        self.tab_transition_start = Some(Instant::now());
        self.active_tab = tab;
    }

    fn persist_config(&mut self) {
        if let Some(path) = self.config_path.as_deref()
            && let Err(err) = save_config(path, &self.config)
        {
            self.error_message = Some(err);
        }
    }

    /// 監視スレッドが長い間隔で待っていても、操作ウィンドウでの変更をすぐ反映させる。
    fn wake_monitor(&self) {
        if let Some(handle) = &self.monitor_thread {
            handle.thread().unpark();
        }
    }

    fn apply_window_level(&self, ctx: &egui::Context) {
        let level = if self.config.always_on_top {
            egui::WindowLevel::AlwaysOnTop
        } else {
            egui::WindowLevel::Normal
        };
        ctx.send_viewport_cmd(egui::ViewportCommand::WindowLevel(level));
    }

    fn sync_tools_to_shared(&self) {
        if let Ok(mut guard) = self.shared.lock() {
            guard.tools = self.loaded_tools.clone();
            guard.active_tool_index = self.config.active_tool_index;
        }
    }

    fn sync_modulation_to_shared(&self) {
        let modulation = modulation_from_config(&self.config);
        if let Ok(mut guard) = self.shared.lock() {
            guard.modulation = modulation;
        }
    }

    fn select_target(&mut self, exe_name: Option<String>, display_name: Option<String>) {
        self.config.target_exe = exe_name.clone();
        self.config.target_display_name = display_name;
        if let Ok(mut guard) = self.shared.lock() {
            guard.target_exe = exe_name;
        }
        self.persist_config();
    }

    fn normalize_tool_name(&mut self, idx: usize) {
        if idx >= self.config.tools.len() {
            return;
        }
        let trimmed = self.config.tools[idx].name.trim().to_string();
        let normalized = if trimmed.is_empty() {
            if idx == 0 {
                DEFAULT_TOOL_NAME.to_string()
            } else {
                format!("ツール {}", idx + 1)
            }
        } else {
            trimmed
        };
        if self.config.tools[idx].name != normalized {
            self.config.tools[idx].name = normalized.clone();
        }
        if let Some(loaded) = self.loaded_tools.get_mut(idx) {
            loaded.preset.name = normalized;
        }
    }

    fn play_draw_sound_of(&self, idx: usize) {
        let tool = &self.loaded_tools[idx];
        self.audio
            .set_clip(Arc::clone(&tool.draw_clip), tool.preset.volume_gain());
    }

    fn select_active_tool(&mut self, new_idx: usize, paused: bool) {
        if new_idx >= self.loaded_tools.len() || new_idx == self.config.active_tool_index {
            return;
        }
        self.stop_shortcut_capture();
        let prev_idx = self.config.active_tool_index;
        self.normalize_tool_name(prev_idx);
        self.config.active_tool_index = new_idx;
        if self.active_tab == ActiveTab::Tools {
            self.tool_edit_fade_start = Some(Instant::now());
        }
        self.sync_tools_to_shared();

        self.play_draw_sound_of(new_idx);
        if !paused
            && self.audio.is_healthy()
            && let Some(sfx) = &self.loaded_tools[new_idx].switch_clip
        {
            self.audio.play_one_shot(Arc::clone(sfx));
        }
        self.persist_config();
    }

    fn add_tool(&mut self, paused: bool) {
        self.stop_shortcut_capture();
        let prev_idx = self.config.active_tool_index;
        self.normalize_tool_name(prev_idx);
        let next_num = self.config.tools.len() + 1;
        let preset = ToolPreset::new_named(format!("ツール {next_num}"));
        let loaded = LoadedTool {
            preset: preset.clone(),
            draw_clip: default_audio_clip(),
            switch_clip: Some(default_switch_clip()),
        };
        self.config.tools.push(preset);
        self.loaded_tools.push(loaded);
        let new_idx = self.config.tools.len() - 1;
        self.error_message = None;
        self.select_active_tool(new_idx, paused);
    }

    fn remove_active_tool(&mut self) {
        self.stop_shortcut_capture();
        let delete_idx = self.config.active_tool_index;
        match delete_tool(&mut self.config.tools, delete_idx, delete_idx) {
            Ok(next_active) => {
                self.loaded_tools.remove(delete_idx);
                self.config.active_tool_index = next_active;
                self.sync_tools_to_shared();
                self.play_draw_sound_of(next_active);
                self.error_message = None;
                self.persist_config();
            }
            Err(err) => {
                self.error_message = Some(err);
            }
        }
    }

    fn pick_custom_draw_wav(&mut self) {
        self.stop_shortcut_capture();
        let Some(path) = pick_audio_file("描画音源（WAV / MP3）を選択") else {
            return;
        };

        let idx = self.config.active_tool_index;
        let resolved = resolve_draw_loop(Some(&path));

        if resolved.fell_back_to_default {
            self.config.tools[idx].custom_wav_path = None;
            self.error_message = resolved.error_message;
        } else {
            self.config.tools[idx].custom_wav_path = resolved.active_custom_path;
            self.error_message = None;
        }
        self.loaded_tools[idx].preset = self.config.tools[idx].clone();
        self.loaded_tools[idx].draw_clip = resolved.clip;
        self.play_draw_sound_of(idx);
        self.sync_tools_to_shared();
        self.persist_config();
    }

    fn reset_active_draw_wav(&mut self) {
        self.stop_shortcut_capture();
        let idx = self.config.active_tool_index;
        let clip = default_audio_clip();
        self.config.tools[idx].custom_wav_path = None;
        self.loaded_tools[idx].preset = self.config.tools[idx].clone();
        self.loaded_tools[idx].draw_clip = clip;
        self.play_draw_sound_of(idx);
        self.error_message = None;
        self.sync_tools_to_shared();
        self.persist_config();
    }

    fn set_active_switch_sound(&mut self, setting: SwitchSoundSetting) {
        self.stop_shortcut_capture();
        let idx = self.config.active_tool_index;
        let resolved = resolve_switch_sound(&setting);
        self.config.tools[idx].switch_sound = resolved.effective_setting;
        self.loaded_tools[idx].preset = self.config.tools[idx].clone();
        self.loaded_tools[idx].switch_clip = resolved.clip;
        self.error_message = resolved.error_message;
        self.sync_tools_to_shared();
        self.persist_config();
    }

    fn pick_custom_switch_wav(&mut self) {
        self.stop_shortcut_capture();
        let Some(path) = pick_audio_file("切替効果音（WAV / MP3）を選択") else {
            return;
        };
        self.set_active_switch_sound(SwitchSoundSetting::Custom(path));
    }

    /// ドラッグ中・ドロップされたファイルを扱う。登録できないファイルでは、今の設定を変えない。
    fn handle_file_drop(&mut self, ctx: &egui::Context) {
        let (hovered, dropped) = ctx.input(|i| {
            let hovered: Vec<PathBuf> = i
                .raw
                .hovered_files
                .iter()
                .filter_map(|file| file.path.clone())
                .collect();
            let dropped: Vec<PathBuf> = i
                .raw
                .dropped_files
                .iter()
                .map(|file| file.path().to_path_buf())
                .collect();
            (hovered, dropped)
        });
        // ドラッグ中はマウスの移動が届かないため、カーソルの位置はOSに尋ねる。
        let switch_area = self
            .switch_sound_area
            .filter(|area| pointer_in_window(ctx).is_some_and(|pos| area.contains(pos)));

        if !hovered.is_empty() {
            ctx.request_repaint_after(UI_FILE_DRAG_REPAINT_INTERVAL);
            let message = single_dropped_audio_file(&hovered).map(|_| {
                let kind = if switch_area.is_some() {
                    "切替効果音"
                } else {
                    "描画音源"
                };
                format!("「{}」の{kind}にする", self.config.active_tool().name)
            });
            show_drop_overlay(ctx, switch_area, message);
        }
        if dropped.is_empty() {
            return;
        }

        self.stop_shortcut_capture();
        let result = single_dropped_audio_file(&dropped).and_then(|path| {
            if switch_area.is_some() {
                load_audio_from_path(path, MAX_SWITCH_SECONDS)
            } else {
                load_draw_loop(path)
            }
            .map(|clip| (path.to_path_buf(), Arc::new(clip)))
            .map_err(|err| err.to_string())
        });
        match result {
            Ok((path, clip)) => {
                let idx = self.config.active_tool_index;
                if switch_area.is_some() {
                    self.config.tools[idx].switch_sound = SwitchSoundSetting::Custom(path);
                    self.loaded_tools[idx].switch_clip = Some(clip);
                } else {
                    self.config.tools[idx].custom_wav_path = Some(path);
                    self.loaded_tools[idx].draw_clip = clip;
                }
                self.loaded_tools[idx].preset = self.config.tools[idx].clone();
                if switch_area.is_none() {
                    self.play_draw_sound_of(idx);
                }
                self.error_message = None;
                self.sync_tools_to_shared();
                self.persist_config();
            }
            Err(err) => self.error_message = Some(format!("{err}。音源は変更していません。")),
        }
    }

    fn try_set_active_shortcut(&mut self, candidate: Option<Shortcut>) {
        let idx = self.config.active_tool_index;
        match validate_shortcut_assignment(&self.config.tools, idx, candidate) {
            Ok(()) => {
                self.config.tools[idx].shortcut = candidate;
                self.loaded_tools[idx].preset = self.config.tools[idx].clone();
                self.error_message = None;
                self.sync_tools_to_shared();
                self.persist_config();
            }
            Err(err) => {
                self.error_message = Some(err);
            }
        }
    }

    fn set_paused(&mut self, paused: bool) {
        let mut is_test_playing = false;
        if let Ok(mut guard) = self.shared.lock() {
            guard.paused = paused;
            is_test_playing = guard.test_playing;
        }
        if paused && !is_test_playing {
            self.audio.set_playing(false);
        }
    }

    fn set_test_playing(&mut self, enabled: bool) {
        if let Ok(mut guard) = self.shared.lock() {
            guard.test_playing = enabled;
        }
        if !enabled {
            self.audio.set_playing(false);
        }
    }

    fn poll_update(&mut self, ctx: &egui::Context) {
        match &self.update {
            UpdateState::Checking(rx) => {
                if let Ok(newer) = rx.try_recv() {
                    self.update = newer.map_or(UpdateState::None, UpdateState::Available);
                }
            }
            UpdateState::Installing(version, rx) => match rx.try_recv() {
                Ok(Ok(exe)) => {
                    self.update = UpdateState::None;
                    // 新しいアプリが二重起動とみなされないよう、起動する前に手放す。
                    self.instance = None;
                    match Command::new(exe).spawn() {
                        Ok(_) => ctx.send_viewport_cmd(egui::ViewportCommand::Close),
                        Err(err) => {
                            self.instance = SingleInstance::acquire();
                            self.error_message = Some(format!(
                                "更新しましたが、再起動に失敗しました。アプリを開き直してください ({err})"
                            ));
                        }
                    }
                }
                Ok(Err(err)) => {
                    self.update = UpdateState::Available(*version);
                    self.error_message = Some(err);
                }
                Err(_) => {}
            },
            UpdateState::None | UpdateState::Available(_) => {}
        }
    }

    fn ui_update(&mut self, ui: &mut egui::Ui) {
        let (message, can_install) = match &self.update {
            UpdateState::Available(version) => {
                (format!("新しいバージョンがあります（{version}）"), true)
            }
            UpdateState::Installing(version, _) => (format!("{version}に更新しています…"), false),
            UpdateState::None | UpdateState::Checking(_) => return,
        };

        let mut clicked = false;
        egui::Frame::new()
            .fill(COLOR_ACCENT_SOFT)
            .stroke(egui::Stroke::new(1.0, COLOR_ACCENT_BORDER))
            .corner_radius(egui::CornerRadius::same(10))
            .inner_margin(egui::Margin::symmetric(12, 7))
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.set_min_height(27.0);
                    ui.label(
                        egui::RichText::new(message)
                            .size(12.5)
                            .color(COLOR_ACCENT_TEXT),
                    );
                    if can_install {
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            clicked =
                                standard_action_button(ui, "install_update_btn", "更新して再起動")
                                    .clicked();
                        });
                    }
                });
            });
        ui.add_space(8.0);

        if clicked && let UpdateState::Available(version) = self.update {
            let done = start_install(version, ui.ctx().clone());
            self.update = UpdateState::Installing(version, done);
            self.error_message = None;
        }
    }

    fn current_target_label(&self, status: AppStatus) -> String {
        match &self.config.target_exe {
            None => "（未選択）".to_string(),
            Some(exe) => {
                if let Some(app) = self
                    .running_apps
                    .iter()
                    .find(|app| exe_names_equal(&app.exe_name, exe))
                {
                    format!("{} ({})", app.display_name, app.exe_name)
                } else {
                    let suffix = if status == AppStatus::WaitingForTargetApp {
                        " [未起動]"
                    } else {
                        ""
                    };
                    if let Some(name) = &self.config.target_display_name {
                        format!("{name} ({exe}){suffix}")
                    } else {
                        format!("{exe}{suffix}")
                    }
                }
            }
        }
    }

    fn current_draw_sound_label(&self) -> (String, Option<String>) {
        match &self.config.active_tool().custom_wav_path {
            None => ("標準音源（仮）".to_string(), None),
            Some(path) => (file_name_label(path), Some(path.display().to_string())),
        }
    }

    fn current_switch_sound_label(&self) -> (String, Option<String>) {
        match &self.config.active_tool().switch_sound {
            SwitchSoundSetting::Default => ("標準効果音（仮）".to_string(), None),
            SwitchSoundSetting::Custom(path) => {
                (file_name_label(path), Some(path.display().to_string()))
            }
            SwitchSoundSetting::None => ("なし（OFF）".to_string(), None),
        }
    }

    fn ui_header(&mut self, ui: &mut egui::Ui, status: AppStatus, window_focused: bool) {
        // 1段目：ステータスバッジと最前面固定のトグル
        ui.horizontal(|ui| {
            show_status_pill(ui, status, window_focused);
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                let toggled = toggle_switch(ui, &mut self.config.always_on_top).changed();
                ui.label(
                    egui::RichText::new("最前面に固定")
                        .size(12.0)
                        .color(COLOR_TEXT_SECONDARY),
                )
                .on_hover_text("このウィンドウを、ほかのウィンドウの手前に表示し続けます");
                if toggled {
                    self.apply_window_level(ui.ctx());
                    self.persist_config();
                }
            });
        });

        ui.add_space(10.0);

        // 2段目：スライドインジケーター付きセグメントタブバー
        let mut next_tab = None;
        egui::Frame::new()
            .fill(COLOR_INSET_BG)
            .stroke(egui::Stroke::new(1.0, COLOR_BORDER))
            .corner_radius(egui::CornerRadius::same(10))
            .inner_margin(egui::Margin::same(3))
            .show(ui, |ui| {
                let total_w = ui.available_width();
                let spacing = 4.0;
                let tab_count = ActiveTab::ALL.len() as f32;
                let tab_w = ((total_w - spacing * (tab_count - 1.0)) / tab_count).max(60.0);
                let tab_h = 30.0;

                let (bar_rect, _) =
                    ui.allocate_exact_size(egui::vec2(total_w, tab_h), egui::Sense::hover());

                // 選択インジケーターの滑らかなスライド位置
                let anim_pos = ui.ctx().animate_value_with_time(
                    ui.make_persistent_id("active_tab_indicator"),
                    self.active_tab.index() as f32,
                    0.22,
                );
                let indicator_x = bar_rect.left() + anim_pos * (tab_w + spacing);
                let indicator_rect = egui::Rect::from_min_size(
                    egui::pos2(indicator_x, bar_rect.top()),
                    egui::vec2(tab_w, tab_h),
                );
                ui.painter().rect_filled(
                    indicator_rect.translate(egui::vec2(0.0, 1.5)),
                    8.0,
                    COLOR_SOFT_SHADOW,
                );
                ui.painter().rect(
                    indicator_rect,
                    8.0,
                    COLOR_CARD_BG,
                    egui::Stroke::new(1.0, COLOR_ACCENT_BORDER),
                    egui::StrokeKind::Inside,
                );

                for tab in ActiveTab::ALL {
                    let idx = tab.index();
                    let tab_rect = egui::Rect::from_min_size(
                        egui::pos2(
                            bar_rect.left() + idx as f32 * (tab_w + spacing),
                            bar_rect.top(),
                        ),
                        egui::vec2(tab_w, tab_h),
                    );
                    let id = ui.make_persistent_id(("nav_tab", idx));
                    let resp = ui.interact(tab_rect, id, egui::Sense::click());
                    if resp.hovered() {
                        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                    }
                    if resp.clicked() {
                        next_tab = Some(tab);
                    }

                    let is_selected = self.active_tab == tab;
                    let hover_t = ui.ctx().animate_bool_with_time(
                        id.with("hover"),
                        resp.hovered() && !is_selected,
                        HOVER_ANIM_SECONDS,
                    );
                    if hover_t > 0.01 {
                        let hover_bg = scale_alpha(COLOR_CONTROL_HOVER, hover_t * 0.75);
                        ui.painter().rect_filled(tab_rect, 8.0, hover_bg);
                    }

                    let text_color = if is_selected {
                        COLOR_ACCENT_TEXT
                    } else {
                        lerp_color(COLOR_TEXT_SECONDARY, COLOR_ACCENT_TEXT, hover_t)
                    };
                    let font_id = egui::FontId::proportional(13.0);
                    let galley =
                        ui.painter()
                            .layout_no_wrap(tab.label().to_string(), font_id, text_color);
                    let text_pos = tab_rect.center() - galley.size() * 0.5;
                    ui.painter().galley(text_pos, galley, text_color);
                }
            });

        if let Some(tab) = next_tab {
            self.switch_tab(tab);
        }
    }

    fn ui_errors(&mut self, ui: &mut egui::Ui) -> bool {
        let audio_error = self.audio.error_message();
        let input_blocked = self.shared.lock().is_ok_and(|guard| guard.input_blocked);
        let has_error = audio_error.is_some() || input_blocked || self.error_message.is_some();
        if has_error && !self.had_error {
            self.error_fade_start = Some(Instant::now());
        } else if !has_error {
            self.error_fade_start = None;
        }
        self.had_error = has_error;

        if !has_error {
            return false;
        }

        let opacity = self.error_fade_start.map_or(1.0, |start| {
            let t =
                (start.elapsed().as_secs_f32() / SUB_FADE_DURATION.as_secs_f32()).clamp(0.0, 1.0);
            if t >= 1.0 {
                self.error_fade_start = None;
                1.0
            } else {
                ui.ctx().request_repaint();
                let eased = 1.0 - (1.0 - t).powi(3);
                0.2 + 0.8 * eased
            }
        });

        let mut dismiss = false;
        ui.scope(|ui| {
            ui.multiply_opacity(opacity);
            let mut shown = false;
            if let Some(err) = audio_error {
                show_error_box(ui, &err, None);
                shown = true;
            }
            if input_blocked {
                if shown {
                    ui.add_space(6.0);
                }
                show_error_box(ui, INPUT_BLOCKED_MESSAGE, None);
                shown = true;
            }
            if let Some(err) = self.error_message.clone() {
                if shown {
                    ui.add_space(6.0);
                }
                show_error_box(ui, &err, Some(&mut dismiss));
            }
        });
        if dismiss {
            self.error_message = None;
        }
        true
    }

    fn ui_tool_chips(&mut self, ui: &mut egui::Ui, paused: bool) {
        let mut clicked_tool: Option<usize> = None;
        let unselected_style = AnimatedButtonStyle {
            fill: COLOR_INSET_BG,
            hover_fill: COLOR_CONTROL_HOVER,
            border: COLOR_BORDER,
            hover_border: COLOR_ACCENT_BORDER,
            text: COLOR_TEXT_SECONDARY,
            hover_text: COLOR_TEXT_PRIMARY,
            corner_radius: 14.0,
            font_size: 12.5,
            min_size: egui::vec2(0.0, 28.0),
            padding: egui::vec2(12.0, 5.0),
            border_width: 1.0,
        };
        let selected_style = AnimatedButtonStyle {
            fill: COLOR_ACCENT_SOFT,
            hover_fill: COLOR_ACCENT_SOFT_HOVER,
            border: COLOR_ACCENT,
            hover_border: COLOR_ACCENT_HOVER,
            text: COLOR_ACCENT_TEXT,
            hover_text: COLOR_ACCENT_TEXT,
            corner_radius: 14.0,
            font_size: 12.5,
            min_size: egui::vec2(0.0, 28.0),
            padding: egui::vec2(12.0, 5.0),
            border_width: 1.5,
        };

        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = egui::vec2(6.0, 6.0);
            for (idx, tool) in self.config.tools.iter().enumerate() {
                let selected = idx == self.config.active_tool_index;
                let label = match tool.shortcut {
                    Some(sc) => format!("{}  [{sc}]", tool.name),
                    None => tool.name.clone(),
                };
                let state_t = ui.ctx().animate_bool_with_time(
                    ui.make_persistent_id(("tool_chip_state", idx)),
                    selected,
                    STATE_ANIM_SECONDS,
                );
                let style = lerp_button_style(unselected_style, selected_style, state_t);

                if animated_button(ui, ("tool_chip", idx), &label, style).clicked() {
                    clicked_tool = Some(idx);
                }
            }
        });
        if let Some(idx) = clicked_tool {
            self.select_active_tool(idx, paused);
        }
    }

    fn ui_main_tab(
        &mut self,
        ui: &mut egui::Ui,
        status: AppStatus,
        paused: bool,
        test_playing: bool,
        audio_healthy: bool,
    ) {
        // カード1: 対象のペイントソフト（R3）
        section_card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                ui.label(
                    egui::RichText::new("対象のペイントソフト")
                        .strong()
                        .size(13.5)
                        .color(COLOR_TEXT_PRIMARY),
                );
                help_tooltip_icon(
                    ui,
                    "target_app_help",
                    "配信で使うペイントソフトを起動してリストから選びます。\n対象ソフトが最前面になると自動で反応します。",
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if self.config.target_exe.is_some()
                        && secondary_compact_button(ui, "clear_target_btn", "解除")
                            .on_hover_text("対象の選択を解除します")
                            .clicked()
                    {
                        self.select_target(None, None);
                    }
                });
            });

            let selected_label = self.current_target_label(status);
            let mut newly_selected: Option<(Option<String>, Option<String>)> = None;

            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 8.0;
                // ドロップダウンがウィンドウいっぱいに間延びしないよう、更新ボタンを隣に添えて自然な幅に収める
                let combo_w = (ui.available_width() - 88.0).clamp(160.0, 280.0);
                egui::ComboBox::from_id_salt("target_app_combo")
                    .width(combo_w)
                    .truncate()
                    .selected_text(selected_label)
                    .show_ui(ui, |ui| {
                        let is_none = self.config.target_exe.is_none();
                        if ui.selectable_label(is_none, "（未選択）").clicked() {
                            newly_selected = Some((None, None));
                        }
                        for app in &self.running_apps {
                            let is_selected = self
                                .config
                                .target_exe
                                .as_deref()
                                .is_some_and(|exe| exe_names_equal(exe, &app.exe_name));
                            let label = format!("{} ({})", app.display_name, app.exe_name);
                            if ui.selectable_label(is_selected, label).clicked() {
                                newly_selected = Some((
                                    Some(app.exe_name.clone()),
                                    Some(app.display_name.clone()),
                                ));
                            }
                        }
                    });

                if standard_action_button(ui, "refresh_apps_btn", "一覧を更新")
                    .on_hover_text("起動中のアプリ一覧を再読み込みします")
                    .clicked()
                {
                    self.running_apps = list_running_apps();
                }
            });

            if let Some((exe, name)) = newly_selected {
                self.select_target(exe, name);
            }
        });

        // カード2: ツール切替（R10, R11）
        section_card(ui, |ui| {
            let mut go_to_tools = false;
            ui.horizontal(|ui| {
                ui.label(
                    egui::RichText::new("使用中のツール")
                        .strong()
                        .size(13.5)
                        .color(COLOR_TEXT_PRIMARY),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if secondary_compact_button(ui, "goto_tools_btn", "編集・追加 →").clicked()
                    {
                        go_to_tools = true;
                    }
                });
            });

            self.ui_tool_chips(ui, paused);

            subtle_divider(ui);

            let (draw_label, _) = self.current_draw_sound_label();
            let (switch_label, _) = self.current_switch_sound_label();
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                ui.label(
                    egui::RichText::new("音源:")
                        .size(11.5)
                        .color(COLOR_TEXT_MUTED),
                );
                ui.label(
                    egui::RichText::new(draw_label)
                        .size(11.5)
                        .color(COLOR_TEXT_SECONDARY),
                );
                ui.label(egui::RichText::new("・").size(11.5).color(COLOR_TEXT_MUTED));
                ui.label(
                    egui::RichText::new("切替音:")
                        .size(11.5)
                        .color(COLOR_TEXT_MUTED),
                );
                ui.label(
                    egui::RichText::new(switch_label)
                        .size(11.5)
                        .color(COLOR_TEXT_SECONDARY),
                );
            });

            if go_to_tools {
                self.switch_tab(ActiveTab::Tools);
            }
        });

        // カード3: 再生コントロール（R6, R12）
        section_card(ui, |ui| {
            ui.label(
                egui::RichText::new("再生コントロール")
                    .strong()
                    .size(13.5)
                    .color(COLOR_TEXT_PRIMARY),
            );

            ui.horizontal(|ui| {
                ui.label(
                    egui::RichText::new("音量")
                        .size(12.5)
                        .color(COLOR_TEXT_SECONDARY),
                );
                let mut vol = self.config.volume_percent;
                let slider_w = (ui.available_width() - 64.0).max(120.0);
                ui.spacing_mut().slider_width = slider_w;
                let slider_resp = ui.add(egui::Slider::new(&mut vol, 0..=100).suffix("%"));
                if slider_resp.changed() {
                    self.config.volume_percent = vol;
                    self.audio.set_volume(self.config.volume_gain());
                }
                if slider_resp.drag_stopped() || (slider_resp.changed() && !slider_resp.dragged()) {
                    self.persist_config();
                }
            });

            ui.add_space(4.0);

            let spacing = 8.0;
            let btn_w = ((ui.available_width() - spacing) / 2.0).max(110.0);
            let idle_action_style = AnimatedButtonStyle {
                fill: COLOR_CONTROL_BG,
                hover_fill: COLOR_CONTROL_HOVER,
                border: COLOR_BORDER_STRONG,
                hover_border: COLOR_ACCENT,
                text: COLOR_TEXT_PRIMARY,
                hover_text: COLOR_ACCENT_TEXT,
                corner_radius: 10.0,
                font_size: 12.5,
                min_size: egui::vec2(btn_w, 36.0),
                padding: egui::vec2(10.0, 6.0),
                border_width: 1.2,
            };
            let test_active_style = AnimatedButtonStyle {
                fill: COLOR_TEST_ACTIVE,
                hover_fill: COLOR_TEST_HOVER,
                border: COLOR_TEST_BORDER,
                hover_border: COLOR_TEST_BORDER,
                text: COLOR_ON_ACCENT,
                hover_text: COLOR_ON_ACCENT,
                corner_radius: 10.0,
                font_size: 12.5,
                min_size: egui::vec2(btn_w, 36.0),
                padding: egui::vec2(10.0, 6.0),
                border_width: 1.5,
            };
            let pause_active_style = AnimatedButtonStyle {
                fill: COLOR_PAUSED_ACTIVE,
                hover_fill: COLOR_PAUSED_HOVER,
                border: COLOR_PAUSED_BORDER,
                hover_border: COLOR_PAUSED_BORDER,
                text: COLOR_ON_ACCENT,
                hover_text: COLOR_ON_ACCENT,
                corner_radius: 10.0,
                font_size: 12.5,
                min_size: egui::vec2(btn_w, 36.0),
                padding: egui::vec2(10.0, 6.0),
                border_width: 1.5,
            };

            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = spacing;

                let test_state_t = ui.ctx().animate_bool_with_time(
                    ui.make_persistent_id("test_play_state"),
                    test_playing,
                    STATE_ANIM_SECONDS,
                );
                let test_label = if test_playing {
                    "テスト再生を停止"
                } else {
                    "テスト再生"
                };
                let test_style =
                    lerp_button_style(idle_action_style, test_active_style, test_state_t);

                let test_resp = ui.add_enabled_ui(audio_healthy, |ui| {
                    animated_button(ui, "test_play_btn", test_label, test_style)
                });
                if test_resp
                    .inner
                    .on_disabled_hover_text(
                        "音声出力デバイスが利用できないためテスト再生できません",
                    )
                    .clicked()
                {
                    self.set_test_playing(!test_playing);
                }

                let pause_state_t = ui.ctx().animate_bool_with_time(
                    ui.make_persistent_id("pause_btn_state"),
                    paused,
                    STATE_ANIM_SECONDS,
                );
                let pause_label = if paused {
                    "再開する（ミュート解除）"
                } else {
                    "一時停止（ミュート）"
                };
                let pause_style =
                    lerp_button_style(idle_action_style, pause_active_style, pause_state_t);

                if animated_button(ui, "pause_btn", pause_label, pause_style).clicked() {
                    self.set_paused(!paused);
                }
            });
        });
    }

    fn ui_tools_tab(&mut self, ui: &mut egui::Ui, paused: bool) {
        // カード1: ツール一覧と追加（R10）
        section_card(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    egui::RichText::new(format!("ツール一覧（{}件）", self.config.tools.len()))
                        .strong()
                        .size(13.5)
                        .color(COLOR_TEXT_PRIMARY),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let add_style = AnimatedButtonStyle {
                        fill: COLOR_ACCENT,
                        hover_fill: COLOR_ACCENT_HOVER,
                        border: COLOR_ACCENT,
                        hover_border: COLOR_ACCENT_HOVER,
                        text: COLOR_ON_ACCENT,
                        hover_text: COLOR_ON_ACCENT,
                        corner_radius: 13.0,
                        font_size: 12.0,
                        min_size: egui::vec2(0.0, 26.0),
                        padding: egui::vec2(12.0, 4.0),
                        border_width: 0.0,
                    };
                    if animated_button(ui, "add_tool_btn", "+ ツールを追加", add_style).clicked()
                    {
                        self.add_tool(paused);
                    }
                });
            });

            self.ui_tool_chips(ui, paused);
        });

        // カード2: 選択中ツールの編集（R4, R10, R11）
        let edit_opacity = self.tool_edit_fade_start.map_or(1.0, |start| {
            let t =
                (start.elapsed().as_secs_f32() / SUB_FADE_DURATION.as_secs_f32()).clamp(0.0, 1.0);
            if t >= 1.0 {
                self.tool_edit_fade_start = None;
                1.0
            } else {
                ui.ctx().request_repaint();
                let eased = 1.0 - (1.0 - t).powi(3);
                0.6 + 0.4 * eased
            }
        });

        section_card(ui, |ui| {
            ui.multiply_opacity(edit_opacity);
            let idx = self.config.active_tool_index;
            let can_delete = self.config.tools.len() > 1;
            let mut want_delete = false;

            ui.horizontal(|ui| {
                ui.label(
                    egui::RichText::new("選択中ツールの設定")
                        .strong()
                        .size(13.5)
                        .color(COLOR_TEXT_PRIMARY),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let del_style = AnimatedButtonStyle {
                        fill: COLOR_DANGER_BG,
                        hover_fill: COLOR_DANGER_HOVER,
                        border: COLOR_DANGER_BORDER,
                        hover_border: COLOR_DANGER_TEXT,
                        text: COLOR_DANGER_TEXT,
                        hover_text: COLOR_DANGER_TEXT,
                        corner_radius: 8.0,
                        font_size: 12.0,
                        min_size: egui::vec2(0.0, 24.0),
                        padding: egui::vec2(10.0, 4.0),
                        border_width: 1.0,
                    };
                    let resp = ui.add_enabled_ui(can_delete, |ui| {
                        animated_button(ui, "delete_tool_btn", "このツールを削除", del_style)
                    });
                    if resp
                        .inner
                        .on_disabled_hover_text("最後の 1 件のツールは削除できません")
                        .clicked()
                    {
                        want_delete = true;
                    }
                });
            });

            if want_delete {
                self.remove_active_tool();
                return;
            }

            subtle_divider(ui);

            // 1. ツール名
            let is_capturing = self.shortcut_capture.is_some();
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 4.0;
                form_field_label(ui, "ツール名");
                let name_resp = ui.add_enabled(
                    !is_capturing,
                    egui::TextEdit::singleline(&mut self.config.tools[idx].name)
                        .id_salt(("tool_name_edit", idx))
                        .margin(egui::Margin::symmetric(10, 7))
                        .desired_width(f32::INFINITY),
                );
                if name_resp.changed() && !self.config.tools[idx].name.trim().is_empty() {
                    self.loaded_tools[idx].preset.name = self.config.tools[idx].name.clone();
                    self.sync_tools_to_shared();
                    self.persist_config();
                }
                if name_resp.lost_focus() {
                    self.normalize_tool_name(idx);
                    self.sync_tools_to_shared();
                    self.persist_config();
                }
            });

            subtle_divider(ui);

            // 2. ショートカットキー（キー入力設定・R10）
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 6.0;
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 5.0;
                    form_field_label(ui, "ショートカットキー");
                    help_tooltip_icon(
                        ui,
                        "shortcut_help",
                        "対象ソフトが最前面のとき、登録したキーで切り替えられます。\n対応キー: A〜Z / 0〜9 / テンキー / F1〜F12（Ctrl / Alt / Shift 組み合わせ対応）",
                    );
                });
                let current_shortcut = self.config.active_tool().shortcut;
                let (pill_text, pill_fill, pill_border, pill_text_color, border_w) = if is_capturing
                {
                    let time = ui.input(|i| i.time) as f32;
                    let pulse = 0.5 + 0.5 * (time * 4.5).sin();
                    let text = match self.capture_preview_modifier.as_deref() {
                        Some(prefix) => format!("{prefix}  （主キーを押してください / Escで中止）"),
                        None => "設定したいキーを押してください…  （Escでキャンセル）".to_string(),
                    };
                    (
                        text,
                        lerp_color(COLOR_INSET_BG, COLOR_ACCENT_SOFT, 0.55 + 0.45 * pulse),
                        lerp_color(COLOR_ACCENT_BORDER, COLOR_ACCENT, pulse),
                        COLOR_ACCENT_TEXT,
                        1.4,
                    )
                } else if let Some(sc) = current_shortcut {
                    (
                        sc.to_string(),
                        COLOR_INSET_BG,
                        COLOR_BORDER_STRONG,
                        COLOR_TEXT_PRIMARY,
                        1.0,
                    )
                } else {
                    (
                        "未設定".to_string(),
                        COLOR_INSET_BG,
                        COLOR_BORDER,
                        COLOR_TEXT_MUTED,
                        1.0,
                    )
                };

                egui::Frame::new()
                    .fill(pill_fill)
                    .stroke(egui::Stroke::new(border_w, pill_border))
                    .corner_radius(egui::CornerRadius::same(9))
                    .inner_margin(egui::Margin::symmetric(10, 6))
                    .show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        let mut rich = egui::RichText::new(pill_text)
                            .size(12.5)
                            .color(pill_text_color);
                        if is_capturing || current_shortcut.is_some() {
                            rich = rich.strong();
                        }
                        ui.add(egui::Label::new(rich).truncate());
                    });

                ui.horizontal(|ui| {
                    if is_capturing {
                        if secondary_compact_button(ui, "cancel_capture_btn", "キャンセル")
                            .clicked()
                        {
                            self.stop_shortcut_capture();
                        }
                    } else {
                        if standard_action_button(ui, "capture_shortcut_btn", "キーを入力して設定")
                            .clicked()
                        {
                            if let Some(focused_id) = ui.ctx().memory(|m| m.focused()) {
                                ui.ctx().memory_mut(|m| m.surrender_focus(focused_id));
                            }
                            self.start_shortcut_capture();
                        }
                        if current_shortcut.is_some()
                            && secondary_compact_button(ui, "clear_shortcut_btn", "クリア")
                                .clicked()
                        {
                            self.try_set_active_shortcut(None);
                        }
                    }
                });
            });

            subtle_divider(ui);

            // 3. 描画音源（R4）
            ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 6.0;
                form_field_label(ui, "描画音源（WAV / MP3）");
                let (draw_name, draw_full_path) = self.current_draw_sound_label();
                show_file_pill(ui, &draw_name, draw_full_path.as_deref());
                ui.horizontal(|ui| {
                    if standard_action_button(ui, "pick_draw_wav_btn", "WAV / MP3 を選ぶ…")
                        .clicked()
                    {
                        self.pick_custom_draw_wav();
                    }
                    let has_custom = self.config.active_tool().custom_wav_path.is_some();
                    if ui
                        .add_enabled_ui(has_custom, |ui| {
                            standard_action_button(ui, "reset_draw_wav_btn", "標準音源に戻す")
                        })
                        .inner
                        .clicked()
                    {
                        self.reset_active_draw_wav();
                    }
                });
                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = 6.0;
                    ui.label(
                        egui::RichText::new("音量")
                            .size(12.0)
                            .color(COLOR_TEXT_SECONDARY),
                    );
                    help_tooltip_icon(
                        ui,
                        "tool_volume_help",
                        "このツールの描画音だけの音量です。\n100% が元の音量で、メインタブの音量と掛け合わされます。",
                    );
                    ui.spacing_mut().slider_width = (ui.available_width() - 68.0).max(110.0);
                    let resp = ui.add(
                        egui::Slider::new(
                            &mut self.config.tools[idx].volume_percent,
                            0..=MAX_TOOL_VOLUME_PERCENT,
                        )
                        .suffix("%"),
                    );
                    if resp.changed() {
                        self.loaded_tools[idx].preset = self.config.tools[idx].clone();
                        self.audio
                            .set_clip_gain(self.config.tools[idx].volume_gain());
                        self.sync_tools_to_shared();
                    }
                    if resp.drag_stopped() || (resp.changed() && !resp.dragged()) {
                        self.persist_config();
                    }
                });
            });

            subtle_divider(ui);

            // 4. 切替効果音（R11）
            let switch_section = ui.vertical(|ui| {
                ui.spacing_mut().item_spacing.y = 6.0;
                form_field_label(ui, "切替効果音");
                let (switch_name, switch_full_path) = self.current_switch_sound_label();
                show_file_pill(ui, &switch_name, switch_full_path.as_deref());

                let cur_switch = self.config.active_tool().switch_sound.clone();
                let is_default = cur_switch == SwitchSoundSetting::Default;
                let is_custom = matches!(cur_switch, SwitchSoundSetting::Custom(_));
                let is_none = cur_switch == SwitchSoundSetting::None;

                ui.horizontal(|ui| {
                    if choice_chip_button(ui, "sfx_default_chip", "標準効果音", is_default)
                        .clicked()
                        && !is_default
                    {
                        self.set_active_switch_sound(SwitchSoundSetting::Default);
                    }
                    if choice_chip_button(ui, "sfx_custom_chip", "ファイルを選ぶ…", is_custom)
                        .clicked()
                    {
                        self.pick_custom_switch_wav();
                    }
                    if choice_chip_button(ui, "sfx_none_chip", "なし", is_none).clicked()
                        && !is_none
                    {
                        self.set_active_switch_sound(SwitchSoundSetting::None);
                    }
                });
            });
            self.switch_sound_area = Some(switch_section.response.rect.intersect(ui.clip_rect()));
        });
    }

    fn ui_advanced_tab(&mut self, ui: &mut egui::Ui) {
        // カード1: 表現設定（R8, R9）
        section_card(ui, |ui| {
            ui.label(
                egui::RichText::new("表現設定（速度連動・左右パン）")
                    .strong()
                    .size(13.5)
                    .color(COLOR_TEXT_PRIMARY),
            );

            subtle_divider(ui);

            let mut mod_changed = false;
            let mut should_persist = false;

            let (sv_changed, sv_persist) = modulation_row(
                ui,
                "速度で音量を変化",
                None,
                "強さ",
                &mut self.config.speed_volume_enabled,
                &mut self.config.speed_volume_strength,
            );
            mod_changed |= sv_changed;
            should_persist |= sv_persist;

            subtle_divider(ui);

            let (sp_changed, sp_persist) = modulation_row(
                ui,
                "速度で再生速度を変化",
                Some("速く描くほど音程・テンポが滑らかに上がります"),
                "強さ",
                &mut self.config.speed_pitch_enabled,
                &mut self.config.speed_pitch_strength,
            );
            mod_changed |= sp_changed;
            should_persist |= sp_persist;

            subtle_divider(ui);

            let (pan_changed, pan_persist) = modulation_row(
                ui,
                "左右パン（定位）",
                Some("キャンバスの左右の位置に合わせて音を振ります"),
                "広がり",
                &mut self.config.pan_enabled,
                &mut self.config.pan_strength,
            );
            mod_changed |= pan_changed;
            should_persist |= pan_persist;

            if mod_changed {
                self.sync_modulation_to_shared();
            }
            if should_persist {
                self.persist_config();
            }
        });

        // カード2: 誤再生防止（R6）
        section_card(ui, |ui| {
            ui.label(
                egui::RichText::new("誤再生防止")
                    .strong()
                    .size(13.5)
                    .color(COLOR_TEXT_PRIMARY),
            );

            let mut ignore_ui = self.config.ignore_ui_cursor;
            let toggled = labeled_toggle_row(
                ui,
                "UIカーソル上では鳴らさない",
                Some("ツールバーやメニューなど矢印カーソル上での誤再生を防ぎます。"),
                &mut ignore_ui,
            );

            if toggled {
                self.config.ignore_ui_cursor = ignore_ui;
                if let Ok(mut guard) = self.shared.lock() {
                    guard.ignore_ui_cursor = ignore_ui;
                }
                self.persist_config();
            }

            subtle_divider(ui);

            if labeled_toggle_row(
                ui,
                "Space / Alt / Ctrl 操作中は鳴らさない",
                Some(
                    "画面の移動・回転・拡大やスポイトなど、キーを押しながらの操作で音が鳴るのを防ぎます。",
                ),
                &mut self.config.suppress_modifier_keys,
            ) {
                if let Ok(mut guard) = self.shared.lock() {
                    guard.suppress_modifier_keys = self.config.suppress_modifier_keys;
                }
                self.persist_config();
            }
        });
    }
}

impl Drop for DrawSoundApp {
    fn drop(&mut self) {
        self.stop_flag.store(true, Ordering::Relaxed);
        self.audio.set_playing(false);
        self.wake_monitor();
        if let Some(handle) = self.monitor_thread.take() {
            let _ = handle.join();
        }
    }
}

impl eframe::App for DrawSoundApp {
    // 最小化中はuiが呼ばれないため、更新の結果はここで受け取る。
    fn logic(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.poll_update(ctx);
    }

    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let window_focused = ui.ctx().input(|i| i.focused);
        self.poll_shortcut_capture(window_focused);

        if self.shortcut_capture.is_some() {
            ui.ctx().request_repaint_after(UI_CAPTURE_REPAINT_INTERVAL);
        }

        self.handle_file_drop(ui.ctx());
        // 欄を表示しているときだけ、この後の描画で入れ直す。
        self.switch_sound_area = None;

        let audio_healthy = self.audio.is_healthy();
        let mut shortcut_switched_to: Option<usize> = None;

        let (status, paused, test_playing) = self
            .shared
            .lock()
            .map(|mut g| {
                if g.active_tool_changed_by_shortcut {
                    g.active_tool_changed_by_shortcut = false;
                    shortcut_switched_to = Some(g.active_tool_index);
                }
                (g.status, g.paused, g.test_playing)
            })
            .unwrap_or((AppStatus::NoTargetSelected, false, false));

        if let Some(new_idx) = shortcut_switched_to
            && new_idx < self.config.tools.len()
        {
            self.stop_shortcut_capture();
            let prev_idx = self.config.active_tool_index;
            self.normalize_tool_name(prev_idx);
            self.config.active_tool_index = new_idx;
            self.sync_tools_to_shared();
            self.persist_config();
        }

        egui::Panel::top("app_header")
            .frame(
                egui::Frame::new()
                    .fill(COLOR_HEADER_BG)
                    .stroke(egui::Stroke::new(1.0, COLOR_DIVIDER))
                    .inner_margin(egui::Margin::symmetric(14, 10)),
            )
            .show_separator_line(false)
            .show(ui, |ui| {
                self.ui_header(ui, status, window_focused);
            });

        // タブ切替トランジションの進行度（ease-out cubic）
        let tab_transition = self.tab_transition_start.and_then(|start| {
            let t = (start.elapsed().as_secs_f32() / TAB_TRANSITION_DURATION.as_secs_f32())
                .clamp(0.0, 1.0);
            if t >= 1.0 {
                self.tab_transition_start = None;
                None
            } else {
                ui.ctx().request_repaint();
                let eased = 1.0 - (1.0 - t).powi(3);
                Some((
                    0.2 + 0.8 * eased,
                    (1.0 - eased) * 16.0 * self.tab_transition_dir,
                ))
            }
        });

        egui::CentralPanel::default()
            .frame(
                egui::Frame::new()
                    .fill(COLOR_BG)
                    .inner_margin(egui::Margin::symmetric(14, 12)),
            )
            .show(ui, |ui| {
                self.ui_update(ui);
                if self.ui_errors(ui) {
                    ui.add_space(8.0);
                }
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing = egui::vec2(8.0, 10.0);

                        let render_tab = |app: &mut Self, ui: &mut egui::Ui| match app.active_tab {
                            ActiveTab::Main => {
                                app.ui_main_tab(ui, status, paused, test_playing, audio_healthy);
                            }
                            ActiveTab::Tools => {
                                app.ui_tools_tab(ui, paused);
                            }
                            ActiveTab::Advanced => {
                                app.ui_advanced_tab(ui);
                            }
                        };

                        if let Some((opacity, slide_x)) = tab_transition {
                            let shifted = ui
                                .available_rect_before_wrap()
                                .translate(egui::vec2(slide_x, 0.0));
                            ui.scope_builder(egui::UiBuilder::new().max_rect(shifted), |ui| {
                                ui.multiply_opacity(opacity);
                                render_tab(self, ui);
                            });
                        } else {
                            render_tab(self, ui);
                        }
                    });
            });

        self.wake_monitor();
    }
}

#[derive(Clone, Copy)]
struct AnimatedButtonStyle {
    fill: egui::Color32,
    hover_fill: egui::Color32,
    border: egui::Color32,
    hover_border: egui::Color32,
    text: egui::Color32,
    hover_text: egui::Color32,
    corner_radius: f32,
    font_size: f32,
    min_size: egui::Vec2,
    padding: egui::Vec2,
    border_width: f32,
}

fn lerp_color(a: egui::Color32, b: egui::Color32, t: f32) -> egui::Color32 {
    let t = t.clamp(0.0, 1.0);
    let lerp_u8 =
        |x: u8, y: u8| -> u8 { (f32::from(x) + (f32::from(y) - f32::from(x)) * t).round() as u8 };
    egui::Color32::from_rgba_unmultiplied(
        lerp_u8(a.r(), b.r()),
        lerp_u8(a.g(), b.g()),
        lerp_u8(a.b(), b.b()),
        lerp_u8(a.a(), b.a()),
    )
}

fn scale_alpha(color: egui::Color32, factor: f32) -> egui::Color32 {
    color.gamma_multiply(factor.clamp(0.0, 1.0))
}

fn lerp_button_style(
    a: AnimatedButtonStyle,
    b: AnimatedButtonStyle,
    t: f32,
) -> AnimatedButtonStyle {
    let t = t.clamp(0.0, 1.0);
    AnimatedButtonStyle {
        fill: lerp_color(a.fill, b.fill, t),
        hover_fill: lerp_color(a.hover_fill, b.hover_fill, t),
        border: lerp_color(a.border, b.border, t),
        hover_border: lerp_color(a.hover_border, b.hover_border, t),
        text: lerp_color(a.text, b.text, t),
        hover_text: lerp_color(a.hover_text, b.hover_text, t),
        corner_radius: egui::lerp(a.corner_radius..=b.corner_radius, t),
        font_size: egui::lerp(a.font_size..=b.font_size, t),
        min_size: egui::lerp(a.min_size..=b.min_size, t),
        padding: egui::lerp(a.padding..=b.padding, t),
        border_width: egui::lerp(a.border_width..=b.border_width, t),
    }
}

fn animated_button(
    ui: &mut egui::Ui,
    id_salt: impl egui::AsIdSalt,
    label: &str,
    style: AnimatedButtonStyle,
) -> egui::Response {
    let enabled = ui.is_enabled();
    let font_id = egui::FontId::proportional(style.font_size);
    let galley = ui
        .painter()
        .layout_no_wrap(label.to_string(), font_id.clone(), style.text);
    let desired_size = (galley.size() + style.padding * 2.0).max(style.min_size);

    let (rect, response) = ui.allocate_exact_size(desired_size, egui::Sense::click());
    let id = ui.make_persistent_id(id_salt);

    if enabled && response.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }

    if ui.is_rect_visible(rect) {
        let hover_t = if enabled {
            ui.ctx().animate_bool_with_time(
                id.with("hover"),
                response.hovered(),
                HOVER_ANIM_SECONDS,
            )
        } else {
            0.0
        };
        let press_t = if enabled {
            ui.ctx().animate_bool_with_time(
                id.with("press"),
                response.is_pointer_button_down_on(),
                0.08,
            )
        } else {
            0.0
        };

        let y_offset = -hover_t * 1.2 + press_t * 1.4;
        let draw_rect = rect.translate(egui::vec2(0.0, y_offset));

        if hover_t > 0.01 {
            ui.painter().rect_filled(
                rect.translate(egui::vec2(0.0, 1.5)),
                style.corner_radius,
                scale_alpha(COLOR_SOFT_SHADOW, hover_t),
            );
        }

        let (fill, border, text_color) = if enabled {
            (
                lerp_color(style.fill, style.hover_fill, hover_t),
                lerp_color(style.border, style.hover_border, hover_t),
                lerp_color(style.text, style.hover_text, hover_t),
            )
        } else {
            (COLOR_INSET_BG, COLOR_BORDER, COLOR_TEXT_MUTED)
        };

        let stroke = if style.border_width > 0.0 {
            egui::Stroke::new(style.border_width, border)
        } else {
            egui::Stroke::NONE
        };

        ui.painter().rect(
            draw_rect,
            style.corner_radius,
            fill,
            stroke,
            egui::StrokeKind::Inside,
        );

        let painted_galley = ui
            .painter()
            .layout_no_wrap(label.to_string(), font_id, text_color);
        let text_pos = draw_rect.center() - painted_galley.size() * 0.5;
        ui.painter().galley(text_pos, painted_galley, text_color);
    }

    response
}

fn section_card(ui: &mut egui::Ui, add_contents: impl FnOnce(&mut egui::Ui)) {
    egui::Frame::new()
        .fill(COLOR_CARD_BG)
        .stroke(egui::Stroke::new(1.0, COLOR_BORDER))
        .corner_radius(egui::CornerRadius::same(13))
        .shadow(egui::Shadow {
            offset: [0, 2],
            blur: 8,
            spread: 0,
            color: COLOR_CARD_SHADOW,
        })
        .inner_margin(egui::Margin::symmetric(14, 12))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing = egui::vec2(8.0, 8.0);
            add_contents(ui);
        });
}

fn subtle_divider(ui: &mut egui::Ui) {
    ui.add_space(2.0);
    let (rect, _) =
        ui.allocate_exact_size(egui::vec2(ui.available_width(), 1.0), egui::Sense::hover());
    ui.painter().rect_filled(rect, 0.0, COLOR_DIVIDER);
    ui.add_space(2.0);
}

fn form_field_label(ui: &mut egui::Ui, text: &str) {
    ui.label(
        egui::RichText::new(text)
            .size(12.0)
            .color(COLOR_TEXT_SECONDARY),
    );
}

fn secondary_compact_button(
    ui: &mut egui::Ui,
    id_salt: impl egui::AsIdSalt,
    label: &str,
) -> egui::Response {
    animated_button(
        ui,
        id_salt,
        label,
        AnimatedButtonStyle {
            fill: COLOR_CONTROL_BG,
            hover_fill: COLOR_CONTROL_HOVER,
            border: COLOR_BORDER_STRONG,
            hover_border: COLOR_ACCENT,
            text: COLOR_TEXT_SECONDARY,
            hover_text: COLOR_ACCENT_TEXT,
            corner_radius: 8.0,
            font_size: 11.5,
            min_size: egui::vec2(0.0, 23.0),
            padding: egui::vec2(9.0, 3.0),
            border_width: 1.0,
        },
    )
}

fn standard_action_button(
    ui: &mut egui::Ui,
    id_salt: impl egui::AsIdSalt,
    label: &str,
) -> egui::Response {
    animated_button(
        ui,
        id_salt,
        label,
        AnimatedButtonStyle {
            fill: COLOR_CONTROL_BG,
            hover_fill: COLOR_CONTROL_HOVER,
            border: COLOR_BORDER_STRONG,
            hover_border: COLOR_ACCENT,
            text: COLOR_TEXT_PRIMARY,
            hover_text: COLOR_ACCENT_TEXT,
            corner_radius: 9.0,
            font_size: 12.0,
            min_size: egui::vec2(0.0, 27.0),
            padding: egui::vec2(11.0, 4.0),
            border_width: 1.0,
        },
    )
}

fn choice_chip_button(
    ui: &mut egui::Ui,
    id_salt: impl egui::AsIdSalt + Copy,
    label: &str,
    selected: bool,
) -> egui::Response {
    let unselected_style = AnimatedButtonStyle {
        fill: COLOR_CONTROL_BG,
        hover_fill: COLOR_CONTROL_HOVER,
        border: COLOR_BORDER_STRONG,
        hover_border: COLOR_ACCENT_BORDER,
        text: COLOR_TEXT_PRIMARY,
        hover_text: COLOR_ACCENT_TEXT,
        corner_radius: 13.0,
        font_size: 12.0,
        min_size: egui::vec2(0.0, 27.0),
        padding: egui::vec2(12.0, 4.0),
        border_width: 1.0,
    };
    let selected_style = AnimatedButtonStyle {
        fill: COLOR_ACCENT_SOFT,
        hover_fill: COLOR_ACCENT_SOFT_HOVER,
        border: COLOR_ACCENT,
        hover_border: COLOR_ACCENT_HOVER,
        text: COLOR_ACCENT_TEXT,
        hover_text: COLOR_ACCENT_TEXT,
        corner_radius: 13.0,
        font_size: 12.0,
        min_size: egui::vec2(0.0, 27.0),
        padding: egui::vec2(12.0, 4.0),
        border_width: 1.5,
    };
    let state_t = ui.ctx().animate_bool_with_time(
        ui.make_persistent_id(id_salt).with("state"),
        selected,
        STATE_ANIM_SECONDS,
    );
    let style = lerp_button_style(unselected_style, selected_style, state_t);
    animated_button(ui, id_salt, label, style)
}

fn show_file_pill(ui: &mut egui::Ui, label: &str, full_path: Option<&str>) {
    egui::Frame::new()
        .fill(COLOR_INSET_BG)
        .stroke(egui::Stroke::new(1.0, COLOR_BORDER))
        .corner_radius(egui::CornerRadius::same(9))
        .inner_margin(egui::Margin::symmetric(10, 6))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            let resp = ui.add(
                egui::Label::new(
                    egui::RichText::new(label)
                        .size(12.5)
                        .color(COLOR_TEXT_PRIMARY),
                )
                .truncate(),
            );
            if let Some(path) = full_path {
                resp.on_hover_text(path);
            }
        });
}

fn help_tooltip_icon(ui: &mut egui::Ui, id_salt: impl egui::AsIdSalt, tooltip: &str) {
    let size = egui::vec2(16.0, 16.0);
    let (rect, resp) = ui.allocate_exact_size(size, egui::Sense::hover());
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::Help);
    }

    if ui.is_rect_visible(rect) {
        let hover_t = ui.ctx().animate_bool_with_time(
            ui.make_persistent_id(id_salt).with("help_hover"),
            resp.hovered(),
            HOVER_ANIM_SECONDS,
        );
        let fill = lerp_color(COLOR_INSET_BG, COLOR_ACCENT_SOFT, hover_t);
        let border = lerp_color(COLOR_BORDER_STRONG, COLOR_ACCENT, hover_t);
        let text_color = lerp_color(COLOR_TEXT_MUTED, COLOR_ACCENT_TEXT, hover_t);
        let center = rect.center();
        let radius = size.x * 0.5;

        ui.painter()
            .circle(center, radius, fill, egui::Stroke::new(1.0, border));
        let galley = ui.painter().layout_no_wrap(
            "?".to_string(),
            egui::FontId::proportional(10.5),
            text_color,
        );
        let text_pos = center - galley.size() * 0.5;
        ui.painter().galley(text_pos, galley, text_color);
    }

    resp.on_hover_text(tooltip);
}

fn labeled_toggle_row(
    ui: &mut egui::Ui,
    title: &str,
    tooltip: Option<&str>,
    enabled: &mut bool,
) -> bool {
    let mut changed = false;

    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = 6.0;
        ui.label(
            egui::RichText::new(title)
                .size(13.0)
                .color(COLOR_TEXT_PRIMARY),
        );
        if let Some(tip) = tooltip {
            help_tooltip_icon(ui, ("toggle_help", title), tip);
        }
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if toggle_switch(ui, enabled).changed() {
                changed = true;
            }
        });
    });

    changed
}

fn modulation_row(
    ui: &mut egui::Ui,
    title: &str,
    tooltip: Option<&str>,
    slider_label: &str,
    enabled: &mut bool,
    strength: &mut u8,
) -> (bool, bool) {
    const LABEL_WIDTH: f32 = 44.0;
    let mut mod_changed = false;
    let mut should_persist = false;

    if labeled_toggle_row(ui, title, tooltip, enabled) {
        mod_changed = true;
        should_persist = true;
    }

    let enabled_t = ui.ctx().animate_bool_with_time(
        ui.make_persistent_id(("mod_row_opacity", title)),
        *enabled,
        0.16,
    );

    ui.scope(|ui| {
        ui.multiply_opacity(0.45 + 0.55 * enabled_t);
        ui.horizontal(|ui| {
            ui.add_sized(
                egui::vec2(LABEL_WIDTH, 20.0),
                egui::Label::new(
                    egui::RichText::new(slider_label)
                        .size(12.0)
                        .color(COLOR_TEXT_SECONDARY),
                ),
            );
            let slider_w = (ui.available_width() - 62.0).max(110.0);
            ui.spacing_mut().slider_width = slider_w;
            let resp = ui.add_enabled(*enabled, egui::Slider::new(strength, 0..=100).suffix("%"));
            if resp.changed() {
                mod_changed = true;
            }
            if resp.drag_stopped() || (resp.changed() && !resp.dragged()) {
                should_persist = true;
            }
        });
    });

    (mod_changed, should_persist)
}

fn toggle_switch(ui: &mut egui::Ui, on: &mut bool) -> egui::Response {
    let desired_size = egui::vec2(40.0, 22.0);
    let (rect, mut response) = ui.allocate_exact_size(desired_size, egui::Sense::click());
    if response.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
    }
    if response.clicked() {
        *on = !*on;
        response.mark_changed();
    }
    response
        .widget_info(|| egui::WidgetInfo::selected(egui::Role::Switch, ui.is_enabled(), *on, ""));

    if ui.is_rect_visible(rect) {
        let how_on = ui.ctx().animate_bool_responsive(response.id, *on);
        let hover_t = ui.ctx().animate_bool_with_time(
            response.id.with("hover"),
            response.hovered(),
            HOVER_ANIM_SECONDS,
        );
        let radius = 0.5 * rect.height();
        let off_fill = lerp_color(COLOR_TOGGLE_OFF, COLOR_TOGGLE_OFF_HOVER, hover_t);
        let on_fill = lerp_color(COLOR_ACCENT, COLOR_ACCENT_HOVER, hover_t);
        let bg_fill = lerp_color(off_fill, on_fill, how_on);

        ui.painter().rect_filled(rect, radius, bg_fill);

        let circle_x = egui::lerp((rect.left() + radius)..=(rect.right() - radius), how_on);
        let center = egui::pos2(circle_x, rect.center().y);
        let knob_radius = radius - 3.0 + hover_t * 0.6;
        ui.painter().circle_filled(
            center + egui::vec2(0.0, 1.0),
            knob_radius,
            COLOR_SOFT_SHADOW,
        );
        ui.painter()
            .circle_filled(center, knob_radius, COLOR_ON_ACCENT);
    }

    response
}

fn show_status_pill(ui: &mut egui::Ui, status: AppStatus, window_focused: bool) {
    let (text, dot_color, bg_color, border_color, text_color) = status_badge(status);
    // 配信中に背面で連続再描画して負荷をかけないよう、波紋はテスト再生中またはフォーカス中のみ動かす
    let animate_pulse =
        status == AppStatus::TestPlaying || (window_focused && status == AppStatus::Playing);
    if animate_pulse {
        ui.ctx().request_repaint_after(Duration::from_millis(33));
    }

    egui::Frame::new()
        .fill(bg_color)
        .stroke(egui::Stroke::new(1.0, border_color))
        .corner_radius(egui::CornerRadius::same(14))
        .inner_margin(egui::Margin::symmetric(10, 4))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                let (dot_rect, _) =
                    ui.allocate_exact_size(egui::vec2(12.0, 12.0), egui::Sense::hover());
                let center = dot_rect.center();
                if animate_pulse {
                    let time = ui.input(|i| i.time);
                    let phase = ((time % 1.4) / 1.4) as f32;
                    let ring_radius = 4.0 + phase * 5.0;
                    let ring_color = dot_color.gamma_multiply((1.0 - phase).powi(2) * 0.55);
                    ui.painter().circle_filled(center, ring_radius, ring_color);
                }
                ui.painter().circle_filled(center, 4.0, dot_color);
                ui.label(
                    egui::RichText::new(text)
                        .strong()
                        .size(12.5)
                        .color(text_color),
                );
            });
        });
}

fn modulation_from_config(config: &AppConfig) -> ModulationSettings {
    ModulationSettings {
        speed_volume_enabled: config.speed_volume_enabled,
        speed_volume_strength: f32::from(config.speed_volume_strength.min(100)) / 100.0,
        speed_pitch_enabled: config.speed_pitch_enabled,
        speed_pitch_strength: f32::from(config.speed_pitch_strength.min(100)) / 100.0,
        pan_enabled: config.pan_enabled,
        pan_strength: f32::from(config.pan_strength.min(100)) / 100.0,
    }
}

fn file_name_label(path: &Path) -> String {
    path.file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.display().to_string())
}

fn spawn_monitor_thread(
    shared: Arc<Mutex<SharedMonitorState>>,
    audio: Arc<AudioHandle>,
    stop_flag: Arc<AtomicBool>,
    ctx: egui::Context,
) -> JoinHandle<()> {
    thread::spawn(move || {
        let start = Instant::now();
        let mut monitor = WindowMonitor::new();
        let mut detector = DrawingDetector::new(DEFAULT_INACTIVITY_GRACE_MS);
        let mut shortcut_watcher = ShortcutWatcher::new();
        let mut last_target: Option<String> = None;
        let mut shown_state = ShownStateWatcher::default();

        while !stop_flag.load(Ordering::Relaxed) {
            let (
                target_exe,
                paused,
                ignore_ui_cursor,
                suppress_modifier_keys,
                test_playing,
                capturing_shortcut,
                modulation,
                tools_snapshot,
                active_tool_index,
            ) = shared
                .lock()
                .map(|g| {
                    (
                        g.target_exe.clone(),
                        g.paused,
                        g.ignore_ui_cursor,
                        g.suppress_modifier_keys,
                        g.test_playing,
                        g.capturing_shortcut,
                        g.modulation,
                        g.tools.clone(),
                        g.active_tool_index,
                    )
                })
                .unwrap_or_else(|_| {
                    (
                        None,
                        false,
                        true,
                        true,
                        false,
                        false,
                        ModulationSettings::default(),
                        Vec::new(),
                        0,
                    )
                });

            if target_exe != last_target {
                detector.set_target_selected(target_exe.is_some());
                last_target = target_exe.clone();
            }
            detector.set_paused(paused);
            detector.set_ignore_ui_cursor(ignore_ui_cursor);
            detector.set_suppress_with_keys(suppress_modifier_keys);
            detector.set_modulation(modulation);

            let audio_available = audio.is_healthy();
            detector.set_audio_available(audio_available);
            // つなぎ直したときに、テスト再生がひとりでに再開しないようにする（R12）。
            // 最小化中は操作ウィンドウの描画が止まるため、ここで解除する。
            let test_playing = test_playing && audio_available;
            if !audio_available && let Ok(mut guard) = shared.lock() {
                guard.test_playing = false;
            }
            detector.set_test_playing(test_playing);

            let now_ms = start.elapsed().as_millis() as u64;
            let snapshot = monitor.poll(target_exe.as_deref(), now_ms);

            // ショートカットキーによるツール切替監視（R10, R11）
            let presets: Vec<ToolPreset> =
                tools_snapshot.iter().map(|t| t.preset.clone()).collect();
            let watched_keys: Vec<ShortcutKey> = presets
                .iter()
                .filter_map(|p| p.shortcut.map(|s| s.key))
                .collect();
            let key_snapshot = poll_shortcut_keys(&watched_keys);
            if let Some(new_idx) = shortcut_watcher.detect_triggered(
                snapshot.target_is_foreground && !capturing_shortcut,
                paused,
                &presets,
                active_tool_index,
                &key_snapshot,
            ) && let Some(new_tool) = tools_snapshot.get(new_idx)
            {
                audio.set_clip(
                    Arc::clone(&new_tool.draw_clip),
                    new_tool.preset.volume_gain(),
                );
                if audio_available && let Some(sfx) = &new_tool.switch_clip {
                    audio.play_one_shot(Arc::clone(sfx));
                }
                if let Ok(mut guard) = shared.lock()
                    && new_idx < guard.tools.len()
                {
                    guard.active_tool_index = new_idx;
                    guard.active_tool_changed_by_shortcut = true;
                }
            }

            let interval = poll_interval(
                paused,
                snapshot.target_running,
                snapshot.target_is_foreground,
            );
            let output = detector.update(snapshot);

            if output.should_play {
                audio.set_modulation(output.speed_volume_gain, output.playback_rate, output.pan);
            }
            audio.set_playing(output.should_play);
            if let Ok(mut guard) = shared.lock() {
                guard.status = output.status;
                guard.input_blocked = monitor.is_input_blocked();
            }

            if shown_state.has_changed(ShownState {
                status: output.status,
                active_tool_index,
                input_blocked: monitor.is_input_blocked(),
                audio_connected: audio_available,
                audio_error: if audio_available {
                    None
                } else {
                    audio.error_message()
                },
            }) {
                ctx.request_repaint();
            }

            if interval == ACTIVE_POLL_INTERVAL {
                thread::sleep(interval);
            } else {
                thread::park_timeout(interval);
            }
        }
    })
}

fn status_badge(
    status: AppStatus,
) -> (
    &'static str,
    egui::Color32,
    egui::Color32,
    egui::Color32,
    egui::Color32,
) {
    let (dot, bg, border, text) = match status {
        AppStatus::Playing => (
            egui::Color32::from_rgb(47, 184, 162),
            egui::Color32::from_rgb(224, 247, 243),
            egui::Color32::from_rgb(140, 221, 203),
            egui::Color32::from_rgb(21, 115, 99),
        ),
        AppStatus::TestPlaying => (
            egui::Color32::from_rgb(126, 127, 242),
            egui::Color32::from_rgb(239, 239, 255),
            egui::Color32::from_rgb(196, 197, 250),
            egui::Color32::from_rgb(73, 74, 176),
        ),
        AppStatus::Idle => (
            egui::Color32::from_rgb(79, 164, 245),
            egui::Color32::from_rgb(235, 245, 255),
            egui::Color32::from_rgb(181, 216, 250),
            egui::Color32::from_rgb(34, 96, 158),
        ),
        AppStatus::WaitingForTargetApp => (
            egui::Color32::from_rgb(239, 169, 67),
            egui::Color32::from_rgb(255, 247, 232),
            egui::Color32::from_rgb(247, 215, 158),
            egui::Color32::from_rgb(158, 102, 20),
        ),
        AppStatus::Paused => (
            egui::Color32::from_rgb(143, 168, 170),
            egui::Color32::from_rgb(239, 245, 245),
            egui::Color32::from_rgb(206, 221, 222),
            egui::Color32::from_rgb(76, 102, 104),
        ),
        AppStatus::NoTargetSelected => (
            egui::Color32::from_rgb(235, 96, 112),
            egui::Color32::from_rgb(255, 240, 242),
            egui::Color32::from_rgb(245, 188, 194),
            egui::Color32::from_rgb(186, 52, 68),
        ),
    };
    (status.label(), dot, bg, border, text)
}

fn pointer_in_window(ctx: &egui::Context) -> Option<egui::Pos2> {
    let (x, y) = read_cursor_pos();
    let origin = ctx.input(|i| i.viewport().inner_rect)?.min;
    let on_screen = egui::pos2(x as f32, y as f32) / ctx.pixels_per_point();
    Some((on_screen - origin).to_pos2())
}

/// ドラッグ中のファイルの登録先を示す。登録できないファイルなら、その理由を示す。
fn show_drop_overlay(
    ctx: &egui::Context,
    switch_area: Option<egui::Rect>,
    message: Result<String, String>,
) {
    let (text, fill, border, text_color) = match message {
        Ok(text) => (text, COLOR_ACCENT_SOFT, COLOR_ACCENT, COLOR_ACCENT_TEXT),
        Err(text) => (text, COLOR_DANGER_BG, COLOR_DANGER_TEXT, COLOR_DANGER_TEXT),
    };
    let painter = ctx.layer_painter(egui::LayerId::new(
        egui::Order::Foreground,
        egui::Id::unique("drop_overlay"),
    ));
    let window = ctx.content_rect();
    let area = switch_area.map_or(window.shrink(6.0), |area| area.expand(6.0));
    painter.rect(
        area,
        10.0,
        fill.gamma_multiply(0.7),
        egui::Stroke::new(2.0, border),
        egui::StrokeKind::Inside,
    );

    let galley = painter.layout(
        text,
        egui::FontId::proportional(14.0),
        text_color,
        (window.width() - 72.0).max(120.0),
    );
    let label = egui::Rect::from_center_size(area.center(), galley.size() + egui::vec2(28.0, 18.0));
    painter.rect(
        label,
        10.0,
        COLOR_CARD_BG,
        egui::Stroke::new(1.0, border),
        egui::StrokeKind::Inside,
    );
    painter.galley(label.min + egui::vec2(14.0, 9.0), galley, text_color);
}

fn show_error_box(ui: &mut egui::Ui, message: &str, dismiss: Option<&mut bool>) {
    const CLOSE_BTN_WIDTH: f32 = 56.0;
    const GAP: f32 = 8.0;

    egui::Frame::new()
        .fill(COLOR_DANGER_BG)
        .stroke(egui::Stroke::new(1.0, COLOR_DANGER_BORDER))
        .corner_radius(egui::CornerRadius::same(10))
        .inner_margin(egui::Margin::symmetric(12, 9))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            if let Some(flag) = dismiss {
                let text_w = (ui.available_width() - CLOSE_BTN_WIDTH - GAP).max(120.0);
                ui.horizontal_top(|ui| {
                    ui.spacing_mut().item_spacing.x = GAP;
                    ui.allocate_ui_with_layout(
                        egui::vec2(text_w, 0.0),
                        egui::Layout::top_down(egui::Align::LEFT),
                        |ui| {
                            ui.set_width(text_w);
                            ui.add(
                                egui::Label::new(
                                    egui::RichText::new(message)
                                        .size(12.5)
                                        .color(COLOR_DANGER_TEXT),
                                )
                                .wrap(),
                            );
                        },
                    );
                    let close_style = AnimatedButtonStyle {
                        fill: COLOR_CARD_BG,
                        hover_fill: COLOR_DANGER_HOVER,
                        border: COLOR_DANGER_BORDER,
                        hover_border: COLOR_DANGER_TEXT,
                        text: COLOR_DANGER_TEXT,
                        hover_text: COLOR_DANGER_TEXT,
                        corner_radius: 7.0,
                        font_size: 11.5,
                        min_size: egui::vec2(CLOSE_BTN_WIDTH, 22.0),
                        padding: egui::vec2(8.0, 2.0),
                        border_width: 1.0,
                    };
                    if animated_button(ui, "dismiss_error_btn", "閉じる", close_style).clicked()
                    {
                        *flag = true;
                    }
                });
            } else {
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(message)
                            .size(12.5)
                            .color(COLOR_DANGER_TEXT),
                    )
                    .wrap(),
                );
            }
        });
}

fn apply_soda_mint_theme(ctx: &egui::Context) {
    let mut style = (*ctx.global_style()).clone();

    let mut visuals = egui::Visuals::light();
    visuals.panel_fill = COLOR_BG;
    visuals.window_fill = COLOR_CARD_BG;
    visuals.window_stroke = egui::Stroke::new(1.0, COLOR_BORDER);
    visuals.window_corner_radius = egui::CornerRadius::same(12);
    visuals.extreme_bg_color = COLOR_INSET_BG;
    visuals.faint_bg_color = COLOR_INSET_BG;
    visuals.override_text_color = Some(COLOR_TEXT_PRIMARY);
    visuals.selection.bg_fill = COLOR_ACCENT;
    visuals.selection.stroke = egui::Stroke::new(1.0, COLOR_ON_ACCENT);
    visuals.slider_trailing_fill = true;

    let radius = egui::CornerRadius::same(9);
    visuals.widgets.noninteractive.bg_fill = COLOR_CARD_BG;
    visuals.widgets.noninteractive.weak_bg_fill = COLOR_INSET_BG;
    visuals.widgets.noninteractive.bg_stroke = egui::Stroke::new(1.0, COLOR_BORDER);
    visuals.widgets.noninteractive.fg_stroke = egui::Stroke::new(1.0, COLOR_TEXT_SECONDARY);
    visuals.widgets.noninteractive.corner_radius = radius;

    visuals.widgets.inactive.bg_fill = COLOR_CONTROL_BG;
    visuals.widgets.inactive.weak_bg_fill = COLOR_CONTROL_BG;
    visuals.widgets.inactive.bg_stroke = egui::Stroke::new(1.0, COLOR_BORDER_STRONG);
    visuals.widgets.inactive.fg_stroke = egui::Stroke::new(1.0, COLOR_TEXT_PRIMARY);
    visuals.widgets.inactive.corner_radius = radius;

    visuals.widgets.hovered.bg_fill = COLOR_CONTROL_HOVER;
    visuals.widgets.hovered.weak_bg_fill = COLOR_CONTROL_HOVER;
    visuals.widgets.hovered.bg_stroke = egui::Stroke::new(1.2, COLOR_ACCENT);
    visuals.widgets.hovered.fg_stroke = egui::Stroke::new(1.0, COLOR_ACCENT_TEXT);
    visuals.widgets.hovered.corner_radius = radius;

    visuals.widgets.active.bg_fill = COLOR_CONTROL_ACTIVE;
    visuals.widgets.active.weak_bg_fill = COLOR_CONTROL_ACTIVE;
    visuals.widgets.active.bg_stroke = egui::Stroke::new(1.5, COLOR_ACCENT);
    visuals.widgets.active.fg_stroke = egui::Stroke::new(1.0, COLOR_ACCENT_TEXT);
    visuals.widgets.active.corner_radius = radius;

    visuals.widgets.open.bg_fill = COLOR_CONTROL_HOVER;
    visuals.widgets.open.weak_bg_fill = COLOR_CONTROL_HOVER;
    visuals.widgets.open.bg_stroke = egui::Stroke::new(1.2, COLOR_ACCENT);
    visuals.widgets.open.fg_stroke = egui::Stroke::new(1.0, COLOR_TEXT_PRIMARY);
    visuals.widgets.open.corner_radius = radius;

    style.visuals = visuals;
    style.animation_time = 0.16;
    style.spacing.item_spacing = egui::vec2(8.0, 8.0);
    style.spacing.button_padding = egui::vec2(10.0, 5.0);
    style.spacing.combo_height = 240.0;
    style.spacing.tooltip_width = 260.0;
    style.spacing.interact_size.y = 26.0;

    style
        .text_styles
        .insert(egui::TextStyle::Body, egui::FontId::proportional(13.0));
    style
        .text_styles
        .insert(egui::TextStyle::Button, egui::FontId::proportional(12.5));
    style
        .text_styles
        .insert(egui::TextStyle::Small, egui::FontId::proportional(11.5));
    style
        .text_styles
        .insert(egui::TextStyle::Heading, egui::FontId::proportional(15.0));

    ctx.set_global_style(style);
}

fn install_japanese_font(ctx: &egui::Context) {
    // Windows の日本語フォント（特に游ゴシック）は egui 上で行ボックスの上寄りに
    // 描画されやすいため、y_offset_factor で視覚的な垂直中央へ補正する。
    const CANDIDATES: &[(&str, f32)] = &[
        (r"C:\Windows\Fonts\YuGothM.ttc", 0.19),
        (r"C:\Windows\Fonts\YuGothR.ttc", 0.19),
        (r"C:\Windows\Fonts\meiryo.ttc", 0.14),
        (r"C:\Windows\Fonts\msgothic.ttc", 0.10),
    ];

    for &(path, y_offset_factor) in CANDIDATES {
        if let Ok(bytes) = fs::read(Path::new(path)) {
            let mut fonts = egui::FontDefinitions::default();
            let mut font_data = egui::FontData::from_owned(bytes);
            font_data.tweak.y_offset_factor = y_offset_factor;
            fonts
                .font_data
                .insert("windows_jp".to_owned(), Arc::new(font_data));
            if let Some(family) = fonts.families.get_mut(&egui::FontFamily::Proportional) {
                family.insert(0, "windows_jp".to_owned());
            }
            if let Some(family) = fonts.families.get_mut(&egui::FontFamily::Monospace) {
                family.push("windows_jp".to_owned());
            }
            ctx.set_fonts(fonts);
            return;
        }
    }
}
