use crate::detector::AppStatus;
use std::time::Duration;

/// 描き始めの遅れと、ショートカットキーの取りこぼしを防ぐ間隔。
pub const ACTIVE_POLL_INTERVAL: Duration = Duration::from_millis(10);
/// 対象ソフトが最前面に戻ったあとの、最初の描き始めの遅れが気にならない間隔。
pub const BACKGROUND_POLL_INTERVAL: Duration = Duration::from_millis(50);
/// 操作ウィンドウからの操作か、対象ソフトの起動を待つだけの間隔。
pub const RESTING_POLL_INTERVAL: Duration = Duration::from_millis(100);

/// 次に入力を調べるまでの間隔を決める。
pub fn poll_interval(paused: bool, target_running: bool, target_is_foreground: bool) -> Duration {
    if paused || !target_running {
        RESTING_POLL_INTERVAL
    } else if target_is_foreground {
        ACTIVE_POLL_INTERVAL
    } else {
        BACKGROUND_POLL_INTERVAL
    }
}

/// 監視スレッドの側で変わり、操作ウィンドウの表示に影響する状態。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ShownState {
    pub status: AppStatus,
    pub active_tool_index: usize,
    pub input_blocked: bool,
    pub audio_connected: bool,
    pub audio_error: Option<String>,
}

/// 表示に影響する状態が、前回から変わったかどうかを調べる。
#[derive(Debug, Default)]
pub struct ShownStateWatcher {
    last: Option<ShownState>,
}

impl ShownStateWatcher {
    pub fn has_changed(&mut self, latest: ShownState) -> bool {
        if self.last.as_ref() == Some(&latest) {
            return false;
        }
        self.last = Some(latest);
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn idle() -> ShownState {
        ShownState {
            status: AppStatus::Idle,
            active_tool_index: 0,
            input_blocked: false,
            audio_connected: true,
            audio_error: None,
        }
    }

    #[test]
    fn polls_every_10ms_only_while_the_target_can_be_drawn_on() {
        assert_eq!(poll_interval(false, true, true), Duration::from_millis(10));
        assert_eq!(poll_interval(false, true, false), Duration::from_millis(50));
        assert_eq!(
            poll_interval(false, false, false),
            Duration::from_millis(100)
        );
        assert_eq!(poll_interval(true, true, true), Duration::from_millis(100));
    }

    #[test]
    fn reports_a_change_once_and_stays_quiet_while_nothing_changes() {
        let mut watcher = ShownStateWatcher::default();
        assert!(watcher.has_changed(idle()));
        assert!(!watcher.has_changed(idle()));

        for changed in [
            ShownState {
                status: AppStatus::Playing,
                ..idle()
            },
            ShownState {
                active_tool_index: 1,
                ..idle()
            },
            ShownState {
                input_blocked: true,
                ..idle()
            },
            ShownState {
                audio_connected: false,
                ..idle()
            },
            ShownState {
                audio_connected: false,
                audio_error: Some("切断".to_owned()),
                ..idle()
            },
        ] {
            assert!(watcher.has_changed(changed.clone()), "{changed:?}");
            assert!(!watcher.has_changed(changed.clone()), "{changed:?}");
        }
        assert!(watcher.has_changed(idle()));
    }
}
