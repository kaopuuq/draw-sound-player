pub const DEFAULT_INACTIVITY_GRACE_MS: u64 = 100;
pub const DEFAULT_MIN_START_DISTANCE_PX: i32 = 8;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AppStatus {
    NoTargetSelected,
    Paused,
    WaitingForTargetApp,
    Idle,
    Playing,
}

impl AppStatus {
    pub fn label(self) -> &'static str {
        match self {
            Self::NoTargetSelected => "対象未選択",
            Self::Paused => "一時停止中",
            Self::WaitingForTargetApp => "対象ソフト待機中",
            Self::Idle => "待機中",
            Self::Playing => "再生中",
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
    pub in_window_move_or_menu: bool,
    pub is_ui_cursor: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DetectorOutput {
    pub status: AppStatus,
    pub should_play: bool,
}

#[derive(Debug, Clone)]
pub struct DrawingDetector {
    inactivity_grace_ms: u64,
    min_start_distance_px: i32,
    target_selected: bool,
    paused: bool,
    audio_available: bool,
    ignore_ui_cursor: bool,
    was_button_down: bool,
    stroke_origin_valid: bool,
    stroke_activated: bool,
    press_origin: Option<(i32, i32)>,
    last_cursor_pos: Option<(i32, i32)>,
    last_move_ms: Option<u64>,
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
            was_button_down: false,
            stroke_origin_valid: false,
            stroke_activated: false,
            press_origin: None,
            last_cursor_pos: None,
            last_move_ms: None,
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

    pub fn is_paused(&self) -> bool {
        self.paused
    }

    pub fn update(&mut self, snapshot: InputSnapshot) -> DetectorOutput {
        if self.paused {
            self.reset_stroke();
            return DetectorOutput {
                status: AppStatus::Paused,
                should_play: false,
            };
        }

        if !self.target_selected {
            self.reset_stroke();
            return DetectorOutput {
                status: AppStatus::NoTargetSelected,
                should_play: false,
            };
        }

        if !snapshot.target_running {
            self.reset_stroke();
            return DetectorOutput {
                status: AppStatus::WaitingForTargetApp,
                should_play: false,
            };
        }

        if !self.audio_available {
            self.reset_stroke();
            return DetectorOutput {
                status: AppStatus::Idle,
                should_play: false,
            };
        }

        if !snapshot.target_is_foreground || !snapshot.left_button_down {
            self.reset_stroke();
            return DetectorOutput {
                status: AppStatus::Idle,
                should_play: false,
            };
        }

        let can_draw_here = snapshot.in_client_area
            && !snapshot.in_window_move_or_menu
            && (!self.ignore_ui_cursor || !snapshot.is_ui_cursor);

        if !self.was_button_down {
            self.was_button_down = true;
            self.stroke_origin_valid = can_draw_here;
            self.stroke_activated = false;
            self.press_origin = Some(snapshot.cursor_pos);
            self.last_cursor_pos = Some(snapshot.cursor_pos);
            self.last_move_ms = None;
            return DetectorOutput {
                status: AppStatus::Idle,
                should_play: false,
            };
        }

        if !self.stroke_origin_valid {
            self.last_cursor_pos = Some(snapshot.cursor_pos);
            return DetectorOutput {
                status: AppStatus::Idle,
                should_play: false,
            };
        }

        if !can_draw_here {
            self.last_move_ms = None;
            self.last_cursor_pos = Some(snapshot.cursor_pos);
            return DetectorOutput {
                status: AppStatus::Idle,
                should_play: false,
            };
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

        let is_moving = self.stroke_activated
            && self
                .last_move_ms
                .is_some_and(|t| snapshot.now_ms.saturating_sub(t) <= self.inactivity_grace_ms);

        if is_moving {
            DetectorOutput {
                status: AppStatus::Playing,
                should_play: true,
            }
        } else {
            DetectorOutput {
                status: AppStatus::Idle,
                should_play: false,
            }
        }
    }

    fn reset_stroke(&mut self) {
        self.was_button_down = false;
        self.stroke_origin_valid = false;
        self.stroke_activated = false;
        self.press_origin = None;
        self.last_cursor_pos = None;
        self.last_move_ms = None;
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
            in_window_move_or_menu: false,
            is_ui_cursor: false,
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
}
