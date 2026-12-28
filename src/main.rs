#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[cfg(windows)]
fn main() {
    use draw_sound_player::{app, crash_log, win_instance};

    crash_log::install_panic_hook();
    let Some(instance) = win_instance::SingleInstance::acquire() else {
        win_instance::show_running_window();
        return;
    };
    if let Err(err) = app::run_gui(instance) {
        let message = format!("アプリケーションの起動に失敗しました: {err}");
        crash_log::record(&message);
        eprintln!("{message}");
    }
}

#[cfg(not(windows))]
fn main() {
    println!(
        "{}: このツールは Windows 専用です。Linux 環境ではコアロジックの検証（./scripts/check）を実行できます。",
        draw_sound_player::app_name()
    );
}
