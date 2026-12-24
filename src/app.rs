use crate::audio_data::{default_audio_clip, resolve_audio_source};
use crate::audio_output::AudioHandle;
use crate::config::{AppConfig, default_config_path, load_config, save_config};
use crate::detector::{AppStatus, DEFAULT_INACTIVITY_GRACE_MS, DrawingDetector};
use crate::platform::{RunningApp, exe_names_equal};
use crate::win_monitor::{WindowMonitor, list_running_apps};
use eframe::egui;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};
use std::time::{Duration, Instant};

const MONITOR_POLL_INTERVAL: Duration = Duration::from_millis(10);
const UI_REPAINT_INTERVAL: Duration = Duration::from_millis(100);

struct SharedMonitorState {
    target_exe: Option<String>,
    paused: bool,
    ignore_ui_cursor: bool,
    status: AppStatus,
}

pub fn run_gui() -> Result<(), eframe::Error> {
    let native_options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([440.0, 470.0])
            .with_min_inner_size([380.0, 340.0]),
        ..Default::default()
    };

    eframe::run_native(
        "Draw Sound Player",
        native_options,
        Box::new(|cc| {
            install_japanese_font(&cc.egui_ctx);
            Ok(Box::new(DrawSoundApp::new()))
        }),
    )
}

struct DrawSoundApp {
    config_path: Option<PathBuf>,
    config: AppConfig,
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

        let resolved = resolve_audio_source(config.custom_wav_path.as_deref());
        if resolved.fell_back_to_default {
            config.custom_wav_path = None;
            if let Some(err) = resolved.error_message {
                error_messages.push(err);
            }
            if let Some(path) = config_path.as_deref() {
                let _ = save_config(path, &config);
            }
        }

        let (audio, audio_error_message) =
            match AudioHandle::start(resolved.clip, config.volume_gain()) {
                Ok(handle) => (Some(Arc::new(handle)), None),
                Err(err) => (None, Some(err)),
            };

        let initial_status = if config.target_exe.is_some() {
            AppStatus::WaitingForTargetApp
        } else {
            AppStatus::NoTargetSelected
        };

        let shared = Arc::new(Mutex::new(SharedMonitorState {
            target_exe: config.target_exe.clone(),
            paused: false,
            ignore_ui_cursor: config.ignore_ui_cursor,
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
            config_path,
            config,
            running_apps,
            audio,
            shared,
            stop_flag,
            monitor_thread: Some(monitor_thread),
            error_message,
            audio_error_message,
        }
    }

    fn persist_config(&mut self) {
        if let Some(path) = self.config_path.as_deref()
            && let Err(err) = save_config(path, &self.config)
        {
            self.error_message = Some(err);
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

    fn pick_custom_wav(&mut self) {
        let Some(path) = rfd::FileDialog::new()
            .set_title("描画音源（WAV）を選択")
            .add_filter("WAV 音声ファイル", &["wav"])
            .pick_file()
        else {
            return;
        };

        let resolved = resolve_audio_source(Some(&path));
        if let Some(audio) = &self.audio {
            audio.set_clip(resolved.clip);
        }

        if resolved.fell_back_to_default {
            self.config.custom_wav_path = None;
            self.error_message = resolved.error_message;
        } else {
            self.config.custom_wav_path = resolved.active_custom_path;
            self.error_message = None;
        }
        self.persist_config();
    }

    fn reset_to_default_wav(&mut self) {
        if let Some(audio) = &self.audio {
            audio.set_clip(default_audio_clip());
        }
        self.config.custom_wav_path = None;
        self.error_message = None;
        self.persist_config();
    }

    fn set_paused(&mut self, paused: bool) {
        if let Ok(mut guard) = self.shared.lock() {
            guard.paused = paused;
        }
        if paused && let Some(audio) = &self.audio {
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

    fn current_sound_label(&self) -> String {
        match &self.config.custom_wav_path {
            None => "標準音源（仮）".to_string(),
            Some(path) => path
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| path.display().to_string()),
        }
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
        ui.ctx().request_repaint_after(UI_REPAINT_INTERVAL);

        if let Some(audio) = &self.audio
            && let Some(err) = audio.take_stream_error()
        {
            self.audio_error_message = Some(err);
        }

        let (status, paused) = self
            .shared
            .lock()
            .map(|g| (g.status, g.paused))
            .unwrap_or((AppStatus::NoTargetSelected, false));

        egui::CentralPanel::default().show(ui, |ui| {
            egui::ScrollArea::vertical()
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(8.0, 10.0);

                    // 現在の状態表示（R7）
                    egui::Frame::group(ui.style()).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.horizontal(|ui| {
                            ui.label("現在の状態:");
                            let (text, color) = status_badge(status);
                            ui.colored_label(color, egui::RichText::new(text).strong().size(16.0));
                        });
                    });

                    // エラーメッセージ表示（R4, R7）
                    if let Some(err) = self.audio_error_message.clone() {
                        show_error_box(ui, &err, None);
                    }
                    if let Some(err) = self.error_message.clone() {
                        let mut dismiss = false;
                        show_error_box(ui, &err, Some(&mut dismiss));
                        if dismiss {
                            self.error_message = None;
                        }
                    }

                    // 対象ペイントソフト選択（R3）
                    egui::Frame::group(ui.style()).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.label(egui::RichText::new("対象のペイントソフト").strong());

                        let selected_label = self.current_target_label(status);
                        let mut newly_selected: Option<(Option<String>, Option<String>)> = None;

                        egui::ComboBox::from_id_salt("target_app_combo")
                            .width(ui.available_width() - 8.0)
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

                        if let Some((exe, name)) = newly_selected {
                            self.select_target(exe, name);
                        }

                        ui.horizontal(|ui| {
                            if ui.button("アプリ一覧を更新").clicked() {
                                self.running_apps = list_running_apps();
                            }
                            if self.config.target_exe.is_some() && ui.button("選択を解除").clicked()
                            {
                                self.select_target(None, None);
                            }
                        });
                    });

                    // 描画音源（R4）
                    egui::Frame::group(ui.style()).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.label(egui::RichText::new("描画音源（WAV）").strong());
                        ui.label(format!("現在: {}", self.current_sound_label()));

                        ui.horizontal(|ui| {
                            if ui.button("WAVファイルを選ぶ…").clicked() {
                                self.pick_custom_wav();
                            }
                            let has_custom = self.config.custom_wav_path.is_some();
                            if ui
                                .add_enabled(has_custom, egui::Button::new("標準音源に戻す"))
                                .clicked()
                            {
                                self.reset_to_default_wav();
                            }
                        });
                    });

                    // 音量・一時停止（R6）
                    egui::Frame::group(ui.style()).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        ui.label(egui::RichText::new("再生コントロール").strong());

                        let mut vol = self.config.volume_percent;
                        let slider_resp = ui.add(
                            egui::Slider::new(&mut vol, 0..=100)
                                .text("音量")
                                .suffix("%"),
                        );
                        if slider_resp.changed() {
                            self.config.volume_percent = vol;
                            if let Some(audio) = &self.audio {
                                audio.set_volume(self.config.volume_gain());
                            }
                        }
                        if slider_resp.drag_stopped()
                            || (slider_resp.changed() && !slider_resp.dragged())
                        {
                            self.persist_config();
                        }

                        let toggle_label = if paused {
                            "再開する（ミュート解除）"
                        } else {
                            "一時停止する（ミュート）"
                        };
                        if ui.button(toggle_label).clicked() {
                            self.set_paused(!paused);
                        }

                        let mut ignore_ui = self.config.ignore_ui_cursor;
                        if ui
                            .checkbox(&mut ignore_ui, "UIカーソル上では鳴らさない")
                            .on_hover_text(
                                "ツールバーやメニューなど矢印カーソル上での誤再生を防ぎます",
                            )
                            .changed()
                        {
                            self.config.ignore_ui_cursor = ignore_ui;
                            if let Ok(mut guard) = self.shared.lock() {
                                guard.ignore_ui_cursor = ignore_ui;
                            }
                            self.persist_config();
                        }
                    });
                });
        });
    }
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
        let mut last_target: Option<String> = None;

        while !stop_flag.load(Ordering::Relaxed) {
            let (target_exe, paused, ignore_ui_cursor) = shared
                .lock()
                .map(|g| (g.target_exe.clone(), g.paused, g.ignore_ui_cursor))
                .unwrap_or((None, false, true));

            if target_exe != last_target {
                detector.set_target_selected(target_exe.is_some());
                last_target = target_exe.clone();
            }
            detector.set_paused(paused);
            detector.set_ignore_ui_cursor(ignore_ui_cursor);
            let audio_available = audio.as_ref().is_some_and(|h| h.is_healthy());
            detector.set_audio_available(audio_available);

            let now_ms = start.elapsed().as_millis() as u64;
            let snapshot = monitor.poll(target_exe.as_deref(), now_ms);
            let output = detector.update(snapshot);

            if let Some(audio_handle) = &audio {
                audio_handle.set_playing(output.should_play);
            }
            if let Ok(mut guard) = shared.lock() {
                guard.status = output.status;
            }

            thread::sleep(MONITOR_POLL_INTERVAL);
        }
    })
}

fn status_badge(status: AppStatus) -> (&'static str, egui::Color32) {
    let color = match status {
        AppStatus::Playing => egui::Color32::from_rgb(46, 160, 67),
        AppStatus::Idle => egui::Color32::from_rgb(70, 140, 220),
        AppStatus::WaitingForTargetApp => egui::Color32::from_rgb(210, 153, 34),
        AppStatus::Paused => egui::Color32::from_rgb(160, 160, 160),
        AppStatus::NoTargetSelected => egui::Color32::from_rgb(218, 95, 75),
    };
    (status.label(), color)
}

fn show_error_box(ui: &mut egui::Ui, message: &str, dismiss: Option<&mut bool>) {
    let frame = egui::Frame::group(ui.style())
        .fill(egui::Color32::from_rgb(70, 25, 25))
        .stroke(egui::Stroke::new(1.0, egui::Color32::from_rgb(200, 80, 80)));
    frame.show(ui, |ui| {
        ui.set_width(ui.available_width());
        ui.horizontal_wrapped(|ui| {
            ui.colored_label(egui::Color32::from_rgb(255, 210, 210), message);
        });
        if let Some(flag) = dismiss
            && ui.small_button("閉じる").clicked()
        {
            *flag = true;
        }
    });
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
