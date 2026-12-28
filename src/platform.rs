#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunningApp {
    pub exe_name: String,
    pub display_name: String,
}

pub fn exe_names_equal(a: &str, b: &str) -> bool {
    a.trim().eq_ignore_ascii_case(b.trim())
}

/// 対象ソフトの入力を読めるかどうか。確かめるのはプロセスごとに1回だけで、対象ソフトが
/// 最前面から外れても、終了するまで結果を覚えておく。
#[derive(Debug, Default)]
pub struct InputAccessTracker {
    checked_pid: Option<u32>,
    blocked: bool,
}

impl InputAccessTracker {
    pub fn update(
        &mut self,
        foreground_target_pid: Option<u32>,
        target_running: bool,
        is_blocked: impl FnOnce(u32) -> bool,
    ) {
        if !target_running {
            self.reset();
        } else if foreground_target_pid.is_some() && foreground_target_pid != self.checked_pid {
            self.blocked = foreground_target_pid.is_some_and(is_blocked);
            self.checked_pid = foreground_target_pid;
        }
    }

    pub fn reset(&mut self) {
        *self = Self::default();
    }

    pub fn is_blocked(&self) -> bool {
        self.blocked
    }
}

pub fn normalize_running_apps(
    raw: Vec<RunningApp>,
    self_exe_name: Option<&str>,
) -> Vec<RunningApp> {
    let mut result: Vec<RunningApp> = Vec::new();

    for app in raw {
        let exe = app.exe_name.trim().to_string();
        if exe.is_empty() {
            continue;
        }
        if let Some(self_exe) = self_exe_name
            && exe_names_equal(&exe, self_exe)
        {
            continue;
        }
        if result
            .iter()
            .any(|existing| exe_names_equal(&existing.exe_name, &exe))
        {
            continue;
        }
        let title = app.display_name.trim();
        let display_name = if title.is_empty() {
            exe.clone()
        } else {
            title.to_string()
        };
        result.push(RunningApp {
            exe_name: exe,
            display_name,
        });
    }

    result.sort_by(|a, b| {
        a.display_name
            .to_lowercase()
            .cmp(&b.display_name.to_lowercase())
            .then_with(|| a.exe_name.to_lowercase().cmp(&b.exe_name.to_lowercase()))
    });
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn excludes_self_deduplicates_case_insensitively_and_sorts() {
        let raw = vec![
            RunningApp {
                exe_name: "draw-sound-player.exe".to_string(),
                display_name: "Draw Sound Player".to_string(),
            },
            RunningApp {
                exe_name: "sai2.exe".to_string(),
                display_name: "PaintTool SAI Ver.2".to_string(),
            },
            RunningApp {
                exe_name: "CLIPStudioPaint.exe".to_string(),
                display_name: "CLIP STUDIO PAINT".to_string(),
            },
            RunningApp {
                exe_name: "clipstudiopaint.exe".to_string(),
                display_name: "CLIP STUDIO PAINT - Canvas 2".to_string(),
            },
            RunningApp {
                exe_name: "   ".to_string(),
                display_name: "Blank".to_string(),
            },
            RunningApp {
                exe_name: "krita.exe".to_string(),
                display_name: "   ".to_string(),
            },
        ];

        let normalized = normalize_running_apps(raw, Some("DRAW-SOUND-PLAYER.EXE"));
        assert_eq!(
            normalized,
            vec![
                RunningApp {
                    exe_name: "CLIPStudioPaint.exe".to_string(),
                    display_name: "CLIP STUDIO PAINT".to_string(),
                },
                RunningApp {
                    exe_name: "krita.exe".to_string(),
                    display_name: "krita.exe".to_string(),
                },
                RunningApp {
                    exe_name: "sai2.exe".to_string(),
                    display_name: "PaintTool SAI Ver.2".to_string(),
                },
            ]
        );
    }

    #[test]
    fn blocked_target_stays_reported_while_the_user_looks_at_another_window() {
        let mut tracker = InputAccessTracker::default();
        assert!(!tracker.is_blocked());
        tracker.update(Some(10), true, |pid| pid == 10);
        assert!(tracker.is_blocked());

        // 操作ウィンドウに切り替えると、対象ソフトは最前面から外れる。
        tracker.update(None, true, |_| panic!("確かめ直す必要はない"));
        assert!(tracker.is_blocked());
        // 同じプロセスに戻っても、確かめ直さない。
        tracker.update(Some(10), true, |_| panic!("確かめ直す必要はない"));
        assert!(tracker.is_blocked());
    }

    #[test]
    fn block_is_cleared_when_target_is_reopened_closed_or_changed() {
        let blocked = || {
            let mut tracker = InputAccessTracker::default();
            tracker.update(Some(10), true, |_| true);
            tracker
        };

        let mut reopened = blocked();
        reopened.update(Some(11), true, |_| false);
        assert!(!reopened.is_blocked());

        let mut closed = blocked();
        closed.update(None, false, |_| true);
        assert!(!closed.is_blocked());

        let mut changed = blocked();
        changed.reset();
        assert!(!changed.is_blocked());
    }
}
