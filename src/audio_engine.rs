use crate::audio_data::AudioClip;
use std::sync::Arc;

pub const FADE_IN_MS: f32 = 20.0;
pub const FADE_OUT_MS: f32 = 80.0;
const PARAM_SMOOTH_MS: f32 = 15.0;
const MAX_ONE_SHOTS: usize = 4;
const MAX_CLIP_GAIN: f32 = 2.0;

#[derive(Debug, Clone)]
struct OneShotVoice {
    clip: Arc<AudioClip>,
    position: f64,
}

#[derive(Debug, Clone)]
pub struct LoopPlayer {
    clip: Arc<AudioClip>,
    position: f64,
    fade_gain: f32,
    current_volume: f32,
    target_volume: f32,
    current_clip_gain: f32,
    target_clip_gain: f32,
    current_speed_volume: f32,
    target_speed_volume: f32,
    current_playback_rate: f32,
    target_playback_rate: f32,
    current_pan: f32,
    target_pan: f32,
    playing_requested: bool,
    /// 再生開始位置を決める乱数の状態。`None`なら、止めた位置の続きから鳴らす。
    start_random: Option<u64>,
    one_shots: Vec<OneShotVoice>,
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
            current_clip_gain: 1.0,
            target_clip_gain: 1.0,
            current_speed_volume: 1.0,
            target_speed_volume: 1.0,
            current_playback_rate: 1.0,
            target_playback_rate: 1.0,
            current_pan: 0.0,
            target_pan: 0.0,
            playing_requested: false,
            start_random: None,
            one_shots: Vec::with_capacity(MAX_ONE_SHOTS),
        }
    }

    /// 無音から鳴らし始めるたびに、音源の中のばらばらな位置から始める。
    pub fn with_random_start(mut self, seed: u64) -> Self {
        // xorshiftは状態が0だと0しか出さない。
        self.start_random = Some(seed.max(1));
        self
    }

    pub fn set_playing(&mut self, playing: bool) {
        self.playing_requested = playing;
    }

    pub fn set_volume(&mut self, volume: f32) {
        self.target_volume = volume.clamp(0.0, 1.0);
    }

    pub fn set_modulation(&mut self, speed_volume_gain: f32, playback_rate: f32, pan: f32) {
        self.target_speed_volume = speed_volume_gain.clamp(0.0, 3.0);
        self.target_playback_rate = playback_rate.clamp(0.25, 3.0);
        self.target_pan = pan.clamp(-1.0, 1.0);
    }

    pub fn set_clip(&mut self, clip: Arc<AudioClip>) {
        self.clip = clip;
        self.position = 0.0;
        self.fade_gain = 0.0;
    }

    /// ループ音源だけに掛ける倍率。鳴っていないときは次の再生に最初から反映し、
    /// 鳴っているときは滑らかに変える。
    pub fn set_clip_gain(&mut self, gain: f32) {
        self.target_clip_gain = gain.clamp(0.0, MAX_CLIP_GAIN);
        if self.fade_gain <= 0.0 {
            self.current_clip_gain = self.target_clip_gain;
        }
    }

    pub fn trigger_one_shot(&mut self, clip: Arc<AudioClip>) {
        if self.one_shots.len() >= MAX_ONE_SHOTS {
            self.one_shots.remove(0);
        }
        self.one_shots.push(OneShotVoice {
            clip,
            position: 0.0,
        });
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
        let param_step = 1.0 / ((PARAM_SMOOTH_MS / 1000.0) * out_sample_rate as f32).max(1.0);

        let frame_count = self.clip.frame_count();
        let frame_count_f64 = frame_count as f64;
        let base_rate_ratio = f64::from(self.clip.sample_rate()) / f64::from(out_sample_rate);

        for frame in out.chunks_mut(ch) {
            if self.playing_requested {
                if self.fade_gain <= 0.0
                    && let Some(state) = &mut self.start_random
                {
                    *state = xorshift(*state);
                    self.position = (*state % frame_count as u64) as f64;
                }
                self.fade_gain = (self.fade_gain + fade_in_step).min(1.0);
            } else {
                self.fade_gain = (self.fade_gain - fade_out_step).max(0.0);
            }

            self.current_volume = approach(self.current_volume, self.target_volume, param_step);
            self.current_clip_gain =
                approach(self.current_clip_gain, self.target_clip_gain, param_step);

            // フェードアウト中は直前の速度連動音量・再生速度・左右パンを維持し、
            // 停止直後の音量跳ね上がりや中央へのパン戻りを防ぐ。
            let fading_out = !self.playing_requested && self.fade_gain > 0.0;
            if self.fade_gain <= 0.0 && !self.playing_requested {
                self.current_speed_volume = self.target_speed_volume;
                self.current_playback_rate = self.target_playback_rate;
                self.current_pan = self.target_pan;
            } else if !fading_out {
                self.current_speed_volume = approach(
                    self.current_speed_volume,
                    self.target_speed_volume,
                    param_step * 2.5,
                );
                self.current_playback_rate = approach(
                    self.current_playback_rate,
                    self.target_playback_rate,
                    param_step * 2.5,
                );
                self.current_pan = approach(self.current_pan, self.target_pan, param_step * 2.0);
            }

            let mut mix_l = 0.0_f32;
            let mut mix_r = 0.0_f32;

            if self.fade_gain > 0.0 || self.playing_requested {
                let (l, r) = sample_linear_loop(&self.clip, self.position, frame_count);
                let (pan_l, pan_r) = balance_pan_gains(self.current_pan);
                let gain = self.fade_gain
                    * self.current_volume
                    * self.current_clip_gain
                    * self.current_speed_volume;
                mix_l += l * gain * pan_l;
                mix_r += r * gain * pan_r;

                self.position += base_rate_ratio * f64::from(self.current_playback_rate);
                if self.position >= frame_count_f64 {
                    self.position %= frame_count_f64;
                }
            }

            if !self.one_shots.is_empty() {
                let mut i = 0;
                while i < self.one_shots.len() {
                    let voice = &mut self.one_shots[i];
                    let voice_frames = voice.clip.frame_count();
                    if voice.position >= voice_frames as f64 {
                        self.one_shots.remove(i);
                        continue;
                    }
                    let (ol, or) = sample_linear_clamped(&voice.clip, voice.position, voice_frames);
                    mix_l += ol * self.current_volume;
                    mix_r += or * self.current_volume;

                    let step = f64::from(voice.clip.sample_rate()) / f64::from(out_sample_rate);
                    voice.position += step;
                    if voice.position >= voice_frames as f64 {
                        self.one_shots.remove(i);
                    } else {
                        i += 1;
                    }
                }
            }

            let out_l = mix_l.clamp(-1.0, 1.0);
            let out_r = mix_r.clamp(-1.0, 1.0);

            if ch == 1 {
                frame[0] = (out_l + out_r) * 0.5;
            } else {
                frame[0] = out_l;
                frame[1] = out_r;
                for extra in frame.iter_mut().skip(2) {
                    *extra = 0.0;
                }
            }
        }
    }
}

fn xorshift(mut state: u64) -> u64 {
    state ^= state << 13;
    state ^= state >> 7;
    state ^= state << 17;
    state
}

fn approach(current: f32, target: f32, step: f32) -> f32 {
    let diff = target - current;
    if diff.abs() <= step {
        target
    } else {
        current + diff.signum() * step
    }
}

fn balance_pan_gains(pan: f32) -> (f32, f32) {
    let p = pan.clamp(-1.0, 1.0);
    if p <= 0.0 {
        (1.0, 1.0 + p)
    } else {
        (1.0 - p, 1.0)
    }
}

fn sample_linear_loop(clip: &AudioClip, position: f64, frame_count: usize) -> (f32, f32) {
    let base_idx = (position.floor() as usize) % frame_count;
    let next_idx = (base_idx + 1) % frame_count;
    let frac = (position - position.floor()) as f32;

    let (l0, r0) = clip.stereo_frame(base_idx);
    let (l1, r1) = clip.stereo_frame(next_idx);

    (l0 + (l1 - l0) * frac, r0 + (r1 - r0) * frac)
}

fn sample_linear_clamped(clip: &AudioClip, position: f64, frame_count: usize) -> (f32, f32) {
    let base_idx = (position.floor() as usize).min(frame_count - 1);
    let next_idx = (base_idx + 1).min(frame_count - 1);
    let frac = (position - position.floor()) as f32;

    let (l0, r0) = clip.stereo_frame(base_idx);
    let (l1, r1) = clip.stereo_frame(next_idx);

    (l0 + (l1 - l0) * frac, r0 + (r1 - r0) * frac)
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

    #[test]
    fn stereo_pan_and_speed_volume_scale_channels_correctly() {
        let clip = constant_clip(1.0, 100, 1000);
        let mut player = LoopPlayer::new(clip, 1.0);
        player.set_playing(true);
        player.set_modulation(0.5, 1.0, -1.0);

        // フェードイン + スムージングが収束するまで進める
        let mut warmup = vec![0.0; 80];
        player.render_interleaved(&mut warmup, 2, 1000);

        let mut left_only = vec![0.0; 4];
        player.render_interleaved(&mut left_only, 2, 1000);
        assert!((left_only[0] - 0.5).abs() < 1e-4);
        assert!(left_only[1].abs() < 1e-4);

        // 右振り (+1.0)
        player.set_modulation(0.8, 1.0, 1.0);
        let mut settle = vec![0.0; 80];
        player.render_interleaved(&mut settle, 2, 1000);

        let mut right_only = vec![0.0; 4];
        player.render_interleaved(&mut right_only, 2, 1000);
        assert!(right_only[0].abs() < 1e-4);
        assert!((right_only[1] - 0.8).abs() < 1e-4);
    }

    #[test]
    fn playback_rate_modulation_advances_clip_proportionally() {
        // 8 フレームの階段波を 2.0 倍速で再生
        let samples = vec![0.0, 0.1, 0.2, 0.3, 0.4, 0.5, 0.6, 0.7];
        let clip = Arc::new(AudioClip::from_interleaved(samples, 1, 1000).expect("clip"));
        let mut player = LoopPlayer::new(clip, 1.0);
        player.set_playing(true);
        player.set_modulation(1.0, 2.0, 0.0);

        // スムージング完了後、連続フレーム間の差分が 2 フレーム分 (+0.2) になることを確認
        let mut warmup = vec![0.0; 50];
        player.render_interleaved(&mut warmup, 1, 1000);

        let mut buf = vec![0.0; 4];
        player.render_interleaved(&mut buf, 1, 1000);
        // 折り返しを除いた隣接サンプル差がほぼ 0.2
        let diffs: Vec<f32> = buf.windows(2).map(|w| w[1] - w[0]).collect();
        assert!(diffs.iter().any(|&d| (d - 0.2).abs() < 1e-3));
    }

    #[test]
    fn one_shot_sound_plays_once_and_mixes_with_loop() {
        let loop_clip = constant_clip(0.3, 100, 1000);
        let sfx_clip = constant_clip(0.4, 5, 1000);
        let mut player = LoopPlayer::new(loop_clip, 1.0);

        // ループ停止中でもワンショットだけ 5 フレーム鳴ってその後無音になる
        player.trigger_one_shot(Arc::clone(&sfx_clip));
        let mut buf = vec![0.0; 10];
        player.render_interleaved(&mut buf, 1, 1000);
        for &s in &buf[..5] {
            assert!((s - 0.4).abs() < 1e-4);
        }
        assert!(buf[5..].iter().all(|&s| s == 0.0));

        // ループ再生中に重ねてもブツ切りせず合算（0.3 + 0.4 = 0.7）される
        player.set_playing(true);
        let mut warmup = vec![0.0; 30];
        player.render_interleaved(&mut warmup, 1, 1000);

        player.trigger_one_shot(sfx_clip);
        let mut mixed = vec![0.0; 8];
        player.render_interleaved(&mut mixed, 1, 1000);
        for &s in &mixed[..5] {
            assert!((s - 0.7).abs() < 1e-4);
        }
        for &s in &mixed[5..] {
            assert!((s - 0.3).abs() < 1e-4);
        }
    }

    #[test]
    fn fade_out_keeps_previous_modulation_without_volume_spike_or_pan_jump() {
        let clip = constant_clip(1.0, 200, 1000);
        let mut player = LoopPlayer::new(clip, 1.0);
        player.set_playing(true);
        player.set_modulation(0.35, 0.8, -1.0);

        // 速度音量 0.35・左パン -1.0 に収束させる
        let mut warmup = vec![0.0; 160];
        player.render_interleaved(&mut warmup, 2, 1000);

        // 停止と同時にデフォルトモジュレーションが渡されても、フェードアウト中は
        // 音量が跳ね上がらず左チャンネルのみ単調減少し、右チャンネルは 0 のまま
        player.set_playing(false);
        player.set_modulation(1.0, 1.0, 0.0);

        let mut tail = vec![0.0; 200];
        player.render_interleaved(&mut tail, 2, 1000);

        let (frames, _) = tail.as_chunks::<2>();
        let left: Vec<f32> = frames.iter().map(|f| f[0]).collect();
        let right: Vec<f32> = frames.iter().map(|f| f[1]).collect();

        assert!(left[0] <= 0.35 + 1e-4);
        for w in left[..80].windows(2) {
            assert!(w[1] <= w[0] + 1e-6, "volume spiked during fade out: {w:?}");
        }
        assert!(left[80..].iter().all(|&s| s == 0.0));
        assert!(right.iter().all(|&s| s.abs() < 1e-5));
    }

    #[test]
    fn speed_volume_boost_above_unity_and_high_playback_rate_are_applied() {
        // 振幅 0.00, 0.01, ..., 0.39 のランプ波（40フレーム）を音量 2.5 倍・再生速度 2.2 倍で再生
        let samples: Vec<f32> = (0..40).map(|i| i as f32 * 0.01).collect();
        let clip = Arc::new(AudioClip::from_interleaved(samples, 1, 1000).expect("ramp clip"));
        let mut player = LoopPlayer::new(clip, 1.0);
        player.set_playing(true);
        player.set_modulation(2.5, 2.2, 0.0);

        // フェードインとモジュレーション追従を完了させる
        let mut warmup = vec![0.0; 40];
        player.render_interleaved(&mut warmup, 1, 1000);

        let mut buf = vec![0.0; 12];
        player.render_interleaved(&mut buf, 1, 1000);

        // 折り返しを除いた隣接フレーム差が 0.01 * 2.5 * 2.2 = 0.055 であることを確認
        // （旧上限 1.5 / 2.0 のままだと 0.030 になり失敗する）
        let positive_diffs: Vec<f32> = buf
            .windows(2)
            .map(|w| w[1] - w[0])
            .filter(|&d| d > 0.0)
            .collect();
        assert!(!positive_diffs.is_empty());
        for d in positive_diffs {
            assert!((d - 0.055).abs() < 1e-3, "expected step 0.055, got {d}");
        }
        // ピーク付近が 0.39 * 1.5 (=0.585) を超えて 2.5 倍ブーストされていることも確認
        assert!(buf.iter().copied().fold(0.0_f32, f32::max) > 0.7);
    }

    /// フェードインが終わった後の1フレームを返す。
    fn settled_output(player: &mut LoopPlayer) -> f32 {
        let mut buf = vec![0.0; 60];
        player.render_interleaved(&mut buf, 1, 1000);
        buf[59]
    }

    #[test]
    fn output_is_product_of_master_volume_clip_gain_and_speed_volume() {
        let mut player = LoopPlayer::new(constant_clip(0.5, 100, 1000), 0.5);
        player.set_playing(true);
        player.set_modulation(1.2, 1.0, 0.0);
        player.set_clip_gain(1.5);
        // 0.5 × 0.5 × 1.5 × 1.2 = 0.45
        assert!((settled_output(&mut player) - 0.45).abs() < 1e-4);
    }

    #[test]
    fn boosted_clip_never_exceeds_full_scale() {
        for level in [1.0, -1.0] {
            let mut player = LoopPlayer::new(constant_clip(level, 100, 1000), 1.0);
            player.set_playing(true);
            player.set_modulation(2.5, 1.0, 0.0);
            player.set_clip_gain(2.0);
            assert_eq!(settled_output(&mut player), level);
        }
    }

    #[test]
    fn clip_gain_change_is_smooth_while_playing_and_immediate_with_a_new_clip() {
        let mut player = LoopPlayer::new(constant_clip(0.5, 100, 1000), 1.0);
        player.set_playing(true);
        settled_output(&mut player);

        player.set_clip_gain(0.0);
        let mut buf = [0.0; 30];
        player.render_interleaved(&mut buf, 1, 1000);
        assert!(buf[0] > 0.4, "急に無音にならない");
        assert_eq!(buf[29], 0.0);

        // 音源と一緒に変えたときは、前のツールの音量から動いていく音にならない。
        player.set_clip(constant_clip(0.5, 100, 1000));
        player.set_clip_gain(1.0);
        let mut first = [0.0; 1];
        player.render_interleaved(&mut first, 1, 1000);
        assert!((first[0] - 0.5 * player.fade_gain()).abs() < 1e-6);
    }

    #[test]
    fn clip_gain_does_not_change_one_shot_sound() {
        let mut player = LoopPlayer::new(constant_clip(0.3, 100, 1000), 1.0);
        player.set_clip_gain(0.0);
        player.trigger_one_shot(constant_clip(0.4, 5, 1000));
        let mut buf = [0.0; 5];
        player.render_interleaved(&mut buf, 1, 1000);
        assert!(buf.iter().all(|s| (s - 0.4).abs() < 1e-6));
    }

    /// 値がフレーム番号になっている音源。
    fn numbered_clip(frames: usize) -> Arc<AudioClip> {
        let samples = (0..frames).map(|i| i as f32 / frames as f32).collect();
        Arc::new(AudioClip::from_interleaved(samples, 1, 1000).expect("clip"))
    }

    #[test]
    fn each_stroke_starts_from_a_different_position_within_the_clip() {
        let mut player = LoopPlayer::new(numbered_clip(1000), 1.0).with_random_start(1);
        let mut starts = Vec::new();
        for _ in 0..50 {
            player.set_playing(true);
            let mut first = [0.0; 1];
            player.render_interleaved(&mut first, 1, 1000);
            let start = first[0] / player.fade_gain() * 1000.0;
            assert!((-0.01..=999.01).contains(&start), "{start}");
            starts.push(start.round() as i32);

            player.set_playing(false);
            player.render_interleaved(&mut [0.0; 100], 1, 1000);
            assert_eq!(player.fade_gain(), 0.0);
        }
        starts.sort_unstable();
        // 前半と後半のどちらからも始まり、同じ位置に偏らない。
        assert!(starts[10] < 500 && starts[40] > 500);
        starts.dedup();
        assert!(starts.len() > 40);
    }

    #[test]
    fn resuming_during_fade_out_continues_without_jumping() {
        let mut player = LoopPlayer::new(numbered_clip(1000), 1.0).with_random_start(7);
        player.set_playing(true);
        player.render_interleaved(&mut [0.0; 30], 1, 1000);
        player.set_playing(false);
        player.render_interleaved(&mut [0.0; 20], 1, 1000);
        let before = player.position;
        player.set_playing(true);
        player.render_interleaved(&mut [0.0; 1], 1, 1000);
        assert_eq!(player.position, (before + 1.0) % 1000.0);
    }

    #[test]
    fn random_start_works_with_a_single_frame_clip_and_zero_seed() {
        let mut player = LoopPlayer::new(constant_clip(0.5, 1, 1000), 1.0).with_random_start(0);
        player.set_playing(true);
        assert!((settled_output(&mut player) - 0.5).abs() < 1e-6);
    }
}
