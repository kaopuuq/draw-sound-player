use crate::audio_data::AudioClip;
use crate::audio_engine::LoopPlayer;
use cpal::traits::{DeviceTrait, HostTrait, StreamTrait};
use cpal::{
    FromSample, I24, OutputCallbackInfo, SampleFormat, SizedSample, Stream, StreamConfig, U24,
};
use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

pub struct AudioHandle {
    playing_requested: Arc<AtomicBool>,
    volume_bits: Arc<AtomicU32>,
    pending_clip: Arc<Mutex<Option<Arc<AudioClip>>>>,
    healthy: Arc<AtomicBool>,
    stream_error: Arc<Mutex<Option<String>>>,
    _stream: Stream,
}

impl AudioHandle {
    pub fn start(initial_clip: Arc<AudioClip>, initial_volume: f32) -> Result<Self, String> {
        let host = cpal::default_host();
        let device = host
            .default_output_device()
            .ok_or_else(|| "音声出力デバイスが見つかりません".to_string())?;
        let supported_config = device
            .default_output_config()
            .map_err(|err| format!("音声出力の設定を取得できませんでした: {err}"))?;

        let sample_format = supported_config.sample_format();
        let config: StreamConfig = supported_config.into();
        let channels = config.channels;
        let sample_rate = config.sample_rate;

        let playing_requested = Arc::new(AtomicBool::new(false));
        let volume_bits = Arc::new(AtomicU32::new(initial_volume.clamp(0.0, 1.0).to_bits()));
        let pending_clip: Arc<Mutex<Option<Arc<AudioClip>>>> = Arc::new(Mutex::new(None));
        let healthy = Arc::new(AtomicBool::new(true));
        let stream_error: Arc<Mutex<Option<String>>> = Arc::new(Mutex::new(None));

        macro_rules! build_for {
            ($ty:ty) => {
                build_typed_stream::<$ty>(
                    &device,
                    config,
                    channels,
                    sample_rate,
                    initial_clip,
                    initial_volume,
                    Arc::clone(&playing_requested),
                    Arc::clone(&volume_bits),
                    Arc::clone(&pending_clip),
                    Arc::clone(&healthy),
                    Arc::clone(&stream_error),
                )?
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

        Ok(Self {
            playing_requested,
            volume_bits,
            pending_clip,
            healthy,
            stream_error,
            _stream: stream,
        })
    }

    pub fn set_playing(&self, playing: bool) {
        self.playing_requested.store(playing, Ordering::Relaxed);
    }

    pub fn set_volume(&self, volume: f32) {
        self.volume_bits
            .store(volume.clamp(0.0, 1.0).to_bits(), Ordering::Relaxed);
    }

    pub fn set_clip(&self, clip: Arc<AudioClip>) {
        if let Ok(mut guard) = self.pending_clip.lock() {
            *guard = Some(clip);
        }
    }

    pub fn is_healthy(&self) -> bool {
        self.healthy.load(Ordering::Relaxed)
    }

    pub fn take_stream_error(&self) -> Option<String> {
        self.stream_error.lock().ok().and_then(|mut g| g.take())
    }
}

#[allow(clippy::too_many_arguments)]
fn build_typed_stream<T>(
    device: &cpal::Device,
    config: StreamConfig,
    channels: u16,
    sample_rate: u32,
    initial_clip: Arc<AudioClip>,
    initial_volume: f32,
    playing_requested: Arc<AtomicBool>,
    volume_bits: Arc<AtomicU32>,
    pending_clip: Arc<Mutex<Option<Arc<AudioClip>>>>,
    healthy: Arc<AtomicBool>,
    stream_error: Arc<Mutex<Option<String>>>,
) -> Result<Stream, String>
where
    T: SizedSample + FromSample<f32>,
{
    let mut player = LoopPlayer::new(initial_clip, initial_volume);
    let mut scratch: Vec<f32> = Vec::with_capacity(4096);

    let err_slot = Arc::clone(&stream_error);
    let err_fn = move |err: cpal::Error| {
        healthy.store(false, Ordering::Relaxed);
        if let Ok(mut guard) = err_slot.lock() {
            *guard = Some(format!("音声出力でエラーが発生しました: {err}"));
        }
    };

    device
        .build_output_stream(
            config,
            move |data: &mut [T], _: &OutputCallbackInfo| {
                player.set_playing(playing_requested.load(Ordering::Relaxed));
                player.set_volume(f32::from_bits(volume_bits.load(Ordering::Relaxed)));

                if let Ok(mut guard) = pending_clip.try_lock()
                    && let Some(new_clip) = guard.take()
                {
                    player.set_clip(new_clip);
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
            err_fn,
            None,
        )
        .map_err(|err| format!("音声出力ストリームの作成に失敗しました: {err}"))
}
