pub const DEFAULT_INACTIVITY_GRACE_MS: u64 = 100;
pub const DEFAULT_MIN_START_DISTANCE_PX: i32 = 8;

const MIN_SPEED_PX_PER_SEC: f32 = 80.0;
const MAX_SPEED_PX_PER_SEC: f32 = 1400.0;
const SPEED_SMOOTH_ALPHA: f32 = 0.3;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppStatus {
    NoTargetSelected,
    Paused,
    WaitingForTargetApp,
    Idle,
    Playing,
    TestPlaying,
}

impl AppStatus {
    pub fn label(self) -> &'static str {
        match self {
            Self::NoTargetSelected => "対象未選択",
            Self::Paused => "一時停止中",
            Self::WaitingForTargetApp => "対象ソフト待機中",
            Self::Idle => "待機中",
            Self::Playing => "再生中",
            Self::TestPlaying => "テスト再生中",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ModulationSettings {
    pub speed_volume_enabled: bool,
    pub speed_volume_strength: f32,
    pub speed_pitch_enabled: bool,
    pub speed_pitch_strength: f32,
    pub pan_enabled: bool,
    pub pan_strength: f32,
}

impl Default for ModulationSettings {
    fn default() -> Self {
        Self {
            speed_volume_enabled: true,
            speed_volume_strength: 0.5,
            speed_pitch_enabled: true,
            speed_pitch_strength: 0.5,
            pan_enabled: true,
            pan_strength: 0.6,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InputSnapshot {
    pub now_ms: u64,
    pub target_running: bool,
    pub target_is_foreground: bool,
    pub left_button_down: bool,
    pub cursor_pos: (i32, i32),
    pub in_client_area: bool,
    pub client_rect_x_range: Option<(i32, i32)>,
    pub in_window_move_or_menu: bool,
    pub is_ui_cursor: bool,
    /// Space / Alt / Ctrl のいずれかが押されている。
    pub suppress_key_down: bool,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DetectorOutput {
    pub status: AppStatus,
    pub should_play: bool,
    pub speed_volume_gain: f32,
    pub playback_rate: f32,
    pub pan: f32,
}

impl DetectorOutput {
    fn silent(status: AppStatus) -> Self {
        Self {
            status,
            should_play: false,
            speed_volume_gain: 1.0,
            playback_rate: 1.0,
            pan: 0.0,
        }
    }
}

#[derive(Debug, Clone)]
pub struct DrawingDetector {
    inactivity_grace_ms: u64,
    min_start_distance_px: i32,
    target_selected: bool,
    paused: bool,
    audio_available: bool,
    ignore_ui_cursor: bool,
    suppress_with_keys: bool,
    test_playing: bool,
    modulation: ModulationSettings,
    was_button_down: bool,
    stroke_origin_valid: bool,
    stroke_activated: bool,
    press_origin: Option<(i32, i32)>,
    last_cursor_pos: Option<(i32, i32)>,
    last_sample_ms: Option<u64>,
    last_move_ms: Option<u64>,
    smoothed_speed: Option<f32>,
}

impl DrawingDetector {
    pub fn new(inactivity_grace_ms: u64) -> Self {
        Self {
            inactivity_grace_ms,
            min_start_distance_px: DEFAULT_MIN_START_DISTANCE_PX,
            target_selected: false,
            paused: false,
            audio_available: true,
            ignore_ui_cursor: true,
            suppress_with_keys: true,
            test_playing: false,
            modulation: ModulationSettings::default(),
            was_button_down: false,
            stroke_origin_valid: false,
            stroke_activated: false,
            press_origin: None,
            last_cursor_pos: None,
            last_sample_ms: None,
            last_move_ms: None,
            smoothed_speed: None,
        }
    }

    pub fn set_target_selected(&mut self, selected: bool) {
        self.target_selected = selected;
        self.reset_stroke();
    }

    pub fn set_paused(&mut self, paused: bool) {
        if self.paused != paused {
            self.paused = paused;
            self.reset_stroke();
        }
    }

    pub fn set_audio_available(&mut self, available: bool) {
        if self.audio_available != available {
            self.audio_available = available;
            self.reset_stroke();
        }
    }

    pub fn set_ignore_ui_cursor(&mut self, ignore: bool) {
        if self.ignore_ui_cursor != ignore {
            self.ignore_ui_cursor = ignore;
            self.reset_stroke();
        }
    }

    pub fn set_suppress_with_keys(&mut self, suppress: bool) {
        if self.suppress_with_keys != suppress {
            self.suppress_with_keys = suppress;
            self.reset_stroke();
        }
    }

    pub fn set_test_playing(&mut self, enabled: bool) {
        if self.test_playing != enabled {
            self.test_playing = enabled;
            self.reset_stroke();
        }
    }

    pub fn set_modulation(&mut self, settings: ModulationSettings) {
        self.modulation = ModulationSettings {
            speed_volume_enabled: settings.speed_volume_enabled,
            speed_volume_strength: settings.speed_volume_strength.clamp(0.0, 1.0),
            speed_pitch_enabled: settings.speed_pitch_enabled,
            speed_pitch_strength: settings.speed_pitch_strength.clamp(0.0, 1.0),
            pan_enabled: settings.pan_enabled,
            pan_strength: settings.pan_strength.clamp(0.0, 1.0),
        };
    }

    pub fn is_paused(&self) -> bool {
        self.paused
    }

    pub fn update(&mut self, snapshot: InputSnapshot) -> DetectorOutput {
        // R12: テスト再生中は一時停止・対象未選択・未起動にかかわらず再生する（音声出力不可時は待機を維持）
        if self.test_playing {
            self.reset_stroke();
            if !self.audio_available {
                return DetectorOutput::silent(AppStatus::Idle);
            }
            return DetectorOutput {
                status: AppStatus::TestPlaying,
                should_play: true,
                speed_volume_gain: 1.0,
                playback_rate: 1.0,
                pan: 0.0,
            };
        }

        if self.paused {
            self.reset_stroke();
            return DetectorOutput::silent(AppStatus::Paused);
        }

        if !self.target_selected {
            self.reset_stroke();
            return DetectorOutput::silent(AppStatus::NoTargetSelected);
        }

        if !snapshot.target_running {
            self.reset_stroke();
            return DetectorOutput::silent(AppStatus::WaitingForTargetApp);
        }

        if !self.audio_available {
            self.reset_stroke();
            return DetectorOutput::silent(AppStatus::Idle);
        }

        if !snapshot.target_is_foreground || !snapshot.left_button_down {
            self.reset_stroke();
            return DetectorOutput::silent(AppStatus::Idle);
        }

        let can_draw_here = snapshot.in_client_area
            && !snapshot.in_window_move_or_menu
            && (!self.ignore_ui_cursor || !snapshot.is_ui_cursor)
            && (!self.suppress_with_keys || !snapshot.suppress_key_down);

        if !self.was_button_down {
            self.was_button_down = true;
            self.stroke_origin_valid = can_draw_here;
            self.stroke_activated = false;
            self.press_origin = Some(snapshot.cursor_pos);
            self.last_cursor_pos = Some(snapshot.cursor_pos);
            self.last_sample_ms = Some(snapshot.now_ms);
            self.last_move_ms = None;
            self.smoothed_speed = None;
            return DetectorOutput::silent(AppStatus::Idle);
        }

        if !self.stroke_origin_valid {
            self.last_cursor_pos = Some(snapshot.cursor_pos);
            self.last_sample_ms = Some(snapshot.now_ms);
            return DetectorOutput::silent(AppStatus::Idle);
        }

        if !can_draw_here {
            self.last_move_ms = None;
            self.last_cursor_pos = Some(snapshot.cursor_pos);
            self.last_sample_ms = Some(snapshot.now_ms);
            return DetectorOutput::silent(AppStatus::Idle);
        }

        // 瞬間速度を更新
        if let (Some(prev_pos), Some(prev_ms)) = (self.last_cursor_pos, self.last_sample_ms) {
            let dt_ms = snapshot.now_ms.saturating_sub(prev_ms);
            if dt_ms > 0 {
                let dist = (distance_squared(prev_pos, snapshot.cursor_pos) as f64).sqrt() as f32;
                let inst_speed = dist / (dt_ms as f32 / 1000.0);
                self.smoothed_speed = Some(match self.smoothed_speed {
                    Some(prev) => {
                        prev * (1.0 - SPEED_SMOOTH_ALPHA) + inst_speed * SPEED_SMOOTH_ALPHA
                    }
                    None => inst_speed,
                });
            }
        }

        if !self.stroke_activated {
            if let Some(origin) = self.press_origin
                && distance_squared(origin, snapshot.cursor_pos)
                    >= i64::from(self.min_start_distance_px).pow(2)
            {
                self.stroke_activated = true;
                self.last_move_ms = Some(snapshot.now_ms);
            }
        } else if self.last_cursor_pos != Some(snapshot.cursor_pos) {
            self.last_move_ms = Some(snapshot.now_ms);
        }
        self.last_cursor_pos = Some(snapshot.cursor_pos);
        self.last_sample_ms = Some(snapshot.now_ms);

        let is_moving = self.stroke_activated
            && self
                .last_move_ms
                .is_some_and(|t| snapshot.now_ms.saturating_sub(t) <= self.inactivity_grace_ms);

        if is_moving {
            let speed = self.smoothed_speed.unwrap_or(0.0);
            let norm = ((speed - MIN_SPEED_PX_PER_SEC)
                / (MAX_SPEED_PX_PER_SEC - MIN_SPEED_PX_PER_SEC))
                .clamp(0.0, 1.0);

            let speed_volume_gain = if self.modulation.speed_volume_enabled
                && self.modulation.speed_volume_strength > 0.0
            {
                let min_gain = 1.0 - 0.75 * self.modulation.speed_volume_strength;
                let max_gain = 1.0 + 1.50 * self.modulation.speed_volume_strength;
                min_gain + (max_gain - min_gain) * norm
            } else {
                1.0
            };

            let playback_rate = if self.modulation.speed_pitch_enabled
                && self.modulation.speed_pitch_strength > 0.0
            {
                let min_rate = 1.0 - 0.45 * self.modulation.speed_pitch_strength;
                let max_rate = 1.0 + 1.20 * self.modulation.speed_pitch_strength;
                min_rate + (max_rate - min_rate) * norm
            } else {
                1.0
            };

            let pan = if self.modulation.pan_enabled && self.modulation.pan_strength > 0.0 {
                if let Some((left, right)) = snapshot.client_rect_x_range
                    && right > left
                {
                    let t = ((snapshot.cursor_pos.0 - left) as f32 / (right - left) as f32)
                        .clamp(0.0, 1.0);
                    (t * 2.0 - 1.0) * self.modulation.pan_strength
                } else {
                    0.0
                }
            } else {
                0.0
            };

            DetectorOutput {
                status: AppStatus::Playing,
                should_play: true,
                speed_volume_gain,
                playback_rate,
                pan,
            }
        } else {
            DetectorOutput::silent(AppStatus::Idle)
        }
    }

    fn reset_stroke(&mut self) {
        self.was_button_down = false;
        self.stroke_origin_valid = false;
        self.stroke_activated = false;
        self.press_origin = None;
        self.last_cursor_pos = None;
        self.last_sample_ms = None;
        self.last_move_ms = None;
        self.smoothed_speed = None;
    }
}

fn distance_squared(a: (i32, i32), b: (i32, i32)) -> i64 {
    let dx = i64::from(b.0) - i64::from(a.0);
    let dy = i64::from(b.1) - i64::from(a.1);
    dx * dx + dy * dy
}

#[cfg(test)]
mod tests {
    use super::*;

    fn snap(
        now_ms: u64,
        running: bool,
        foreground: bool,
        down: bool,
        pos: (i32, i32),
    ) -> InputSnapshot {
        InputSnapshot {
            now_ms,
            target_running: running,
            target_is_foreground: foreground,
            left_button_down: down,
            cursor_pos: pos,
            in_client_area: true,
            client_rect_x_range: Some((0, 1000)),
            in_window_move_or_menu: false,
            is_ui_cursor: false,
            suppress_key_down: false,
        }
    }

    #[test]
    fn no_target_selected_never_plays() {
        let mut d = DrawingDetector::new(DEFAULT_INACTIVITY_GRACE_MS);
        let out = d.update(snap(0, true, true, true, (10, 10)));
        assert_eq!(out.status, AppStatus::NoTargetSelected);
        assert!(!out.should_play);
    }

    #[test]
    fn waits_for_target_app_and_resumes_automatically_after_restart() {
        let mut d = DrawingDetector::new(DEFAULT_INACTIVITY_GRACE_MS);
        d.set_target_selected(true);

        // 未起動
        let out = d.update(snap(0, false, false, false, (0, 0)));
        assert_eq!(out.status, AppStatus::WaitingForTargetApp);
        assert!(!out.should_play);

        // 起動して最前面になり描画開始（8px 以上移動）
        d.update(snap(10, true, true, true, (10, 10)));
        let out = d.update(snap(20, true, true, true, (20, 10)));
        assert_eq!(out.status, AppStatus::Playing);
        assert!(out.should_play);

        // 途中で閉じられたら対象ソフト待機中へ戻る
        let out = d.update(snap(30, false, false, false, (20, 10)));
        assert_eq!(out.status, AppStatus::WaitingForTargetApp);
        assert!(!out.should_play);

        // 再起動して最前面で描けば自動復帰
        d.update(snap(40, true, true, true, (20, 20)));
        let out = d.update(snap(50, true, true, true, (30, 20)));
        assert_eq!(out.status, AppStatus::Playing);
        assert!(out.should_play);
    }

    #[test]
    fn hovering_or_stationary_press_does_not_play() {
        let mut d = DrawingDetector::new(DEFAULT_INACTIVITY_GRACE_MS);
        d.set_target_selected(true);

        // ペンを浮かせて移動
        let out1 = d.update(snap(0, true, true, false, (0, 0)));
        let out2 = d.update(snap(16, true, true, false, (50, 50)));
        assert_eq!(out1.status, AppStatus::Idle);
        assert_eq!(out2.status, AppStatus::Idle);
        assert!(!out2.should_play);

        // 左クリック押しっぱなしで静止
        let out3 = d.update(snap(32, true, true, true, (50, 50)));
        let out4 = d.update(snap(48, true, true, true, (50, 50)));
        assert_eq!(out3.status, AppStatus::Idle);
        assert_eq!(out4.status, AppStatus::Idle);
        assert!(!out4.should_play);
    }

    #[test]
    fn small_click_jitter_under_threshold_does_not_start_playback() {
        let mut d = DrawingDetector::new(DEFAULT_INACTIVITY_GRACE_MS);
        d.set_target_selected(true);

        d.update(snap(0, true, true, true, (100, 100)));
        // 7px の微小移動では鳴らない
        let jitter = d.update(snap(10, true, true, true, (107, 100)));
        assert_eq!(jitter.status, AppStatus::Idle);
        assert!(!jitter.should_play);

        // 8px 到達で鳴り始める
        let draw = d.update(snap(20, true, true, true, (108, 100)));
        assert_eq!(draw.status, AppStatus::Playing);
        assert!(draw.should_play);

        // 描画開始後は 1px の細かい動きでも再生継続
        let fine = d.update(snap(100, true, true, true, (109, 100)));
        assert_eq!(fine.status, AppStatus::Playing);
        assert!(fine.should_play);
    }

    #[test]
    fn title_bar_drag_and_window_move_never_play() {
        let mut d = DrawingDetector::new(DEFAULT_INACTIVITY_GRACE_MS);
        d.set_target_selected(true);

        // タイトルバー（クライアント領域外）で押し始める
        let mut start = snap(0, true, true, true, (100, 10));
        start.in_client_area = false;
        d.update(start);

        // そのまま大きく動かし、途中でクライアント領域に入っても鳴らない
        let mut drag_outside = snap(10, true, true, true, (200, 10));
        drag_outside.in_client_area = false;
        assert!(!d.update(drag_outside).should_play);

        let drag_into_client = snap(20, true, true, true, (250, 150));
        assert!(!d.update(drag_into_client).should_play);

        // ウィンドウ移動／リサイズ状態が立っている間も鳴らない
        d.update(snap(30, true, true, false, (250, 150)));
        let mut moving_window = snap(40, true, true, true, (250, 150));
        moving_window.in_window_move_or_menu = true;
        d.update(moving_window);
        let mut moving_window2 = snap(50, true, true, true, (300, 200));
        moving_window2.in_window_move_or_menu = true;
        assert!(!d.update(moving_window2).should_play);
    }

    #[test]
    fn leaving_client_area_or_entering_menu_mid_stroke_stops_immediately() {
        let mut d = DrawingDetector::new(DEFAULT_INACTIVITY_GRACE_MS);
        d.set_target_selected(true);

        // キャンバス内で描画再生を開始
        d.update(snap(0, true, true, true, (100, 100)));
        assert!(d.update(snap(10, true, true, true, (120, 100))).should_play);

        // 再生中にクライアント領域外へ出たら即停止
        let mut outside = snap(20, true, true, true, (140, 5));
        outside.in_client_area = false;
        let out = d.update(outside);
        assert_eq!(out.status, AppStatus::Idle);
        assert!(!out.should_play);

        // 再度キャンバス内で描画再生を開始し、途中でメニュー操作状態に入ったら即停止
        d.update(snap(30, true, true, false, (140, 5)));
        d.update(snap(40, true, true, true, (100, 100)));
        assert!(d.update(snap(50, true, true, true, (120, 100))).should_play);

        let mut menu_active = snap(60, true, true, true, (130, 100));
        menu_active.in_window_move_or_menu = true;
        let out = d.update(menu_active);
        assert_eq!(out.status, AppStatus::Idle);
        assert!(!out.should_play);
    }

    #[test]
    fn ui_cursor_filter_blocks_panel_drag_and_can_be_toggled_off() {
        let mut d = DrawingDetector::new(DEFAULT_INACTIVITY_GRACE_MS);
        d.set_target_selected(true);

        // UI カーソル（矢印）上で押し始めてドラッグ -> 鳴らない
        let mut ui_start = snap(0, true, true, true, (50, 50));
        ui_start.is_ui_cursor = true;
        d.update(ui_start);

        let mut ui_drag = snap(10, true, true, true, (120, 50));
        ui_drag.is_ui_cursor = true;
        assert!(!d.update(ui_drag).should_play);

        // スライダーを引っ張ってキャンバスにはみ出しても鳴らない
        let overflow_to_canvas = snap(20, true, true, true, (200, 50));
        assert!(!d.update(overflow_to_canvas).should_play);

        // 一度離してキャンバス上で描き始め、途中で UI カーソルに出ると即停止
        d.update(snap(30, true, true, false, (200, 50)));
        d.update(snap(40, true, true, true, (200, 50)));
        assert!(d.update(snap(50, true, true, true, (220, 50))).should_play);

        let mut left_canvas = snap(60, true, true, true, (240, 50));
        left_canvas.is_ui_cursor = true;
        assert!(!d.update(left_canvas).should_play);

        // フィルターを OFF にすると UI カーソルでもクライアント領域内なら鳴る
        d.update(snap(70, true, true, false, (240, 50)));
        d.set_ignore_ui_cursor(false);

        let mut arrow_start = snap(80, true, true, true, (50, 50));
        arrow_start.is_ui_cursor = true;
        d.update(arrow_start);

        let mut arrow_drag = snap(90, true, true, true, (80, 50));
        arrow_drag.is_ui_cursor = true;
        assert!(d.update(arrow_drag).should_play);
    }

    #[test]
    fn stops_after_inactivity_grace_boundary() {
        let mut d = DrawingDetector::new(100);
        d.set_target_selected(true);

        d.update(snap(0, true, true, true, (0, 0)));
        let moved = d.update(snap(10, true, true, true, (10, 0)));
        assert_eq!(moved.status, AppStatus::Playing);
        assert!(moved.should_play);

        // ちょうど 100ms 経過 -> 猶予内なので再生継続
        let at_boundary = d.update(snap(110, true, true, true, (10, 0)));
        assert_eq!(at_boundary.status, AppStatus::Playing);
        assert!(at_boundary.should_play);

        // 101ms 経過 -> 停止
        let after_boundary = d.update(snap(111, true, true, true, (10, 0)));
        assert_eq!(after_boundary.status, AppStatus::Idle);
        assert!(!after_boundary.should_play);
    }

    #[test]
    fn releasing_button_or_losing_foreground_stops_immediately() {
        let mut d = DrawingDetector::new(100);
        d.set_target_selected(true);

        d.update(snap(0, true, true, true, (0, 0)));
        assert!(d.update(snap(10, true, true, true, (10, 0))).should_play);

        // 左ボタンを離すと即停止
        let released = d.update(snap(20, true, true, false, (10, 0)));
        assert_eq!(released.status, AppStatus::Idle);
        assert!(!released.should_play);

        // 再び描いてから最前面を外れると即停止
        d.update(snap(30, true, true, true, (10, 0)));
        assert!(d.update(snap(40, true, true, true, (20, 0))).should_play);
        let unfocused = d.update(snap(50, true, false, true, (30, 0)));
        assert_eq!(unfocused.status, AppStatus::Idle);
        assert!(!unfocused.should_play);
    }

    #[test]
    fn pause_stops_playback_and_resume_requires_new_movement() {
        let mut d = DrawingDetector::new(100);
        d.set_target_selected(true);

        d.update(snap(0, true, true, true, (0, 0)));
        assert!(d.update(snap(10, true, true, true, (10, 0))).should_play);

        d.set_paused(true);
        let paused = d.update(snap(20, true, true, true, (20, 0)));
        assert_eq!(paused.status, AppStatus::Paused);
        assert!(!paused.should_play);

        // 再開直後は静止していれば鳴らない
        d.set_paused(false);
        let resumed_still = d.update(snap(30, true, true, true, (20, 0)));
        assert_eq!(resumed_still.status, AppStatus::Idle);
        assert!(!resumed_still.should_play);

        // 再び動いたら鳴る
        let resumed_move = d.update(snap(40, true, true, true, (30, 0)));
        assert_eq!(resumed_move.status, AppStatus::Playing);
        assert!(resumed_move.should_play);
    }

    #[test]
    fn unavailable_audio_stays_idle_and_never_reports_playing() {
        let mut d = DrawingDetector::new(100);
        d.set_target_selected(true);
        d.set_audio_available(false);

        d.update(snap(0, true, true, true, (0, 0)));
        let moving = d.update(snap(10, true, true, true, (15, 10)));
        assert_eq!(moving.status, AppStatus::Idle);
        assert!(!moving.should_play);

        // 対象未起動や一時停止はそのまま表示する
        let waiting = d.update(snap(20, false, false, false, (15, 10)));
        assert_eq!(waiting.status, AppStatus::WaitingForTargetApp);
        assert!(!waiting.should_play);

        d.set_paused(true);
        let paused = d.update(snap(30, true, true, true, (20, 20)));
        assert_eq!(paused.status, AppStatus::Paused);
        assert!(!paused.should_play);
    }

    #[test]
    fn speed_modulation_scales_volume_and_rate_and_respects_disable() {
        let mut d = DrawingDetector::new(100);
        d.set_target_selected(true);
        d.set_modulation(ModulationSettings {
            speed_volume_enabled: true,
            speed_volume_strength: 1.0,
            speed_pitch_enabled: true,
            speed_pitch_strength: 1.0,
            pan_enabled: false,
            pan_strength: 0.0,
        });

        // ゆっくり描く（100ms で 8px = 80 px/s -> 下限 0.25 倍 / 0.55 倍）
        d.update(snap(0, true, true, true, (100, 100)));
        let slow = d.update(snap(100, true, true, true, (108, 100)));
        assert!(slow.should_play);

        // 速く描く（10ms で 30px = 3000 px/s -> 上限 2.5 倍 / 2.2 倍）
        d.update(snap(120, true, true, false, (108, 100)));
        d.update(snap(130, true, true, true, (100, 100)));
        let fast = d.update(snap(140, true, true, true, (130, 100)));
        assert!(fast.should_play);

        assert!((slow.speed_volume_gain - 0.25).abs() < 1e-4);
        assert!((slow.playback_rate - 0.55).abs() < 1e-4);
        assert!((fast.speed_volume_gain - 2.5).abs() < 1e-4);
        assert!((fast.playback_rate - 2.2).abs() < 1e-4);

        // OFF にすると常に 1.0 になる
        d.set_modulation(ModulationSettings {
            speed_volume_enabled: false,
            speed_volume_strength: 1.0,
            speed_pitch_enabled: false,
            speed_pitch_strength: 1.0,
            pan_enabled: false,
            pan_strength: 0.0,
        });
        let flat = d.update(snap(150, true, true, true, (160, 100)));
        assert!((flat.speed_volume_gain - 1.0).abs() < 1e-4);
        assert!((flat.playback_rate - 1.0).abs() < 1e-4);
    }

    #[test]
    fn horizontal_cursor_position_controls_stereo_pan_with_strength() {
        let mut d = DrawingDetector::new(100);
        d.set_target_selected(true);
        d.set_modulation(ModulationSettings {
            speed_volume_enabled: false,
            speed_volume_strength: 0.0,
            speed_pitch_enabled: false,
            speed_pitch_strength: 0.0,
            pan_enabled: true,
            pan_strength: 0.6,
        });

        // 左端 (x = 0 / 1000) -> -0.6
        d.update(snap(0, true, true, true, (20, 100)));
        let left = d.update(snap(10, true, true, true, (0, 100)));
        assert!((left.pan - (-0.6)).abs() < 1e-4);

        // 中央 (x = 500 / 1000) -> 0.0
        let center = d.update(snap(20, true, true, true, (500, 100)));
        assert!(center.pan.abs() < 1e-4);

        // 右端 (x = 1000 / 1000) -> +0.6
        let right = d.update(snap(30, true, true, true, (1000, 100)));
        assert!((right.pan - 0.6).abs() < 1e-4);

        // OFF 時は常に 0.0
        d.set_modulation(ModulationSettings {
            pan_enabled: false,
            pan_strength: 1.0,
            ..ModulationSettings::default()
        });
        let centered = d.update(snap(40, true, true, true, (950, 100)));
        assert!(centered.pan.abs() < 1e-4);
    }

    #[test]
    fn test_playback_works_without_target_or_while_paused_but_respects_audio_error() {
        let mut d = DrawingDetector::new(100);
        d.set_paused(true);
        d.set_test_playing(true);

        // 対象未選択・未起動・一時停止中でもテスト再生中になり、中央・等速・標準音量
        let out = d.update(snap(0, false, false, false, (50, 50)));
        assert_eq!(out.status, AppStatus::TestPlaying);
        assert!(out.should_play);
        assert!((out.speed_volume_gain - 1.0).abs() < 1e-4);
        assert!((out.playback_rate - 1.0).abs() < 1e-4);
        assert!(out.pan.abs() < 1e-4);

        // 音声出力が利用不可のときはテスト再生中にならず待機を維持（R12）
        d.set_audio_available(false);
        let err_out = d.update(snap(10, false, false, false, (50, 50)));
        assert_eq!(err_out.status, AppStatus::Idle);
        assert!(!err_out.should_play);

        // テスト再生を止めると通常の一時停止状態へ戻る
        d.set_audio_available(true);
        d.set_test_playing(false);
        let back = d.update(snap(20, false, false, false, (50, 50)));
        assert_eq!(back.status, AppStatus::Paused);
        assert!(!back.should_play);
    }

    fn with_key(snapshot: InputSnapshot) -> InputSnapshot {
        InputSnapshot {
            suppress_key_down: true,
            ..snapshot
        }
    }

    #[test]
    fn drag_started_with_suppress_key_never_plays_until_pen_is_lifted() {
        let mut d = DrawingDetector::new(DEFAULT_INACTIVITY_GRACE_MS);
        d.set_target_selected(true);

        // Space を押しながらのドラッグ（画面移動）
        d.update(with_key(snap(0, true, true, true, (0, 0))));
        assert!(
            !d.update(with_key(snap(10, true, true, true, (50, 0))))
                .should_play
        );
        // ペンより先に Space を離しても、同じドラッグの間は鳴らない
        assert!(!d.update(snap(20, true, true, true, (100, 0))).should_play);

        // 離して描き直せば鳴る
        d.update(snap(30, true, true, false, (100, 0)));
        d.update(snap(40, true, true, true, (100, 0)));
        assert!(d.update(snap(50, true, true, true, (120, 0))).should_play);
    }

    #[test]
    fn suppress_key_pressed_mid_stroke_stops_and_movement_after_release_resumes() {
        let mut d = DrawingDetector::new(DEFAULT_INACTIVITY_GRACE_MS);
        d.set_target_selected(true);

        d.update(snap(0, true, true, true, (0, 0)));
        assert!(d.update(snap(10, true, true, true, (20, 0))).should_play);

        let held = d.update(with_key(snap(20, true, true, true, (40, 0))));
        assert_eq!(held.status, AppStatus::Idle);
        assert!(!held.should_play);

        // 離しただけでは鳴らず、動かすと鳴る
        assert!(!d.update(snap(30, true, true, true, (40, 0))).should_play);
        assert!(d.update(snap(40, true, true, true, (60, 0))).should_play);
    }

    #[test]
    fn suppress_key_is_ignored_when_setting_is_off() {
        let mut d = DrawingDetector::new(DEFAULT_INACTIVITY_GRACE_MS);
        d.set_target_selected(true);
        d.set_suppress_with_keys(false);

        d.update(with_key(snap(0, true, true, true, (0, 0))));
        assert!(
            d.update(with_key(snap(10, true, true, true, (20, 0))))
                .should_play
        );
    }
}
