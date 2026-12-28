use crate::audio_data::AudioClip;
use crate::audio_engine::LoopPlayer;
use crate::audio_link::{LinkBackend, LinkEvent, LinkStatus, keep_connected};
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{
    ErrorKind, FromSample, I24, OutputCallbackInfo, SampleFormat, SizedSample, Stream,
    StreamConfig, U24,
};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// 再生への指示。出力ストリームを開き直しても引き継ぐ。
struct Controls {
    playing_requested: AtomicBool,
    volume_bits: AtomicU32,
    speed_volume_bits: AtomicU32,
    playback_rate_bits: AtomicU32,
    pan_bits: AtomicU32,
    clip: Mutex<ClipSlot>,
    pending_one_shots: Mutex<Vec<Arc<AudioClip>>>,
}

/// 音源とその音量は、別々のツールのものが組み合わさらないようにまとめて渡す。
struct ClipSlot {
    clip: Arc<AudioClip>,
    gain: f32,
    changed: bool,
}

pub struct AudioHandle {
    controls: Arc<Controls>,
    status: Arc<LinkStatus>,
    events: Sender<LinkEvent>,
}

impl AudioHandle {
    /// 音声出力への接続を保つスレッドを始める。接続できたかどうかは`is_healthy`で分かる。
    pub fn start(initial_clip: Arc<AudioClip>, clip_gain: f32, initial_volume: f32) -> Self {
        let controls = Arc::new(Controls {
            playing_requested: AtomicBool::new(false),
            volume_bits: AtomicU32::new(initial_volume.clamp(0.0, 1.0).to_bits()),
            speed_volume_bits: AtomicU32::new(1.0_f32.to_bits()),
            playback_rate_bits: AtomicU32::new(1.0_f32.to_bits()),
            pan_bits: AtomicU32::new(0.0_f32.to_bits()),
            clip: Mutex::new(ClipSlot {
                clip: initial_clip,
                gain: clip_gain,
                changed: false,
            }),
            pending_one_shots: Mutex::new(Vec::new()),
        });
        let status = Arc::new(LinkStatus::default());
        let (events, received) = mpsc::channel();

        let mut backend = CpalBackend {
            controls: Arc::clone(&controls),
            events: events.clone(),
            received,
            started_at: Instant::now(),
        };
        let link_status = Arc::clone(&status);
        thread::spawn(move || keep_connected(&mut backend, &link_status));

        Self {
            controls,
            status,
            events,
        }
    }

    pub fn set_playing(&self, playing: bool) {
        self.controls
            .playing_requested
            .store(playing, Ordering::Relaxed);
    }

    pub fn set_volume(&self, volume: f32) {
        self.controls
            .volume_bits
            .store(volume.clamp(0.0, 1.0).to_bits(), Ordering::Relaxed);
    }

    pub fn set_modulation(&self, speed_volume_gain: f32, playback_rate: f32, pan: f32) {
        let controls = &self.controls;
        controls
            .speed_volume_bits
            .store(speed_volume_gain.to_bits(), Ordering::Relaxed);
        controls
            .playback_rate_bits
            .store(playback_rate.to_bits(), Ordering::Relaxed);
        controls.pan_bits.store(pan.to_bits(), Ordering::Relaxed);
    }

    pub fn set_clip(&self, clip: Arc<AudioClip>, gain: f32) {
        if let Ok(mut slot) = self.controls.clip.lock() {
            *slot = ClipSlot {
                clip,
                gain,
                changed: true,
            };
        }
    }

    pub fn set_clip_gain(&self, gain: f32) {
        if let Ok(mut slot) = self.controls.clip.lock() {
            slot.gain = gain;
        }
    }

    pub fn play_one_shot(&self, clip: Arc<AudioClip>) {
        if let Ok(mut guard) = self.controls.pending_one_shots.lock() {
            guard.push(clip);
        }
    }

    pub fn is_healthy(&self) -> bool {
        self.status.is_connected()
    }

    pub fn error_message(&self) -> Option<String> {
        self.status.error_message()
    }
}

impl Drop for AudioHandle {
    fn drop(&mut self) {
        let _ = self.events.send(LinkEvent::Stop);
    }
}

struct CpalBackend {
    controls: Arc<Controls>,
    events: Sender<LinkEvent>,
    received: Receiver<LinkEvent>,
    started_at: Instant,
}

impl LinkBackend for CpalBackend {
    type Stream = Stream;

    fn open(&mut self, generation: u64) -> Result<Stream, String> {
        let events = self.events.clone();
        open_default_output(&self.controls, move |err: cpal::Error| {
            // 音が途切れただけで、ストリームは動き続けている。
            if matches!(
                err.kind(),
                ErrorKind::Xrun | ErrorKind::DeviceChanged | ErrorKind::RealtimeDenied
            ) {
                return;
            }
            let _ = events.send(LinkEvent::Failed {
                generation,
                message: format!("音声出力でエラーが発生しました: {err}"),
            });
        })
    }

    fn wait(&mut self, timeout: Option<Duration>) -> LinkEvent {
        match timeout {
            None => self.received.recv().unwrap_or(LinkEvent::Stop),
            Some(timeout) => match self.received.recv_timeout(timeout) {
                Ok(event) => event,
                Err(RecvTimeoutError::Timeout) => LinkEvent::TimedOut,
                Err(RecvTimeoutError::Disconnected) => LinkEvent::Stop,
            },
        }
    }

    fn now(&self) -> Duration {
        self.started_at.elapsed()
    }
}

fn open_default_output(
    controls: &Arc<Controls>,
    on_error: impl FnMut(cpal::Error) + Send + 'static,
) -> Result<Stream, String> {
    let device = cpal::default_host()
        .default_output_device()
        .ok_or_else(|| "音声出力デバイスが見つかりません".to_string())?;
    let supported_config = device
        .default_output_config()
        .map_err(|err| format!("音声出力の設定を取得できませんでした: {err}"))?;
    let sample_format = supported_config.sample_format();
    let config: StreamConfig = supported_config.into();

    // 途切れている間に頼まれた効果音を、つながった時にまとめて鳴らさない。
    if let Ok(mut guard) = controls.pending_one_shots.lock() {
        guard.clear();
    }
    let clip = {
        let mut slot = controls
            .clip
            .lock()
            .map_err(|_| "音源を取得できませんでした".to_string())?;
        slot.changed = false;
        Arc::clone(&slot.clip)
    };
    let volume = f32::from_bits(controls.volume_bits.load(Ordering::Relaxed));
    let seed = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(1, |elapsed| elapsed.as_nanos() as u64);
    let player = LoopPlayer::new(clip, volume).with_random_start(seed);
    let controls = Arc::clone(controls);

    macro_rules! build_for {
        ($ty:ty) => {
            build_typed_stream::<$ty>(&device, config, player, controls, on_error)?
        };
    }

    let stream = match sample_format {
        SampleFormat::I8 => build_for!(i8),
        SampleFormat::I16 => build_for!(i16),
        SampleFormat::I24 => build_for!(I24),
        SampleFormat::I32 => build_for!(i32),
        SampleFormat::I64 => build_for!(i64),
        SampleFormat::U8 => build_for!(u8),
        SampleFormat::U16 => build_for!(u16),
        SampleFormat::U24 => build_for!(U24),
        SampleFormat::U32 => build_for!(u32),
        SampleFormat::U64 => build_for!(u64),
        SampleFormat::F32 => build_for!(f32),
        SampleFormat::F64 => build_for!(f64),
        other => {
            return Err(format!("非対応の音声出力形式です: {other:?}"));
        }
    };

    stream
        .play()
        .map_err(|err| format!("音声出力ストリームを開始できませんでした: {err}"))?;
    Ok(stream)
}

fn build_typed_stream<T>(
    device: &cpal::Device,
    config: StreamConfig,
    mut player: LoopPlayer,
    controls: Arc<Controls>,
    on_error: impl FnMut(cpal::Error) + Send + 'static,
) -> Result<Stream, String>
where
    T: SizedSample + FromSample<f32>,
{
    let channels = config.channels;
    let sample_rate = config.sample_rate;
    let mut scratch: Vec<f32> = Vec::with_capacity(4096);

    device
        .build_output_stream(
            config,
            move |data: &mut [T], _: &OutputCallbackInfo| {
                player.set_playing(controls.playing_requested.load(Ordering::Relaxed));
                player.set_volume(f32::from_bits(controls.volume_bits.load(Ordering::Relaxed)));
                player.set_modulation(
                    f32::from_bits(controls.speed_volume_bits.load(Ordering::Relaxed)),
                    f32::from_bits(controls.playback_rate_bits.load(Ordering::Relaxed)),
                    f32::from_bits(controls.pan_bits.load(Ordering::Relaxed)),
                );

                if let Ok(mut slot) = controls.clip.try_lock() {
                    if slot.changed {
                        slot.changed = false;
                        player.set_clip(Arc::clone(&slot.clip));
                    }
                    player.set_clip_gain(slot.gain);
                }

                if let Ok(mut guard) = controls.pending_one_shots.try_lock()
                    && !guard.is_empty()
                {
                    for sfx in guard.drain(..) {
                        player.trigger_one_shot(sfx);
                    }
                }

                if scratch.len() < data.len() {
                    scratch.resize(data.len(), 0.0);
                }
                let out_f32 = &mut scratch[..data.len()];
                player.render_interleaved(out_f32, channels, sample_rate);

                for (dst, &src) in data.iter_mut().zip(out_f32.iter()) {
                    *dst = T::from_sample(src);
                }
            },
            on_error,
            None,
        )
        .map_err(|err| format!("音声出力ストリームの作成に失敗しました: {err}"))
}
