use crate::tools::SwitchSoundSetting;
use hound::{SampleFormat, WavReader};
use std::fmt;
use std::fs;
use std::io::{Cursor, ErrorKind};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use symphonia::core::codecs::{CodecParameters, audio::AudioDecoderOptions};
use symphonia::core::errors::Error as SymphoniaError;
use symphonia::core::formats::{FormatOptions, TrackType, probe::Hint};
use symphonia::core::io::{MediaSourceStream, MediaSourceStreamOptions};
use symphonia::core::meta::MetadataOptions;

pub const DEFAULT_WAV_BYTES: &[u8] = include_bytes!("../assets/default_draw.wav");
pub const DEFAULT_SWITCH_WAV_BYTES: &[u8] = include_bytes!("../assets/default_switch.wav");

#[derive(Debug, Clone)]
pub struct AudioClip {
    samples: Vec<f32>,
    channels: u16,
    sample_rate: u32,
}

impl AudioClip {
    pub fn from_interleaved(
        samples: Vec<f32>,
        channels: u16,
        sample_rate: u32,
    ) -> Result<Self, AudioLoadError> {
        if channels == 0 || sample_rate == 0 {
            return Err(AudioLoadError::InvalidAudio(
                "チャンネル数またはサンプルレートが 0 です".to_string(),
            ));
        }
        let ch = usize::from(channels);
        if samples.len() < ch {
            return Err(AudioLoadError::EmptyAudio);
        }
        let usable_len = (samples.len() / ch) * ch;
        let mut trimmed = samples;
        trimmed.truncate(usable_len);
        Ok(Self {
            samples: trimmed,
            channels,
            sample_rate,
        })
    }

    pub fn channels(&self) -> u16 {
        self.channels
    }

    pub fn sample_rate(&self) -> u32 {
        self.sample_rate
    }

    pub fn frame_count(&self) -> usize {
        self.samples.len() / usize::from(self.channels)
    }

    pub fn stereo_frame(&self, frame_index: usize) -> (f32, f32) {
        let ch = usize::from(self.channels);
        let idx = (frame_index % self.frame_count()) * ch;
        if ch == 1 {
            let s = self.samples[idx];
            (s, s)
        } else {
            (self.samples[idx], self.samples[idx + 1])
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AudioLoadError {
    FileNotFound(PathBuf),
    UnsupportedExtension(PathBuf),
    Io(String),
    InvalidAudio(String),
    UnsupportedFormat(String),
    EmptyAudio,
}

impl fmt::Display for AudioLoadError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::FileNotFound(path) => {
                write!(f, "音源ファイルが見つかりません: {}", path.display())
            }
            Self::UnsupportedExtension(path) => write!(
                f,
                "WAV または MP3 形式（.wav / .mp3）のみ対応しています: {}",
                path.display()
            ),
            Self::Io(msg) => write!(f, "音源ファイルを読み込めませんでした: {msg}"),
            Self::InvalidAudio(msg) => write!(f, "音声ファイルの読み込みに失敗しました: {msg}"),
            Self::UnsupportedFormat(msg) => {
                write!(f, "非対応の音声形式です: {msg}")
            }
            Self::EmptyAudio => write!(f, "音声データが空のファイルです"),
        }
    }
}

impl std::error::Error for AudioLoadError {}

pub fn default_audio_clip() -> Arc<AudioClip> {
    Arc::new(
        load_wav_from_bytes(DEFAULT_WAV_BYTES)
            .expect("bundled default_draw.wav must be a valid WAV asset"),
    )
}

pub fn default_switch_clip() -> Arc<AudioClip> {
    Arc::new(
        load_wav_from_bytes(DEFAULT_SWITCH_WAV_BYTES)
            .expect("bundled default_switch.wav must be a valid WAV asset"),
    )
}

pub fn load_audio_from_path(path: &Path) -> Result<AudioClip, AudioLoadError> {
    enum AudioKind {
        Wav,
        Mp3,
    }

    let kind = match path.extension().and_then(|ext| ext.to_str()) {
        Some(ext) if ext.eq_ignore_ascii_case("wav") => AudioKind::Wav,
        Some(ext) if ext.eq_ignore_ascii_case("mp3") => AudioKind::Mp3,
        _ => return Err(AudioLoadError::UnsupportedExtension(path.to_path_buf())),
    };

    let bytes = fs::read(path).map_err(|err| {
        if err.kind() == ErrorKind::NotFound {
            AudioLoadError::FileNotFound(path.to_path_buf())
        } else {
            AudioLoadError::Io(err.to_string())
        }
    })?;

    match kind {
        AudioKind::Wav => load_wav_from_bytes(&bytes),
        AudioKind::Mp3 => load_mp3_from_bytes(&bytes),
    }
}

pub fn load_wav_from_bytes(bytes: &[u8]) -> Result<AudioClip, AudioLoadError> {
    let mut reader = WavReader::new(Cursor::new(bytes))
        .map_err(|err| AudioLoadError::InvalidAudio(err.to_string()))?;
    let spec = reader.spec();

    if spec.channels == 0 || spec.sample_rate == 0 {
        return Err(AudioLoadError::InvalidAudio(
            "チャンネル数またはサンプルレートが不正です".to_string(),
        ));
    }

    let samples: Vec<f32> = match (spec.sample_format, spec.bits_per_sample) {
        (SampleFormat::Int, 8) => reader
            .samples::<i8>()
            .map(|s| {
                s.map(|v| (f32::from(v) / 128.0).clamp(-1.0, 1.0))
                    .map_err(|err| AudioLoadError::InvalidAudio(err.to_string()))
            })
            .collect::<Result<Vec<_>, _>>()?,
        (SampleFormat::Int, 16) => reader
            .samples::<i16>()
            .map(|s| {
                s.map(|v| (f32::from(v) / 32_768.0).clamp(-1.0, 1.0))
                    .map_err(|err| AudioLoadError::InvalidAudio(err.to_string()))
            })
            .collect::<Result<Vec<_>, _>>()?,
        (SampleFormat::Int, 24) => reader
            .samples::<i32>()
            .map(|s| {
                s.map(|v| (v as f32 / 8_388_608.0).clamp(-1.0, 1.0))
                    .map_err(|err| AudioLoadError::InvalidAudio(err.to_string()))
            })
            .collect::<Result<Vec<_>, _>>()?,
        (SampleFormat::Int, 32) => reader
            .samples::<i32>()
            .map(|s| {
                s.map(|v| (v as f32 / 2_147_483_648.0).clamp(-1.0, 1.0))
                    .map_err(|err| AudioLoadError::InvalidAudio(err.to_string()))
            })
            .collect::<Result<Vec<_>, _>>()?,
        (SampleFormat::Float, 32) => reader
            .samples::<f32>()
            .map(|s| {
                s.map(|v| {
                    if v.is_finite() {
                        v.clamp(-1.0, 1.0)
                    } else {
                        0.0
                    }
                })
                .map_err(|err| AudioLoadError::InvalidAudio(err.to_string()))
            })
            .collect::<Result<Vec<_>, _>>()?,
        (fmt, bits) => {
            return Err(AudioLoadError::UnsupportedFormat(format!(
                "{fmt:?} / {bits}bit"
            )));
        }
    };

    AudioClip::from_interleaved(samples, spec.channels, spec.sample_rate)
}

pub fn load_mp3_from_bytes(bytes: &[u8]) -> Result<AudioClip, AudioLoadError> {
    let cursor = Cursor::new(bytes.to_vec());
    let mss = MediaSourceStream::new(Box::new(cursor), MediaSourceStreamOptions::default());

    let mut hint = Hint::new();
    hint.with_extension("mp3");

    let mut format = symphonia::default::get_probe()
        .probe(
            &hint,
            mss,
            FormatOptions::default(),
            MetadataOptions::default(),
        )
        .map_err(|err| AudioLoadError::InvalidAudio(err.to_string()))?;

    let track = format
        .default_track(TrackType::Audio)
        .ok_or_else(|| AudioLoadError::InvalidAudio("音声トラックが見つかりません".to_string()))?;
    let track_id = track.id;
    let audio_params = match &track.codec_params {
        Some(CodecParameters::Audio(params)) => params.clone(),
        _ => {
            return Err(AudioLoadError::InvalidAudio(
                "音声コーデック情報を取得できませんでした".to_string(),
            ));
        }
    };

    let mut decoder = symphonia::default::get_codecs()
        .make_audio_decoder(&audio_params, &AudioDecoderOptions::default())
        .map_err(|err| AudioLoadError::UnsupportedFormat(err.to_string()))?;

    let mut samples: Vec<f32> = Vec::new();
    let mut detected_channels: Option<u16> = None;
    let mut detected_rate: Option<u32> = None;

    loop {
        let packet = match format.next_packet() {
            Ok(Some(packet)) => packet,
            Ok(None) => break,
            Err(SymphoniaError::IoError(err)) if err.kind() == ErrorKind::UnexpectedEof => break,
            Err(err) => return Err(AudioLoadError::InvalidAudio(err.to_string())),
        };

        if packet.track_id != track_id {
            continue;
        }

        match decoder.decode(&packet) {
            Ok(decoded) => {
                let n = decoded.samples_interleaved();
                if n == 0 {
                    continue;
                }
                let spec = decoded.spec();
                let ch = u16::try_from(spec.channels().count()).map_err(|_| {
                    AudioLoadError::UnsupportedFormat("チャンネル数が不正です".to_string())
                })?;
                let rate = spec.rate();

                if let (Some(prev_ch), Some(prev_rate)) = (detected_channels, detected_rate) {
                    if prev_ch != ch || prev_rate != rate {
                        return Err(AudioLoadError::UnsupportedFormat(
                            "途中で形式が変わる MP3 には対応していません".to_string(),
                        ));
                    }
                } else {
                    detected_channels = Some(ch);
                    detected_rate = Some(rate);
                }

                let start = samples.len();
                samples.resize(start + n, 0.0);
                decoded.copy_to_slice_interleaved::<f32, _>(&mut samples[start..]);
                for s in &mut samples[start..] {
                    *s = if s.is_finite() {
                        s.clamp(-1.0, 1.0)
                    } else {
                        0.0
                    };
                }
            }
            Err(SymphoniaError::DecodeError(_)) => continue,
            Err(err) => return Err(AudioLoadError::InvalidAudio(err.to_string())),
        }
    }

    let (Some(channels), Some(sample_rate)) = (detected_channels, detected_rate) else {
        return Err(AudioLoadError::EmptyAudio);
    };

    AudioClip::from_interleaved(samples, channels, sample_rate)
}

#[derive(Debug, Clone)]
pub struct ResolvedAudio {
    pub clip: Arc<AudioClip>,
    pub active_custom_path: Option<PathBuf>,
    pub error_message: Option<String>,
    pub fell_back_to_default: bool,
}

pub fn resolve_audio_source(custom_path: Option<&Path>) -> ResolvedAudio {
    match custom_path {
        None => ResolvedAudio {
            clip: default_audio_clip(),
            active_custom_path: None,
            error_message: None,
            fell_back_to_default: false,
        },
        Some(path) => match load_audio_from_path(path) {
            Ok(clip) => ResolvedAudio {
                clip: Arc::new(clip),
                active_custom_path: Some(path.to_path_buf()),
                error_message: None,
                fell_back_to_default: false,
            },
            Err(err) => ResolvedAudio {
                clip: default_audio_clip(),
                active_custom_path: None,
                error_message: Some(format!("{err}。標準音源に戻しました。")),
                fell_back_to_default: true,
            },
        },
    }
}

#[derive(Debug, Clone)]
pub struct ResolvedSwitchSound {
    pub clip: Option<Arc<AudioClip>>,
    pub effective_setting: SwitchSoundSetting,
    pub error_message: Option<String>,
    pub fell_back_to_default: bool,
}

pub fn resolve_switch_sound(setting: &SwitchSoundSetting) -> ResolvedSwitchSound {
    match setting {
        SwitchSoundSetting::None => ResolvedSwitchSound {
            clip: None,
            effective_setting: SwitchSoundSetting::None,
            error_message: None,
            fell_back_to_default: false,
        },
        SwitchSoundSetting::Default => ResolvedSwitchSound {
            clip: Some(default_switch_clip()),
            effective_setting: SwitchSoundSetting::Default,
            error_message: None,
            fell_back_to_default: false,
        },
        SwitchSoundSetting::Custom(path) => match load_audio_from_path(path) {
            Ok(clip) => ResolvedSwitchSound {
                clip: Some(Arc::new(clip)),
                effective_setting: SwitchSoundSetting::Custom(path.clone()),
                error_message: None,
                fell_back_to_default: false,
            },
            Err(err) => ResolvedSwitchSound {
                clip: Some(default_switch_clip()),
                effective_setting: SwitchSoundSetting::Default,
                error_message: Some(format!("{err}。標準効果音に戻しました。")),
                fell_back_to_default: true,
            },
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hound::{WavSpec, WavWriter};
    use std::time::{SystemTime, UNIX_EPOCH};

    fn unique_temp_file(name: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("system time")
            .as_nanos();
        std::env::temp_dir().join(format!("draw-sound-player-{nanos}-{name}"))
    }

    fn write_test_wav_i16(path: &Path, channels: u16, sample_rate: u32, samples: &[i16]) {
        let spec = WavSpec {
            channels,
            sample_rate,
            bits_per_sample: 16,
            sample_format: SampleFormat::Int,
        };
        let mut writer = WavWriter::create(path, spec).expect("create wav");
        for &s in samples {
            writer.write_sample(s).expect("write sample");
        }
        writer.finalize().expect("finalize wav");
    }

    /// 最小限の有効な MPEG1 Layer III フレーム（44100Hz / モノラル / 128kbps / 417 bytes × 2）を生成する。
    fn minimal_valid_mp3_bytes(with_id3v2_header: bool) -> Vec<u8> {
        let mut data = Vec::new();
        if with_id3v2_header {
            // 10 バイトの空 ID3v2.3 ヘッダー
            data.extend_from_slice(b"ID3\x03\x00\x00\x00\x00\x00\x00");
        }
        // MPEG1 (11), Layer III (01), no CRC (1) => 0xFF, 0xFB
        // 128 kbps (1001), 44100 Hz (00), padding=0, private=0 => 0x90
        // Mono (11), mode_ext=00, copyright=0, original=1, emphasis=00 => 0xC4
        // Frame size = floor(144 * 128000 / 44100) = 417 bytes
        for _ in 0..2 {
            data.extend_from_slice(&[0xFF, 0xFB, 0x90, 0xC4]);
            data.resize(data.len() + 413, 0x00);
        }
        data
    }

    #[test]
    fn bundled_default_wav_loads_successfully() {
        let clip = default_audio_clip();
        assert_eq!(clip.channels(), 1);
        assert_eq!(clip.sample_rate(), 44_100);
        assert!(clip.frame_count() > 44_100);

        let switch_clip = default_switch_clip();
        assert_eq!(switch_clip.channels(), 1);
        assert_eq!(switch_clip.sample_rate(), 44_100);
        assert!(switch_clip.frame_count() > 0);
    }

    #[test]
    fn switch_sound_resolution_handles_none_default_mp3_and_fallback() {
        let none = resolve_switch_sound(&SwitchSoundSetting::None);
        assert!(none.clip.is_none());
        assert!(!none.fell_back_to_default);

        let def = resolve_switch_sound(&SwitchSoundSetting::Default);
        assert!(def.clip.is_some());
        assert!(!def.fell_back_to_default);

        let mp3_path = unique_temp_file("valid_switch.mp3");
        fs::write(&mp3_path, minimal_valid_mp3_bytes(true)).expect("write mp3");
        let custom_mp3 = resolve_switch_sound(&SwitchSoundSetting::Custom(mp3_path.clone()));
        assert!(!custom_mp3.fell_back_to_default);
        assert!(custom_mp3.error_message.is_none());
        assert!(custom_mp3.clip.is_some());
        let _ = fs::remove_file(&mp3_path);

        let missing_path = unique_temp_file("missing_switch.wav");
        let fallback = resolve_switch_sound(&SwitchSoundSetting::Custom(missing_path));
        assert!(fallback.fell_back_to_default);
        assert!(fallback.clip.is_some());
        assert_eq!(fallback.effective_setting, SwitchSoundSetting::Default);
        assert!(fallback.error_message.is_some());
    }

    #[test]
    fn valid_custom_wav_is_loaded_and_normalized() {
        let path = unique_temp_file("valid.wav");
        write_test_wav_i16(&path, 2, 48_000, &[16_384, -16_384, 0, 32_767]);

        let resolved = resolve_audio_source(Some(&path));
        assert!(!resolved.fell_back_to_default);
        assert!(resolved.error_message.is_none());
        assert_eq!(resolved.active_custom_path.as_deref(), Some(path.as_path()));
        assert_eq!(resolved.clip.channels(), 2);
        assert_eq!(resolved.clip.sample_rate(), 48_000);
        assert_eq!(resolved.clip.frame_count(), 2);

        let (l0, r0) = resolved.clip.stereo_frame(0);
        assert!((l0 - 0.5).abs() < 1e-4);
        assert!((r0 + 0.5).abs() < 1e-4);

        let _ = fs::remove_file(&path);
    }

    #[test]
    fn valid_custom_mp3_with_and_without_id3_is_loaded() {
        for (label, with_id3) in [("plain.mp3", false), ("id3.mp3", true)] {
            let path = unique_temp_file(label);
            fs::write(&path, minimal_valid_mp3_bytes(with_id3)).expect("write mp3");

            let resolved = resolve_audio_source(Some(&path));
            assert!(!resolved.fell_back_to_default, "failed for {label}");
            assert!(resolved.error_message.is_none());
            assert_eq!(resolved.active_custom_path.as_deref(), Some(path.as_path()));
            assert_eq!(resolved.clip.channels(), 1);
            assert_eq!(resolved.clip.sample_rate(), 44_100);
            assert_eq!(resolved.clip.frame_count(), 1152 * 2);

            let _ = fs::remove_file(&path);
        }
    }

    #[test]
    fn corrupted_mp3_falls_back_to_default_with_error() {
        let path = unique_temp_file("corrupt.mp3");
        fs::write(&path, b"not a valid mp3 stream").expect("write");

        let resolved = resolve_audio_source(Some(&path));
        assert!(resolved.fell_back_to_default);
        assert!(resolved.active_custom_path.is_none());
        assert!(resolved.error_message.is_some());

        let _ = fs::remove_file(&path);
    }

    #[test]
    fn missing_custom_wav_falls_back_to_default_with_error() {
        let path = unique_temp_file("missing.wav");
        let resolved = resolve_audio_source(Some(&path));
        assert!(resolved.fell_back_to_default);
        assert!(resolved.active_custom_path.is_none());
        assert!(resolved.error_message.is_some());
        assert!(resolved.clip.frame_count() > 0);
    }

    #[test]
    fn unsupported_extension_is_rejected_and_falls_back_to_default() {
        let path = unique_temp_file("audio.ogg");
        fs::write(&path, b"OggS...").expect("write");

        let resolved = resolve_audio_source(Some(&path));
        assert!(resolved.fell_back_to_default);
        assert!(resolved.active_custom_path.is_none());
        assert!(
            resolved
                .error_message
                .as_deref()
                .is_some_and(|m| m.contains("WAV") && m.contains("MP3"))
        );

        let _ = fs::remove_file(&path);
    }

    #[test]
    fn corrupted_wav_falls_back_to_default_with_error() {
        let path = unique_temp_file("corrupt.wav");
        fs::write(&path, b"RIFFbroken_header").expect("write");

        let resolved = resolve_audio_source(Some(&path));
        assert!(resolved.fell_back_to_default);
        assert!(resolved.active_custom_path.is_none());
        assert!(resolved.error_message.is_some());

        let _ = fs::remove_file(&path);
    }

    #[test]
    fn empty_wav_falls_back_to_default_with_error() {
        let path = unique_temp_file("empty.wav");
        write_test_wav_i16(&path, 1, 44_100, &[]);

        let resolved = resolve_audio_source(Some(&path));
        assert!(resolved.fell_back_to_default);
        assert!(resolved.active_custom_path.is_none());
        assert!(resolved.error_message.is_some());

        let _ = fs::remove_file(&path);
    }

    #[test]
    fn float32_stereo_wav_is_decoded_and_clamped() {
        let path = unique_temp_file("float32.wav");
        let spec = WavSpec {
            channels: 2,
            sample_rate: 44_100,
            bits_per_sample: 32,
            sample_format: SampleFormat::Float,
        };
        let mut writer = WavWriter::create(&path, spec).expect("create float wav");
        for s in [0.25_f32, -0.75_f32, 1.5_f32, f32::NAN] {
            writer.write_sample(s).expect("write float");
        }
        writer.finalize().expect("finalize");

        let clip = load_audio_from_path(&path).expect("load float wav");
        assert_eq!(clip.frame_count(), 2);
        assert_eq!(clip.stereo_frame(0), (0.25, -0.75));
        assert_eq!(clip.stereo_frame(1), (1.0, 0.0));

        let _ = fs::remove_file(&path);
    }
}
