#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

#[cfg(windows)]
fn main() {
    if let Err(err) = draw_sound_player::app::run_gui() {
        eprintln!("アプリケーションの起動に失敗しました: {err}");
    }
}

#[cfg(not(windows))]
fn main() {
    println!(
        "{}: このツールは Windows 専用です。Linux 環境ではコアロジックの検証（./scripts/check）を実行できます。",
        draw_sound_player::app_name()
    );
}
