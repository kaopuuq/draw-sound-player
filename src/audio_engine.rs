use crate::audio_data::AudioClip;
use std::sync::Arc;

pub const FADE_IN_MS: f32 = 20.0;
pub const FADE_OUT_MS: f32 = 80.0;
const VOLUME_SMOOTH_MS: f32 = 15.0;

#[derive(Debug, Clone)]
pub struct LoopPlayer {
    clip: Arc<AudioClip>,
    position: f64,
    fade_gain: f32,
    current_volume: f32,
    target_volume: f32,
    playing_requested: bool,
}

impl LoopPlayer {
    pub fn new(clip: Arc<AudioClip>, initial_volume: f32) -> Self {
        let vol = initial_volume.clamp(0.0, 1.0);
        Self {
            clip,
            position: 0.0,
            fade_gain: 0.0,
            current_volume: vol,
            target_volume: vol,
            playing_requested: false,
        }
    }

    pub fn set_playing(&mut self, playing: bool) {
        self.playing_requested = playing;
    }

    pub fn set_volume(&mut self, volume: f32) {
        self.target_volume = volume.clamp(0.0, 1.0);
    }

    pub fn set_clip(&mut self, clip: Arc<AudioClip>) {
        self.clip = clip;
        self.position = 0.0;
        self.fade_gain = 0.0;
    }

    pub fn fade_gain(&self) -> f32 {
        self.fade_gain
    }

    pub fn render_interleaved(&mut self, out: &mut [f32], out_channels: u16, out_sample_rate: u32) {
        let ch = usize::from(out_channels);
        if ch == 0 || out_sample_rate == 0 {
            out.fill(0.0);
            return;
        }

        let fade_in_step = 1.0 / ((FADE_IN_MS / 1000.0) * out_sample_rate as f32).max(1.0);
        let fade_out_step = 1.0 / ((FADE_OUT_MS / 1000.0) * out_sample_rate as f32).max(1.0);
        let vol_step = 1.0 / ((VOLUME_SMOOTH_MS / 1000.0) * out_sample_rate as f32).max(1.0);

        let frame_count = self.clip.frame_count();
        let frame_count_f64 = frame_count as f64;
        let rate_ratio = f64::from(self.clip.sample_rate()) / f64::from(out_sample_rate);

        for frame in out.chunks_mut(ch) {
            if self.playing_requested {
                self.fade_gain = (self.fade_gain + fade_in_step).min(1.0);
            } else {
                self.fade_gain = (self.fade_gain - fade_out_step).max(0.0);
            }

            let vol_diff = self.target_volume - self.current_volume;
            if vol_diff.abs() <= vol_step {
                self.current_volume = self.target_volume;
            } else {
                self.current_volume += vol_diff.signum() * vol_step;
            }

            if self.fade_gain <= 0.0 && !self.playing_requested {
                frame.fill(0.0);
                continue;
            }

            let (l, r) = self.sample_linear(frame_count);
            let gain = self.fade_gain * self.current_volume;
            let out_l = l * gain;
            let out_r = r * gain;

            if ch == 1 {
                frame[0] = (out_l + out_r) * 0.5;
            } else {
                frame[0] = out_l;
                frame[1] = out_r;
                for extra in frame.iter_mut().skip(2) {
                    *extra = 0.0;
                }
            }

            self.position += rate_ratio;
            if self.position >= frame_count_f64 {
                self.position %= frame_count_f64;
            }
        }
    }

    fn sample_linear(&self, frame_count: usize) -> (f32, f32) {
        let base_idx = (self.position.floor() as usize) % frame_count;
        let next_idx = (base_idx + 1) % frame_count;
        let frac = (self.position - self.position.floor()) as f32;

        let (l0, r0) = self.clip.stereo_frame(base_idx);
        let (l1, r1) = self.clip.stereo_frame(next_idx);

        (l0 + (l1 - l0) * frac, r0 + (r1 - r0) * frac)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn constant_clip(value: f32, frames: usize, sample_rate: u32) -> Arc<AudioClip> {
        Arc::new(
            AudioClip::from_interleaved(vec![value; frames], 1, sample_rate)
                .expect("valid constant clip"),
        )
    }

    #[test]
    fn stopped_player_outputs_silence() {
        let clip = constant_clip(0.8, 100, 1000);
        let mut player = LoopPlayer::new(clip, 1.0);
        let mut buf = vec![1.0; 64];

        player.render_interleaved(&mut buf, 2, 1000);
        assert!(buf.iter().all(|&s| s == 0.0));
    }

    #[test]
    fn starting_playback_fades_in_smoothly_without_step_click() {
        let clip = constant_clip(1.0, 100, 1000);
        let mut player = LoopPlayer::new(clip, 1.0);
        player.set_playing(true);

        // 1000Hz で 20ms のフェードイン = 20 フレーム
        let mut buf = vec![0.0; 30];
        player.render_interleaved(&mut buf, 1, 1000);

        // 最初のサンプルは小さく立ち上がり、20フレーム目で 1.0 に到達する
        assert!(buf[0] > 0.0 && buf[0] < 0.1);
        for w in buf[..20].windows(2) {
            assert!(w[1] >= w[0]);
        }
        assert!((buf[19] - 1.0).abs() < 1e-4);
        assert!((buf[29] - 1.0).abs() < 1e-4);
    }

    #[test]
    fn stopping_playback_fades_out_smoothly_to_silence() {
        let clip = constant_clip(1.0, 200, 1000);
        let mut player = LoopPlayer::new(clip, 1.0);
        player.set_playing(true);

        let mut warmup = vec![0.0; 40];
        player.render_interleaved(&mut warmup, 1, 1000);
        assert!((player.fade_gain() - 1.0).abs() < 1e-4);

        // 停止指示: 1000Hz で 80ms のフェードアウト = 80 フレーム
        player.set_playing(false);
        let mut tail = vec![0.0; 100];
        player.render_interleaved(&mut tail, 1, 1000);

        // 急に 0 に落ちず単調減少し、80フレーム目以降で完全無音になる
        assert!(tail[0] > 0.9);
        for w in tail[..80].windows(2) {
            assert!(w[1] <= w[0]);
        }
        assert!(tail[80..].iter().all(|&s| s == 0.0));
        assert_eq!(player.fade_gain(), 0.0);
    }

    #[test]
    fn loops_seamlessly_across_clip_boundary() {
        let samples = vec![0.25, 0.5, 0.75, 1.0];
        let clip = Arc::new(AudioClip::from_interleaved(samples, 1, 1000).expect("valid clip"));
        let mut player = LoopPlayer::new(clip, 1.0);
        player.set_playing(true);

        // フェードインを終わらせる (20フレーム = ちょうど5周)
        let mut warmup = vec![0.0; 20];
        player.render_interleaved(&mut warmup, 1, 1000);

        let mut buf = vec![0.0; 8];
        player.render_interleaved(&mut buf, 1, 1000);

        let expected = [0.25, 0.5, 0.75, 1.0, 0.25, 0.5, 0.75, 1.0];
        for (actual, exp) in buf.iter().zip(expected.iter()) {
            assert!((actual - exp).abs() < 1e-4, "actual={actual}, exp={exp}");
        }
    }

    #[test]
    fn zero_volume_outputs_silence_even_when_playing() {
        let clip = constant_clip(1.0, 100, 1000);
        let mut player = LoopPlayer::new(clip, 0.0);
        player.set_playing(true);

        let mut buf = vec![1.0; 40];
        player.render_interleaved(&mut buf, 2, 1000);
        assert!(buf.iter().all(|&s| s == 0.0));
    }

    #[test]
    fn resamples_between_different_sample_rates() {
        // 1000Hz の音源を 2000Hz で出力 -> 0.5フレームずつ進み線形補間される
        let clip = Arc::new(
            AudioClip::from_interleaved(vec![0.0, 1.0, 0.0, 1.0], 1, 1000).expect("valid clip"),
        );
        let mut player = LoopPlayer::new(clip, 1.0);
        player.set_playing(true);

        // 2000Hz で 20ms フェードイン = 40フレーム (= 20音源フレーム = ちょうど5周)
        let mut warmup = vec![0.0; 40];
        player.render_interleaved(&mut warmup, 1, 2000);

        let mut buf = vec![0.0; 4];
        player.render_interleaved(&mut buf, 1, 2000);
        assert!((buf[0] - 0.0).abs() < 1e-4);
        assert!((buf[1] - 0.5).abs() < 1e-4);
        assert!((buf[2] - 1.0).abs() < 1e-4);
        assert!((buf[3] - 0.5).abs() < 1e-4);
    }

    #[test]
    fn replacing_clip_resets_position_and_fades_in_cleanly() {
        let clip_a = constant_clip(1.0, 100, 1000);
        let clip_b = constant_clip(0.5, 100, 1000);
        let mut player = LoopPlayer::new(clip_a, 1.0);
        player.set_playing(true);

        let mut warmup = vec![0.0; 30];
        player.render_interleaved(&mut warmup, 1, 1000);
        assert!((player.fade_gain() - 1.0).abs() < 1e-4);

        // 再生中に差し替えてもフェードゲインを 0 から立ち上げ直す
        player.set_clip(clip_b);
        assert_eq!(player.fade_gain(), 0.0);

        let mut after = vec![0.0; 25];
        player.render_interleaved(&mut after, 1, 1000);
        assert!(after[0] > 0.0 && after[0] < 0.05);
        assert!((after[24] - 0.5).abs() < 1e-4);
    }
}
