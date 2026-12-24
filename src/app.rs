use crate::audio_data::{
    AudioClip, default_audio_clip, default_switch_clip, resolve_audio_source, resolve_switch_sound,
};
use crate::audio_output::AudioHandle;
use crate::config::{AppConfig, default_config_path, load_config, save_config};
use crate::detector::{
    AppStatus, DEFAULT_INACTIVITY_GRACE_MS, DrawingDetector, ModulationSettings,
};
use crate::platform::{RunningApp, exe_names_equal};
use crate::tools::{
    CaptureStepResult, DEFAULT_TOOL_NAME, Modifiers, Shortcut, ShortcutCapture, ShortcutKey,
    ShortcutWatcher, SwitchSoundSetting, ToolPreset, delete_tool, validate_shortcut_assignment,
};
use crate::win_monitor::{WindowMonitor, is_escape_down, list_running_apps, poll_shortcut_keys};
use eframe::egui;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

const MONITOR_POLL_INTERVAL: Duration = Duration::from_millis(10);
const UI_REPAINT_INTERVAL: Duration = Duration::from_millis(100);
const UI_CAPTURE_REPAINT_INTERVAL: Duration = Duration::from_millis(16);

// 落ち着いたダーク基調のカラーパレット（OBS やペイントソフトに馴染む低彩度スレート系）
const COLOR_BG: egui::Color32 = egui::Color32::from_rgb(20, 22, 28);
const COLOR_HEADER_BG: egui::Color32 = egui::Color32::from_rgb(25, 28, 36);
const COLOR_CARD_BG: egui::Color32 = egui::Color32::from_rgb(31, 35, 44);
const COLOR_INSET_BG: egui::Color32 = egui::Color32::from_rgb(22, 25, 32);
const COLOR_CONTROL_BG: egui::Color32 = egui::Color32::from_rgb(41, 46, 58);
const COLOR_CONTROL_HOVER: egui::Color32 = egui::Color32::from_rgb(53, 60, 76);
const COLOR_CONTROL_ACTIVE: egui::Color32 = egui::Color32::from_rgb(63, 71, 90);
const COLOR_BORDER: egui::Color32 = egui::Color32::from_rgb(49, 55, 69);
const COLOR_BORDER_STRONG: egui::Color32 = egui::Color32::from_rgb(76, 86, 108);
const COLOR_DIVIDER: egui::Color32 = egui::Color32::from_rgb(42, 47, 59);

const COLOR_TEXT_PRIMARY: egui::Color32 = egui::Color32::from_rgb(233, 236, 242);
const COLOR_TEXT_SECONDARY: egui::Color32 = egui::Color32::from_rgb(156, 164, 180);
const COLOR_TEXT_MUTED: egui::Color32 = egui::Color32::from_rgb(116, 124, 142);

const COLOR_ACCENT: egui::Color32 = egui::Color32::from_rgb(79, 125, 243);
const COLOR_ACCENT_SOFT: egui::Color32 = egui::Color32::from_rgb(36, 51, 84);
const COLOR_ACCENT_TEXT: egui::Color32 = egui::Color32::from_rgb(245, 248, 255);

const COLOR_TEST_ACTIVE: egui::Color32 = egui::Color32::from_rgb(128, 79, 206);
const COLOR_TEST_BORDER: egui::Color32 = egui::Color32::from_rgb(165, 118, 240);
const COLOR_PAUSED_ACTIVE: egui::Color32 = egui::Color32::from_rgb(168, 118, 30);
const COLOR_PAUSED_BORDER: egui::Color32 = egui::Color32::from_rgb(214, 158, 52);

const COLOR_DANGER_BG: egui::Color32 = egui::Color32::from_rgb(56, 28, 33);
const COLOR_DANGER_BORDER: egui::Color32 = egui::Color32::from_rgb(166, 66, 78);
const COLOR_DANGER_TEXT: egui::Color32 = egui::Color32::from_rgb(249, 198, 204);

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
enum ActiveTab {
    #[default]
    Main,
    Tools,
    Advanced,
}

impl ActiveTab {
    const ALL: [Self; 3] = [Self::Main, Self::Tools, Self::Advanced];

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

struct SharedMonitorState {
    target_exe: Option<String>,
    paused: bool,
    ignore_ui_cursor: bool,
    test_playing: bool,
    capturing_shortcut: bool,
    modulation: ModulationSettings,
    tools: Vec<LoadedTool>,
    active_tool_index: usize,
    active_tool_changed_by_shortcut: bool,
    status: AppStatus,
}

pub fn run_gui() -> Result<(), eframe::Error> {
    let native_options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([450.0, 520.0])
            .with_min_inner_size([390.0, 380.0]),
        ..Default::default()
    };

    eframe::run_native(
        "Draw Sound Player",
        native_options,
        Box::new(|cc| {
            install_japanese_font(&cc.egui_ctx);
            apply_dark_theme(&cc.egui_ctx);
            cc.egui_ctx.options_mut(|opts| {
                // キー入力設定時に Ctrl+Q で終了したり Ctrl+Num+ 等で UI 拡大率が変わるのを防ぐ
                opts.zoom_with_keyboard = false;
                opts.quit_shortcuts.clear();
            });
            Ok(Box::new(DrawSoundApp::new()))
        }),
    )
}

struct DrawSoundApp {
    active_tab: ActiveTab,
    config_path: Option<PathBuf>,
    config: AppConfig,
    loaded_tools: Vec<LoadedTool>,
    shortcut_capture: Option<ShortcutCapture>,
    capture_preview_modifier: Option<String>,
    running_apps: Vec<RunningApp>,
    audio: Option<Arc<AudioHandle>>,
    shared: Arc<Mutex<SharedMonitorState>>,
    stop_flag: Arc<AtomicBool>,
    monitor_thread: Option<JoinHandle<()>>,
    error_message: Option<String>,
    audio_error_message: Option<String>,
}

impl DrawSoundApp {
    fn new() -> Self {
        let config_path = default_config_path();
        let mut error_messages: Vec<String> = Vec::new();

        let mut config = if let Some(path) = config_path.as_deref() {
            let loaded = load_config(path);
            if let Some(warn) = loaded.warning {
                error_messages.push(warn);
            }
            loaded.config
        } else {
            AppConfig::default()
        };

        let mut config_modified = false;
        let mut loaded_tools = Vec::with_capacity(config.tools.len());
        for tool in &mut config.tools {
            let resolved_draw = resolve_audio_source(tool.custom_wav_path.as_deref());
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
        let (audio, audio_error_message) =
            match AudioHandle::start(initial_clip, config.volume_gain()) {
                Ok(handle) => (Some(Arc::new(handle)), None),
                Err(err) => (None, Some(err)),
            };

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
            test_playing: false,
            capturing_shortcut: false,
            modulation,
            tools: loaded_tools.clone(),
            active_tool_index: active_idx,
            active_tool_changed_by_shortcut: false,
            status: initial_status,
        }));
        let stop_flag = Arc::new(AtomicBool::new(false));
        let monitor_thread =
            spawn_monitor_thread(Arc::clone(&shared), audio.clone(), Arc::clone(&stop_flag));

        let running_apps = list_running_apps();
        let error_message = if error_messages.is_empty() {
            None
        } else {
            Some(error_messages.join("\n"))
        };

        Self {
            active_tab: ActiveTab::Main,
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
            audio_error_message,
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
        self.active_tab = tab;
    }

    fn persist_config(&mut self) {
        if let Some(path) = self.config_path.as_deref()
            && let Err(err) = save_config(path, &self.config)
        {
            self.error_message = Some(err);
        }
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

    fn select_active_tool(&mut self, new_idx: usize, paused: bool) {
        if new_idx >= self.loaded_tools.len() || new_idx == self.config.active_tool_index {
            return;
        }
        self.stop_shortcut_capture();
        let prev_idx = self.config.active_tool_index;
        self.normalize_tool_name(prev_idx);
        self.config.active_tool_index = new_idx;
        self.sync_tools_to_shared();

        if let Some(audio) = &self.audio {
            audio.set_clip(Arc::clone(&self.loaded_tools[new_idx].draw_clip));
            if !paused
                && audio.is_healthy()
                && let Some(sfx) = &self.loaded_tools[new_idx].switch_clip
            {
                audio.play_one_shot(Arc::clone(sfx));
            }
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
                if let Some(audio) = &self.audio {
                    audio.set_clip(Arc::clone(&self.loaded_tools[next_active].draw_clip));
                }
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
        let Some(path) = rfd::FileDialog::new()
            .set_title("描画音源（WAV / MP3）を選択")
            .add_filter("音声ファイル (WAV / MP3)", &["wav", "mp3"])
            .pick_file()
        else {
            return;
        };

        let idx = self.config.active_tool_index;
        let resolved = resolve_audio_source(Some(&path));
        if let Some(audio) = &self.audio {
            audio.set_clip(Arc::clone(&resolved.clip));
        }

        if resolved.fell_back_to_default {
            self.config.tools[idx].custom_wav_path = None;
            self.error_message = resolved.error_message;
        } else {
            self.config.tools[idx].custom_wav_path = resolved.active_custom_path;
            self.error_message = None;
        }
        self.loaded_tools[idx].preset = self.config.tools[idx].clone();
        self.loaded_tools[idx].draw_clip = resolved.clip;
        self.sync_tools_to_shared();
        self.persist_config();
    }

    fn reset_active_draw_wav(&mut self) {
        self.stop_shortcut_capture();
        let idx = self.config.active_tool_index;
        let clip = default_audio_clip();
        if let Some(audio) = &self.audio {
            audio.set_clip(Arc::clone(&clip));
        }
        self.config.tools[idx].custom_wav_path = None;
        self.loaded_tools[idx].preset = self.config.tools[idx].clone();
        self.loaded_tools[idx].draw_clip = clip;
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
        let Some(path) = rfd::FileDialog::new()
            .set_title("切替効果音（WAV / MP3）を選択")
            .add_filter("音声ファイル (WAV / MP3)", &["wav", "mp3"])
            .pick_file()
        else {
            return;
        };
        self.set_active_switch_sound(SwitchSoundSetting::Custom(path));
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
        if paused
            && !is_test_playing
            && let Some(audio) = &self.audio
        {
            audio.set_playing(false);
        }
    }

    fn set_test_playing(&mut self, enabled: bool) {
        if let Ok(mut guard) = self.shared.lock() {
            guard.test_playing = enabled;
        }
        if !enabled && let Some(audio) = &self.audio {
            audio.set_playing(false);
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

    fn active_tool_summary(&self) -> String {
        let tool = self.config.active_tool();
        match tool.shortcut {
            Some(sc) => format!("{}  [{sc}]", tool.name),
            None => tool.name.clone(),
        }
    }

    fn ui_header(&mut self, ui: &mut egui::Ui, status: AppStatus) {
        let active_summary = self.active_tool_summary();

        // 1段目：ステータスバッジ + 現在のツール表示
        ui.horizontal(|ui| {
            show_status_pill(ui, status);

            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                egui::Frame::new()
                    .fill(COLOR_INSET_BG)
                    .stroke(egui::Stroke::new(1.0, COLOR_BORDER))
                    .corner_radius(egui::CornerRadius::same(12))
                    .inner_margin(egui::Margin::symmetric(10, 4))
                    .show(ui, |ui| {
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new(active_summary)
                                    .size(12.0)
                                    .color(COLOR_TEXT_SECONDARY),
                            )
                            .truncate(),
                        );
                    });
            });
        });

        ui.add_space(10.0);

        // 2段目：セグメントタブバー
        let mut next_tab = None;
        egui::Frame::new()
            .fill(COLOR_INSET_BG)
            .stroke(egui::Stroke::new(1.0, COLOR_BORDER))
            .corner_radius(egui::CornerRadius::same(8))
            .inner_margin(egui::Margin::same(3))
            .show(ui, |ui| {
                let total_w = ui.available_width();
                let spacing = 4.0;
                let tab_w = ((total_w - spacing * 2.0) / ActiveTab::ALL.len() as f32).max(60.0);

                ui.horizontal(|ui| {
                    ui.spacing_mut().item_spacing.x = spacing;
                    for tab in ActiveTab::ALL {
                        let is_selected = self.active_tab == tab;
                        let (fill, stroke, text_color) = if is_selected {
                            (
                                COLOR_ACCENT_SOFT,
                                egui::Stroke::new(1.0, COLOR_ACCENT),
                                COLOR_ACCENT_TEXT,
                            )
                        } else {
                            (
                                egui::Color32::TRANSPARENT,
                                egui::Stroke::NONE,
                                COLOR_TEXT_SECONDARY,
                            )
                        };

                        let mut text = egui::RichText::new(tab.label())
                            .size(13.0)
                            .color(text_color);
                        if is_selected {
                            text = text.strong();
                        }

                        let btn = egui::Button::new(text)
                            .fill(fill)
                            .stroke(stroke)
                            .corner_radius(egui::CornerRadius::same(6))
                            .min_size(egui::vec2(tab_w, 28.0));
                        if ui.add(btn).clicked() {
                            next_tab = Some(tab);
                        }
                    }
                });
            });

        if let Some(tab) = next_tab {
            self.switch_tab(tab);
        }
    }

    fn ui_errors(&mut self, ui: &mut egui::Ui) -> bool {
        let mut shown = false;
        if let Some(err) = self.audio_error_message.clone() {
            show_error_box(ui, &err, None);
            shown = true;
        }
        if let Some(err) = self.error_message.clone() {
            if shown {
                ui.add_space(6.0);
            }
            let mut dismiss = false;
            show_error_box(ui, &err, Some(&mut dismiss));
            if dismiss {
                self.error_message = None;
            }
            shown = true;
        }
        shown
    }

    fn ui_tool_chips(&mut self, ui: &mut egui::Ui, paused: bool) {
        let mut clicked_tool: Option<usize> = None;
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = egui::vec2(6.0, 6.0);
            for (idx, tool) in self.config.tools.iter().enumerate() {
                let selected = idx == self.config.active_tool_index;
                let label = match tool.shortcut {
                    Some(sc) => format!("{}  [{sc}]", tool.name),
                    None => tool.name.clone(),
                };
                let (fill, stroke, text_color) = if selected {
                    (
                        COLOR_ACCENT_SOFT,
                        egui::Stroke::new(1.2, COLOR_ACCENT),
                        COLOR_ACCENT_TEXT,
                    )
                } else {
                    (
                        COLOR_INSET_BG,
                        egui::Stroke::new(1.0, COLOR_BORDER),
                        COLOR_TEXT_SECONDARY,
                    )
                };

                let mut text = egui::RichText::new(label).size(12.5).color(text_color);
                if selected {
                    text = text.strong();
                }

                let btn = egui::Button::new(text)
                    .fill(fill)
                    .stroke(stroke)
                    .corner_radius(egui::CornerRadius::same(7))
                    .min_size(egui::vec2(0.0, 28.0));
                if ui.add(btn).clicked() {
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
                ui.label(
                    egui::RichText::new("対象のペイントソフト")
                        .strong()
                        .size(13.5)
                        .color(COLOR_TEXT_PRIMARY),
                );
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if self.config.target_exe.is_some()
                        && ui
                            .add(secondary_compact_button("解除"))
                            .on_hover_text("対象の選択を解除します")
                            .clicked()
                    {
                        self.select_target(None, None);
                    }
                    if ui
                        .add(secondary_compact_button("一覧を更新"))
                        .on_hover_text("起動中のアプリ一覧を再読み込みします")
                        .clicked()
                    {
                        self.running_apps = list_running_apps();
                    }
                });
            });

            let selected_label = self.current_target_label(status);
            let mut newly_selected: Option<(Option<String>, Option<String>)> = None;

            egui::ComboBox::from_id_salt("target_app_combo")
                .width(ui.available_width())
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
                            newly_selected =
                                Some((Some(app.exe_name.clone()), Some(app.display_name.clone())));
                        }
                    }
                });

            if let Some((exe, name)) = newly_selected {
                self.select_target(exe, name);
            }

            if status == AppStatus::NoTargetSelected {
                ui.label(
                    egui::RichText::new(
                        "配信で使うペイントソフトを起動して、上のリストから選んでください。",
                    )
                    .size(11.5)
                    .color(COLOR_TEXT_MUTED),
                );
            } else if status == AppStatus::WaitingForTargetApp {
                ui.label(
                    egui::RichText::new(
                        "対象ソフトが起動して最前面になると、自動で反応を再開します。",
                    )
                    .size(11.5)
                    .color(COLOR_TEXT_MUTED),
                );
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
                    if ui.add(secondary_compact_button("編集・追加 →")).clicked() {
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
                    if let Some(audio) = &self.audio {
                        audio.set_volume(self.config.volume_gain());
                    }
                }
                if slider_resp.drag_stopped() || (slider_resp.changed() && !slider_resp.dragged()) {
                    self.persist_config();
                }
            });

            ui.add_space(4.0);

            let spacing = 8.0;
            let btn_w = ((ui.available_width() - spacing) / 2.0).max(110.0);
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = spacing;

                let test_btn = if test_playing {
                    egui::Button::new(
                        egui::RichText::new("テスト再生を停止")
                            .strong()
                            .color(COLOR_ACCENT_TEXT),
                    )
                    .fill(COLOR_TEST_ACTIVE)
                    .stroke(egui::Stroke::new(1.0, COLOR_TEST_BORDER))
                    .corner_radius(egui::CornerRadius::same(7))
                    .min_size(egui::vec2(btn_w, 34.0))
                } else {
                    egui::Button::new(egui::RichText::new("テスト再生").color(COLOR_TEXT_PRIMARY))
                        .fill(COLOR_CONTROL_BG)
                        .stroke(egui::Stroke::new(1.0, COLOR_BORDER_STRONG))
                        .corner_radius(egui::CornerRadius::same(7))
                        .min_size(egui::vec2(btn_w, 34.0))
                };

                if ui
                    .add_enabled(audio_healthy, test_btn)
                    .on_disabled_hover_text(
                        "音声出力デバイスが利用できないためテスト再生できません",
                    )
                    .clicked()
                {
                    self.set_test_playing(!test_playing);
                }

                let pause_btn = if paused {
                    egui::Button::new(
                        egui::RichText::new("再開する（ミュート解除）")
                            .strong()
                            .color(COLOR_ACCENT_TEXT),
                    )
                    .fill(COLOR_PAUSED_ACTIVE)
                    .stroke(egui::Stroke::new(1.0, COLOR_PAUSED_BORDER))
                    .corner_radius(egui::CornerRadius::same(7))
                    .min_size(egui::vec2(btn_w, 34.0))
                } else {
                    egui::Button::new(
                        egui::RichText::new("一時停止（ミュート）").color(COLOR_TEXT_PRIMARY),
                    )
                    .fill(COLOR_CONTROL_BG)
                    .stroke(egui::Stroke::new(1.0, COLOR_BORDER_STRONG))
                    .corner_radius(egui::CornerRadius::same(7))
                    .min_size(egui::vec2(btn_w, 34.0))
                };

                if ui.add(pause_btn).clicked() {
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
                    let add_btn = egui::Button::new(
                        egui::RichText::new("+ ツールを追加")
                            .size(12.0)
                            .strong()
                            .color(COLOR_ACCENT_TEXT),
                    )
                    .fill(COLOR_ACCENT)
                    .stroke(egui::Stroke::NONE)
                    .corner_radius(egui::CornerRadius::same(6))
                    .min_size(egui::vec2(0.0, 24.0));
                    if ui.add(add_btn).clicked() {
                        self.add_tool(paused);
                    }
                });
            });

            self.ui_tool_chips(ui, paused);
        });

        // カード2: 選択中ツールの編集（R4, R10, R11）
        section_card(ui, |ui| {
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
                    let del_btn = egui::Button::new(
                        egui::RichText::new("このツールを削除")
                            .size(12.0)
                            .color(if can_delete {
                                COLOR_DANGER_TEXT
                            } else {
                                COLOR_TEXT_MUTED
                            }),
                    )
                    .fill(if can_delete {
                        COLOR_DANGER_BG
                    } else {
                        COLOR_INSET_BG
                    })
                    .stroke(egui::Stroke::new(
                        1.0,
                        if can_delete {
                            COLOR_DANGER_BORDER
                        } else {
                            COLOR_BORDER
                        },
                    ))
                    .corner_radius(egui::CornerRadius::same(6))
                    .min_size(egui::vec2(0.0, 24.0));
                    let resp = ui
                        .add_enabled(can_delete, del_btn)
                        .on_disabled_hover_text("最後の 1 件のツールは削除できません");
                    if resp.clicked() {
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
            form_field_label(ui, "ツール名");
            let name_resp = ui.add_enabled(
                !is_capturing,
                egui::TextEdit::singleline(&mut self.config.tools[idx].name)
                    .id_salt(("tool_name_edit", idx))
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

            ui.add_space(4.0);

            // 2. ショートカットキー（キー入力設定・R10）
            form_field_label(ui, "ショートカットキー");
            let current_shortcut = self.config.active_tool().shortcut;
            let (pill_text, pill_fill, pill_border, pill_text_color) = if is_capturing {
                let text = match self.capture_preview_modifier.as_deref() {
                    Some(prefix) => format!("{prefix}  （主キーを押してください / Escで中止）"),
                    None => "設定したいキーを押してください…  （Escでキャンセル）".to_string(),
                };
                (text, COLOR_ACCENT_SOFT, COLOR_ACCENT, COLOR_ACCENT_TEXT)
            } else if let Some(sc) = current_shortcut {
                (
                    sc.to_string(),
                    COLOR_INSET_BG,
                    COLOR_BORDER_STRONG,
                    COLOR_TEXT_PRIMARY,
                )
            } else {
                (
                    "未設定".to_string(),
                    COLOR_INSET_BG,
                    COLOR_BORDER,
                    COLOR_TEXT_MUTED,
                )
            };

            egui::Frame::new()
                .fill(pill_fill)
                .stroke(egui::Stroke::new(1.0, pill_border))
                .corner_radius(egui::CornerRadius::same(6))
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
                    if ui.add(secondary_compact_button("キャンセル")).clicked() {
                        self.stop_shortcut_capture();
                    }
                } else {
                    if ui.button("キーを入力して設定").clicked() {
                        if let Some(focused_id) = ui.ctx().memory(|m| m.focused()) {
                            ui.ctx().memory_mut(|m| m.surrender_focus(focused_id));
                        }
                        self.start_shortcut_capture();
                    }
                    if current_shortcut.is_some()
                        && ui.add(secondary_compact_button("クリア")).clicked()
                    {
                        self.try_set_active_shortcut(None);
                    }
                }
            });

            ui.label(
                egui::RichText::new(
                    "対象ソフトが最前面のとき、登録したキーで切り替えられます（A〜Z / 0〜9 / テンキー Num0〜Num9・Num/・Num*・Num-・Num+・Num. / F1〜F12、Ctrl / Alt / Shift の複数組み合わせ対応）。",
                )
                .size(11.5)
                .color(COLOR_TEXT_MUTED),
            );

            subtle_divider(ui);

            // 3. 描画音源（R4）
            form_field_label(ui, "描画音源（WAV / MP3）");
            let (draw_name, draw_full_path) = self.current_draw_sound_label();
            show_file_pill(ui, &draw_name, draw_full_path.as_deref());
            ui.horizontal(|ui| {
                if ui.button("WAV / MP3 を選ぶ…").clicked() {
                    self.pick_custom_draw_wav();
                }
                let has_custom = self.config.active_tool().custom_wav_path.is_some();
                if ui
                    .add_enabled(has_custom, egui::Button::new("標準音源に戻す"))
                    .clicked()
                {
                    self.reset_active_draw_wav();
                }
            });

            subtle_divider(ui);

            // 4. 切替効果音（R11）
            form_field_label(ui, "切替効果音");
            let (switch_name, switch_full_path) = self.current_switch_sound_label();
            show_file_pill(ui, &switch_name, switch_full_path.as_deref());

            let cur_switch = self.config.active_tool().switch_sound.clone();
            let is_default = cur_switch == SwitchSoundSetting::Default;
            let is_custom = matches!(cur_switch, SwitchSoundSetting::Custom(_));
            let is_none = cur_switch == SwitchSoundSetting::None;

            ui.horizontal(|ui| {
                if ui
                    .add(choice_chip_button("標準効果音", is_default))
                    .clicked()
                    && !is_default
                {
                    self.set_active_switch_sound(SwitchSoundSetting::Default);
                }
                if ui
                    .add(choice_chip_button("ファイルを選ぶ…", is_custom))
                    .clicked()
                {
                    self.pick_custom_switch_wav();
                }
                if ui.add(choice_chip_button("なし", is_none)).clicked() && !is_none {
                    self.set_active_switch_sound(SwitchSoundSetting::None);
                }
            });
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
            ui.label(
                egui::RichText::new("描く速さや画面上の横位置に合わせて描画音に変化をつけます。")
                    .size(11.5)
                    .color(COLOR_TEXT_MUTED),
            );

            subtle_divider(ui);

            let mut mod_changed = false;
            let mut should_persist = false;

            let (sv_changed, sv_persist) = modulation_row(
                ui,
                "速度で音量を変化",
                "ゆっくり描くと控えめに、速く描くと大きく鳴ります",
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
                "速く描くほど音程・テンポが滑らかに上がります",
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
                "キャンバスの左右の位置に合わせて音を振ります",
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
                "ツールバーやメニューなど矢印カーソル上での誤再生を防ぎます。",
                &mut ignore_ui,
            );

            if toggled {
                self.config.ignore_ui_cursor = ignore_ui;
                if let Ok(mut guard) = self.shared.lock() {
                    guard.ignore_ui_cursor = ignore_ui;
                }
                self.persist_config();
            }
        });
    }
}

impl Drop for DrawSoundApp {
    fn drop(&mut self) {
        self.stop_flag.store(true, Ordering::Relaxed);
        if let Some(audio) = &self.audio {
            audio.set_playing(false);
        }
        if let Some(handle) = self.monitor_thread.take() {
            let _ = handle.join();
        }
    }
}

impl eframe::App for DrawSoundApp {
    fn ui(&mut self, ui: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let window_focused = ui.ctx().input(|i| i.focused);
        self.poll_shortcut_capture(window_focused);

        let repaint_interval = if self.shortcut_capture.is_some() {
            UI_CAPTURE_REPAINT_INTERVAL
        } else {
            UI_REPAINT_INTERVAL
        };
        ui.ctx().request_repaint_after(repaint_interval);

        if let Some(audio) = &self.audio
            && let Some(err) = audio.take_stream_error()
        {
            self.audio_error_message = Some(err);
        }

        let audio_healthy = self.audio.as_ref().is_some_and(|h| h.is_healthy());
        let mut shortcut_switched_to: Option<usize> = None;

        let (status, paused, test_playing) = self
            .shared
            .lock()
            .map(|mut g| {
                if !audio_healthy && g.test_playing {
                    g.test_playing = false;
                }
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
                self.ui_header(ui, status);
            });

        egui::CentralPanel::default()
            .frame(
                egui::Frame::new()
                    .fill(COLOR_BG)
                    .inner_margin(egui::Margin::symmetric(14, 12)),
            )
            .show(ui, |ui| {
                if self.ui_errors(ui) {
                    ui.add_space(8.0);
                }
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        ui.spacing_mut().item_spacing = egui::vec2(8.0, 10.0);

                        match self.active_tab {
                            ActiveTab::Main => {
                                self.ui_main_tab(ui, status, paused, test_playing, audio_healthy);
                            }
                            ActiveTab::Tools => {
                                self.ui_tools_tab(ui, paused);
                            }
                            ActiveTab::Advanced => {
                                self.ui_advanced_tab(ui);
                            }
                        }
                    });
            });
    }
}

fn section_card(ui: &mut egui::Ui, add_contents: impl FnOnce(&mut egui::Ui)) {
    egui::Frame::new()
        .fill(COLOR_CARD_BG)
        .stroke(egui::Stroke::new(1.0, COLOR_BORDER))
        .corner_radius(egui::CornerRadius::same(10))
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

fn secondary_compact_button(label: &str) -> egui::Button<'_> {
    egui::Button::new(
        egui::RichText::new(label)
            .size(11.5)
            .color(COLOR_TEXT_SECONDARY),
    )
    .fill(COLOR_CONTROL_BG)
    .stroke(egui::Stroke::new(1.0, COLOR_BORDER))
    .corner_radius(egui::CornerRadius::same(6))
    .min_size(egui::vec2(0.0, 22.0))
}

fn choice_chip_button(label: &str, selected: bool) -> egui::Button<'_> {
    let (fill, stroke, text_color) = if selected {
        (
            COLOR_ACCENT_SOFT,
            egui::Stroke::new(1.0, COLOR_ACCENT),
            COLOR_ACCENT_TEXT,
        )
    } else {
        (
            COLOR_CONTROL_BG,
            egui::Stroke::new(1.0, COLOR_BORDER),
            COLOR_TEXT_PRIMARY,
        )
    };
    let mut text = egui::RichText::new(label).size(12.5).color(text_color);
    if selected {
        text = text.strong();
    }
    egui::Button::new(text)
        .fill(fill)
        .stroke(stroke)
        .corner_radius(egui::CornerRadius::same(6))
        .min_size(egui::vec2(0.0, 26.0))
}

fn show_file_pill(ui: &mut egui::Ui, label: &str, full_path: Option<&str>) {
    egui::Frame::new()
        .fill(COLOR_INSET_BG)
        .stroke(egui::Stroke::new(1.0, COLOR_BORDER))
        .corner_radius(egui::CornerRadius::same(6))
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

fn labeled_toggle_row(
    ui: &mut egui::Ui,
    title: &str,
    description: &str,
    enabled: &mut bool,
) -> bool {
    const TOGGLE_WIDTH: f32 = 38.0;
    const GAP: f32 = 12.0;

    let mut changed = false;
    let total_w = ui.available_width();
    let text_w = (total_w - TOGGLE_WIDTH - GAP).max(120.0);

    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = GAP;

        ui.allocate_ui_with_layout(
            egui::vec2(text_w, 0.0),
            egui::Layout::top_down(egui::Align::LEFT),
            |ui| {
                ui.set_width(text_w);
                ui.spacing_mut().item_spacing.y = 2.0;
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(title)
                            .size(13.0)
                            .color(COLOR_TEXT_PRIMARY),
                    )
                    .wrap(),
                );
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(description)
                            .size(11.5)
                            .color(COLOR_TEXT_MUTED),
                    )
                    .wrap(),
                );
            },
        );

        ui.allocate_ui_with_layout(
            egui::vec2(TOGGLE_WIDTH, 0.0),
            egui::Layout::top_down(egui::Align::Center),
            |ui| {
                ui.add_space(4.0);
                if toggle_switch(ui, enabled).changed() {
                    changed = true;
                }
            },
        );
    });

    changed
}

fn modulation_row(
    ui: &mut egui::Ui,
    title: &str,
    description: &str,
    slider_label: &str,
    enabled: &mut bool,
    strength: &mut u8,
) -> (bool, bool) {
    let mut mod_changed = false;
    let mut should_persist = false;

    if labeled_toggle_row(ui, title, description, enabled) {
        mod_changed = true;
        should_persist = true;
    }

    ui.horizontal(|ui| {
        ui.label(
            egui::RichText::new(slider_label)
                .size(12.0)
                .color(if *enabled {
                    COLOR_TEXT_SECONDARY
                } else {
                    COLOR_TEXT_MUTED
                }),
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

    (mod_changed, should_persist)
}

fn toggle_switch(ui: &mut egui::Ui, on: &mut bool) -> egui::Response {
    let desired_size = egui::vec2(38.0, 20.0);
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
        let radius = 0.5 * rect.height();
        let bg_fill = if *on {
            COLOR_ACCENT
        } else if response.hovered() {
            COLOR_CONTROL_HOVER
        } else {
            COLOR_CONTROL_BG
        };
        let border = if *on {
            COLOR_ACCENT
        } else {
            COLOR_BORDER_STRONG
        };

        ui.painter().rect(
            rect,
            radius,
            bg_fill,
            egui::Stroke::new(1.0, border),
            egui::StrokeKind::Inside,
        );
        let circle_x = egui::lerp((rect.left() + radius)..=(rect.right() - radius), how_on);
        let center = egui::pos2(circle_x, rect.center().y);
        let knob_color = if *on {
            COLOR_ACCENT_TEXT
        } else {
            COLOR_TEXT_SECONDARY
        };
        ui.painter().circle_filled(center, radius - 3.0, knob_color);
    }

    response
}

fn show_status_pill(ui: &mut egui::Ui, status: AppStatus) {
    let (text, dot_color, bg_color, border_color) = status_badge(status);
    egui::Frame::new()
        .fill(bg_color)
        .stroke(egui::Stroke::new(1.0, border_color))
        .corner_radius(egui::CornerRadius::same(12))
        .inner_margin(egui::Margin::symmetric(10, 4))
        .show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                let (dot_rect, _) =
                    ui.allocate_exact_size(egui::vec2(8.0, 8.0), egui::Sense::hover());
                ui.painter()
                    .circle_filled(dot_rect.center(), 4.0, dot_color);
                ui.label(
                    egui::RichText::new(text)
                        .strong()
                        .size(12.5)
                        .color(COLOR_TEXT_PRIMARY),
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
    audio: Option<Arc<AudioHandle>>,
    stop_flag: Arc<AtomicBool>,
) -> JoinHandle<()> {
    thread::spawn(move || {
        let start = Instant::now();
        let mut monitor = WindowMonitor::new();
        let mut detector = DrawingDetector::new(DEFAULT_INACTIVITY_GRACE_MS);
        let mut shortcut_watcher = ShortcutWatcher::new();
        let mut last_target: Option<String> = None;

        while !stop_flag.load(Ordering::Relaxed) {
            let (
                target_exe,
                paused,
                ignore_ui_cursor,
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
            detector.set_test_playing(test_playing);
            detector.set_modulation(modulation);

            let audio_available = audio.as_ref().is_some_and(|h| h.is_healthy());
            detector.set_audio_available(audio_available);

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
                if let Some(audio_handle) = &audio {
                    audio_handle.set_clip(Arc::clone(&new_tool.draw_clip));
                    if audio_available && let Some(sfx) = &new_tool.switch_clip {
                        audio_handle.play_one_shot(Arc::clone(sfx));
                    }
                }
                if let Ok(mut guard) = shared.lock()
                    && new_idx < guard.tools.len()
                {
                    guard.active_tool_index = new_idx;
                    guard.active_tool_changed_by_shortcut = true;
                }
            }

            let output = detector.update(snapshot);

            if let Some(audio_handle) = &audio {
                if output.should_play {
                    audio_handle.set_modulation(
                        output.speed_volume_gain,
                        output.playback_rate,
                        output.pan,
                    );
                }
                audio_handle.set_playing(output.should_play);
            }
            if let Ok(mut guard) = shared.lock() {
                guard.status = output.status;
            }

            thread::sleep(MONITOR_POLL_INTERVAL);
        }
    })
}

fn status_badge(status: AppStatus) -> (&'static str, egui::Color32, egui::Color32, egui::Color32) {
    let (dot, bg, border) = match status {
        AppStatus::Playing => (
            egui::Color32::from_rgb(63, 185, 80),
            egui::Color32::from_rgb(24, 46, 33),
            egui::Color32::from_rgb(48, 112, 65),
        ),
        AppStatus::TestPlaying => (
            egui::Color32::from_rgb(165, 118, 240),
            egui::Color32::from_rgb(41, 30, 62),
            egui::Color32::from_rgb(104, 72, 162),
        ),
        AppStatus::Idle => (
            egui::Color32::from_rgb(88, 166, 255),
            egui::Color32::from_rgb(24, 38, 58),
            egui::Color32::from_rgb(52, 92, 148),
        ),
        AppStatus::WaitingForTargetApp => (
            egui::Color32::from_rgb(218, 165, 48),
            egui::Color32::from_rgb(52, 42, 22),
            egui::Color32::from_rgb(126, 98, 36),
        ),
        AppStatus::Paused => (
            egui::Color32::from_rgb(148, 156, 170),
            egui::Color32::from_rgb(38, 41, 49),
            egui::Color32::from_rgb(76, 82, 96),
        ),
        AppStatus::NoTargetSelected => (
            egui::Color32::from_rgb(242, 98, 90),
            egui::Color32::from_rgb(56, 28, 31),
            egui::Color32::from_rgb(146, 58, 62),
        ),
    };
    (status.label(), dot, bg, border)
}

fn show_error_box(ui: &mut egui::Ui, message: &str, dismiss: Option<&mut bool>) {
    const CLOSE_BTN_WIDTH: f32 = 56.0;
    const GAP: f32 = 8.0;

    egui::Frame::new()
        .fill(COLOR_DANGER_BG)
        .stroke(egui::Stroke::new(1.0, COLOR_DANGER_BORDER))
        .corner_radius(egui::CornerRadius::same(8))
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
                    let close_btn = egui::Button::new(
                        egui::RichText::new("閉じる")
                            .size(11.5)
                            .color(COLOR_DANGER_TEXT),
                    )
                    .fill(egui::Color32::from_rgb(78, 36, 43))
                    .stroke(egui::Stroke::new(1.0, COLOR_DANGER_BORDER))
                    .corner_radius(egui::CornerRadius::same(5))
                    .min_size(egui::vec2(CLOSE_BTN_WIDTH, 22.0));
                    if ui.add(close_btn).clicked() {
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

fn apply_dark_theme(ctx: &egui::Context) {
    let mut style = (*ctx.global_style()).clone();

    let mut visuals = egui::Visuals::dark();
    visuals.panel_fill = COLOR_BG;
    visuals.window_fill = COLOR_CARD_BG;
    visuals.window_stroke = egui::Stroke::new(1.0, COLOR_BORDER);
    visuals.window_corner_radius = egui::CornerRadius::same(8);
    visuals.extreme_bg_color = COLOR_INSET_BG;
    visuals.faint_bg_color = COLOR_INSET_BG;
    visuals.override_text_color = Some(COLOR_TEXT_PRIMARY);
    visuals.selection.bg_fill = COLOR_ACCENT;
    visuals.selection.stroke = egui::Stroke::new(1.0, COLOR_ACCENT_TEXT);

    let radius = egui::CornerRadius::same(6);
    visuals.widgets.noninteractive.bg_fill = COLOR_CARD_BG;
    visuals.widgets.noninteractive.weak_bg_fill = COLOR_INSET_BG;
    visuals.widgets.noninteractive.bg_stroke = egui::Stroke::new(1.0, COLOR_BORDER);
    visuals.widgets.noninteractive.fg_stroke = egui::Stroke::new(1.0, COLOR_TEXT_SECONDARY);
    visuals.widgets.noninteractive.corner_radius = radius;

    visuals.widgets.inactive.bg_fill = COLOR_CONTROL_BG;
    visuals.widgets.inactive.weak_bg_fill = COLOR_CONTROL_BG;
    visuals.widgets.inactive.bg_stroke = egui::Stroke::new(1.0, COLOR_BORDER);
    visuals.widgets.inactive.fg_stroke = egui::Stroke::new(1.0, COLOR_TEXT_PRIMARY);
    visuals.widgets.inactive.corner_radius = radius;

    visuals.widgets.hovered.bg_fill = COLOR_CONTROL_HOVER;
    visuals.widgets.hovered.weak_bg_fill = COLOR_CONTROL_HOVER;
    visuals.widgets.hovered.bg_stroke = egui::Stroke::new(1.0, COLOR_BORDER_STRONG);
    visuals.widgets.hovered.fg_stroke = egui::Stroke::new(1.0, COLOR_TEXT_PRIMARY);
    visuals.widgets.hovered.corner_radius = radius;

    visuals.widgets.active.bg_fill = COLOR_CONTROL_ACTIVE;
    visuals.widgets.active.weak_bg_fill = COLOR_CONTROL_ACTIVE;
    visuals.widgets.active.bg_stroke = egui::Stroke::new(1.0, COLOR_ACCENT);
    visuals.widgets.active.fg_stroke = egui::Stroke::new(1.0, COLOR_ACCENT_TEXT);
    visuals.widgets.active.corner_radius = radius;

    visuals.widgets.open.bg_fill = COLOR_CONTROL_HOVER;
    visuals.widgets.open.weak_bg_fill = COLOR_CONTROL_HOVER;
    visuals.widgets.open.bg_stroke = egui::Stroke::new(1.0, COLOR_ACCENT);
    visuals.widgets.open.fg_stroke = egui::Stroke::new(1.0, COLOR_TEXT_PRIMARY);
    visuals.widgets.open.corner_radius = radius;

    style.visuals = visuals;
    style.spacing.item_spacing = egui::vec2(8.0, 8.0);
    style.spacing.button_padding = egui::vec2(10.0, 5.0);
    style.spacing.combo_height = 240.0;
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
    const CANDIDATES: &[&str] = &[
        r"C:\Windows\Fonts\YuGothM.ttc",
        r"C:\Windows\Fonts\YuGothR.ttc",
        r"C:\Windows\Fonts\meiryo.ttc",
        r"C:\Windows\Fonts\msgothic.ttc",
    ];

    for path in CANDIDATES {
        if let Ok(bytes) = fs::read(Path::new(path)) {
            let mut fonts = egui::FontDefinitions::default();
            fonts.font_data.insert(
                "windows_jp".to_owned(),
                Arc::new(egui::FontData::from_owned(bytes)),
            );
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
