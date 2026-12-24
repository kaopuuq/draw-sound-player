#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RunningApp {
    pub exe_name: String,
    pub display_name: String,
}

pub fn exe_names_equal(a: &str, b: &str) -> bool {
    a.trim().eq_ignore_ascii_case(b.trim())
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
}
