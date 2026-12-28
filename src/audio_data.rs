use crate::tools::SwitchSoundSetting;
use std::fmt;
use std::fs::File;
use std::io::{Cursor, ErrorKind, Read};
use std::ops::RangeInclusive;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use symphonia::core::codecs::{CodecParameters, audio::AudioDecoderOptions};
use symphonia::core::errors::Error as SymphoniaError;
use symphonia::core::formats::{FormatOptions, TrackType, probe::Hint};
use symphonia::core::io::{MediaSourceStream, MediaSourceStreamOptions};
use symphonia::core::meta::MetadataOptions;

pub const DEFAULT_WAV_BYTES: &[u8] = include_bytes!("../assets/default_draw.wav");
pub const DEFAULT_SWITCH_WAV_BYTES: &[u8] = include_bytes!("../assets/default_switch.wav");

/// 描画音源の長さの上限。
pub const MAX_DRAW_SECONDS: u32 = 60;
/// 切替効果音の長さの上限。
pub const MAX_SWITCH_SECONDS: u32 = 10;
/// 読み込むファイルの大きさの上限。60秒の96kHz・32bit・ステレオWAV（約46MB）が収まる。
const MAX_FILE_BYTES: u64 = 50 * 1024 * 1024;
const SUPPORTED_SAMPLE_RATES: RangeInclusive<u32> = 4_000..=384_000;
const MAX_CHANNELS: u16 = 8;
/// ループの継ぎ目で、末尾を先頭に重ねる長さ。
const LOOP_CROSSFADE_MS: usize = 20;
/// MP3は変換時に前後へ短い無音が付くため、その分だけ上限を超えてもよいことにする。
const MP3_PADDING_FRAMES: usize = 4 * 1152;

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

    /// 末尾を先頭に重ねて、末尾から先頭へ途切れずにつながる音源にする。重ねた分だけ短くなる。
    pub fn with_seamless_loop(mut self) -> Self {
        let ch = usize::from(self.channels);
        let frames = self.frame_count();
        // 短い音源では、重ねる部分が全体の半分を超えないようにする。
        let overlap = (self.sample_rate as usize * LOOP_CROSSFADE_MS / 1000).min(frames / 2);
        let tail_start = (frames - overlap) * ch;
        let (body, tail) = self.samples.split_at_mut(tail_start);
        for (i, (head, tail)) in body
            .chunks_exact_mut(ch)
            .zip(tail.chunks_exact(ch))
            .enumerate()
        {
            let t = i as f32 / overlap as f32;
            for (h, &e) in head.iter_mut().zip(tail) {
                *h = e + (*h - e) * t;
            }
        }
        self.samples.truncate(tail_start);
        self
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
    TooLong { max_seconds: u32 },
    FileTooLarge,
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
            Self::TooLong { max_seconds } => {
                write!(f, "音声ファイルが長すぎます（最大 {max_seconds} 秒まで）")
            }
            Self::FileTooLarge => write!(
                f,
                "音声ファイルが大きすぎます（最大 {}MB まで）",
                MAX_FILE_BYTES / (1024 * 1024)
            ),
        }
    }
}

impl std::error::Error for AudioLoadError {}

pub fn default_audio_clip() -> Arc<AudioClip> {
    Arc::new(
        load_wav_from_bytes(DEFAULT_WAV_BYTES, MAX_DRAW_SECONDS)
            .expect("bundled default_draw.wav must be a valid WAV asset"),
    )
}

pub fn default_switch_clip() -> Arc<AudioClip> {
    Arc::new(
        load_wav_from_bytes(DEFAULT_SWITCH_WAV_BYTES, MAX_SWITCH_SECONDS)
            .expect("bundled default_switch.wav must be a valid WAV asset"),
    )
}

pub fn load_audio_from_path(path: &Path, max_seconds: u32) -> Result<AudioClip, AudioLoadError> {
    enum AudioKind {
        Wav,
        Mp3,
    }

    let kind = match path.extension().and_then(|ext| ext.to_str()) {
        Some(ext) if ext.eq_ignore_ascii_case("wav") => AudioKind::Wav,
        Some(ext) if ext.eq_ignore_ascii_case("mp3") => AudioKind::Mp3,
        _ => return Err(AudioLoadError::UnsupportedExtension(path.to_path_buf())),
    };

    let bytes = read_limited(path)?;

    match kind {
        AudioKind::Wav => load_wav_from_bytes(&bytes, max_seconds),
        AudioKind::Mp3 => load_mp3_from_bytes(bytes, max_seconds),
    }
}

/// 大きすぎるファイルは、上限を超えたところで読むのをやめる。
fn read_limited(path: &Path) -> Result<Vec<u8>, AudioLoadError> {
    let mut bytes = Vec::new();
    File::open(path)
        .and_then(|file| file.take(MAX_FILE_BYTES + 1).read_to_end(&mut bytes))
        .map_err(|err| {
            if err.kind() == ErrorKind::NotFound {
                AudioLoadError::FileNotFound(path.to_path_buf())
            } else {
                AudioLoadError::Io(err.to_string())
            }
        })?;
    if bytes.len() as u64 > MAX_FILE_BYTES {
        return Err(AudioLoadError::FileTooLarge);
    }
    Ok(bytes)
}

fn validate_spec(channels: u16, sample_rate: u32) -> Result<(), AudioLoadError> {
    if (1..=MAX_CHANNELS).contains(&channels) && SUPPORTED_SAMPLE_RATES.contains(&sample_rate) {
        Ok(())
    } else {
        Err(AudioLoadError::InvalidAudio(format!(
            "チャンネル数またはサンプルレートが不正です（{channels}ch / {sample_rate}Hz）"
        )))
    }
}

fn max_frames(sample_rate: u32, max_seconds: u32) -> usize {
    sample_rate as usize * max_seconds as usize
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WavSampleFormat {
    Int,
    Float,
}

struct WavFmt {
    sample_format: WavSampleFormat,
    channels: u16,
    sample_rate: u32,
    bits_per_sample: u16,
}

const WAVE_FORMAT_PCM: u16 = 1;
const WAVE_FORMAT_IEEE_FLOAT: u16 = 3;
const WAVE_FORMAT_EXTENSIBLE: u16 = 0xFFFE;
const KSDATAFORMAT_SUBTYPE_TAIL: [u8; 14] = [
    0x00, 0x00, 0x00, 0x00, 0x10, 0x00, 0x80, 0x00, 0x00, 0xAA, 0x00, 0x38, 0x9B, 0x71,
];

fn parse_wav_fmt(chunk: &[u8]) -> Result<WavFmt, AudioLoadError> {
    if chunk.len() < 16 {
        return Err(AudioLoadError::InvalidAudio(
            "WAV の fmt チャンクが不正です".to_string(),
        ));
    }
    let format_tag = u16::from_le_bytes([chunk[0], chunk[1]]);
    let channels = u16::from_le_bytes([chunk[2], chunk[3]]);
    let sample_rate = u32::from_le_bytes([chunk[4], chunk[5], chunk[6], chunk[7]]);
    let bits_per_sample = u16::from_le_bytes([chunk[14], chunk[15]]);

    let effective_tag = if format_tag == WAVE_FORMAT_EXTENSIBLE {
        if chunk.len() < 40 || chunk[26..40] != KSDATAFORMAT_SUBTYPE_TAIL {
            return Err(AudioLoadError::UnsupportedFormat(
                "未対応の拡張 WAV 形式です".to_string(),
            ));
        }
        u16::from_le_bytes([chunk[24], chunk[25]])
    } else {
        format_tag
    };

    let sample_format = match effective_tag {
        WAVE_FORMAT_PCM => WavSampleFormat::Int,
        WAVE_FORMAT_IEEE_FLOAT => WavSampleFormat::Float,
        other => {
            return Err(AudioLoadError::UnsupportedFormat(format!(
                "format tag {other:#06x} / {bits_per_sample}bit"
            )));
        }
    };

    Ok(WavFmt {
        sample_format,
        channels,
        sample_rate,
        bits_per_sample,
    })
}

pub fn load_wav_from_bytes(bytes: &[u8], max_seconds: u32) -> Result<AudioClip, AudioLoadError> {
    if bytes.len() < 12 || &bytes[0..4] != b"RIFF" || &bytes[8..12] != b"WAVE" {
        return Err(AudioLoadError::InvalidAudio(
            "有効な RIFF/WAVE ヘッダーではありません".to_string(),
        ));
    }

    let mut offset = 12;
    let mut fmt: Option<WavFmt> = None;
    let mut data: Option<&[u8]> = None;

    while offset + 8 <= bytes.len() {
        let chunk_id = &bytes[offset..offset + 4];
        let chunk_size = u32::from_le_bytes([
            bytes[offset + 4],
            bytes[offset + 5],
            bytes[offset + 6],
            bytes[offset + 7],
        ]) as usize;
        offset += 8;

        let Some(chunk_end) = offset.checked_add(chunk_size) else {
            return Err(AudioLoadError::InvalidAudio(
                "WAV チャンクサイズが不正です".to_string(),
            ));
        };
        if chunk_end > bytes.len() {
            return Err(AudioLoadError::InvalidAudio(
                "WAV データが途中で途切れています".to_string(),
            ));
        }
        let chunk_body = &bytes[offset..chunk_end];

        match chunk_id {
            b"fmt " => fmt = Some(parse_wav_fmt(chunk_body)?),
            b"data" => {
                data = Some(chunk_body);
                if fmt.is_some() {
                    break;
                }
            }
            _ => {}
        }

        // RIFF チャンクは 2 バイト境界にパディングされる
        offset = chunk_end.saturating_add(chunk_size & 1);
    }

    let fmt = fmt.ok_or_else(|| {
        AudioLoadError::InvalidAudio("WAV に fmt チャンクが見つかりません".to_string())
    })?;
    let data = data.ok_or_else(|| {
        AudioLoadError::InvalidAudio("WAV に data チャンクが見つかりません".to_string())
    })?;

    validate_spec(fmt.channels, fmt.sample_rate)?;
    let bytes_per_frame = usize::from(fmt.channels) * usize::from((fmt.bits_per_sample / 8).max(1));
    if data.len() / bytes_per_frame > max_frames(fmt.sample_rate, max_seconds) {
        return Err(AudioLoadError::TooLong { max_seconds });
    }

    let samples: Vec<f32> = match (fmt.sample_format, fmt.bits_per_sample) {
        (WavSampleFormat::Int, 8) => data
            .iter()
            .map(|&v| ((f32::from(v) - 128.0) / 128.0).clamp(-1.0, 1.0))
            .collect(),
        (WavSampleFormat::Int, 16) => data
            .as_chunks::<2>()
            .0
            .iter()
            .map(|&b| {
                let v = i16::from_le_bytes(b);
                (f32::from(v) / 32_768.0).clamp(-1.0, 1.0)
            })
            .collect(),
        (WavSampleFormat::Int, 24) => data
            .as_chunks::<3>()
            .0
            .iter()
            .map(|&b| {
                let sign = if b[2] & 0x80 != 0 { 0xFF } else { 0x00 };
                let v = i32::from_le_bytes([b[0], b[1], b[2], sign]);
                (v as f32 / 8_388_608.0).clamp(-1.0, 1.0)
            })
            .collect(),
        (WavSampleFormat::Int, 32) => data
            .as_chunks::<4>()
            .0
            .iter()
            .map(|&b| {
                let v = i32::from_le_bytes(b);
                (v as f32 / 2_147_483_648.0).clamp(-1.0, 1.0)
            })
            .collect(),
        (WavSampleFormat::Float, 32) => data
            .as_chunks::<4>()
            .0
            .iter()
            .map(|&b| {
                let v = f32::from_le_bytes(b);
                if v.is_finite() {
                    v.clamp(-1.0, 1.0)
                } else {
                    0.0
                }
            })
            .collect(),
        (sample_fmt, bits) => {
            return Err(AudioLoadError::UnsupportedFormat(format!(
                "{sample_fmt:?} / {bits}bit"
            )));
        }
    };

    AudioClip::from_interleaved(samples, fmt.channels, fmt.sample_rate)
}

pub fn load_mp3_from_bytes(bytes: Vec<u8>, max_seconds: u32) -> Result<AudioClip, AudioLoadError> {
    let cursor = Cursor::new(bytes);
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
                    validate_spec(ch, rate)?;
                    detected_channels = Some(ch);
                    detected_rate = Some(rate);
                }

                let start = samples.len();
                if (start + n) / usize::from(ch)
                    > max_frames(rate, max_seconds) + MP3_PADDING_FRAMES
                {
                    return Err(AudioLoadError::TooLong { max_seconds });
                }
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
        Some(path) => match load_audio_from_path(path, MAX_DRAW_SECONDS) {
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

/// 操作ウィンドウへドロップされたファイルのうち、音源として登録するもの。登録できないときは理由を返す。
pub fn single_dropped_audio_file(paths: &[PathBuf]) -> Result<&Path, String> {
    match paths {
        [path] if has_supported_extension(path) => Ok(path),
        [path] => Err(AudioLoadError::UnsupportedExtension(path.clone()).to_string()),
        _ => Err(
            "一度に登録できる音源は 1 つだけです。1 つだけ選んでドロップしてください".to_string(),
        ),
    }
}

fn has_supported_extension(path: &Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .is_some_and(|ext| ext.eq_ignore_ascii_case("wav") || ext.eq_ignore_ascii_case("mp3"))
}

/// 外部の描画音源を読み込み、ループ再生に使える形にする。
pub fn load_draw_loop(path: &Path) -> Result<AudioClip, AudioLoadError> {
    load_audio_from_path(path, MAX_DRAW_SECONDS).map(AudioClip::with_seamless_loop)
}

/// 描画音源を読み込み、ループ再生に使える形にする。同梱の標準音源は、初めからつながっている。
pub fn resolve_draw_loop(custom_path: Option<&Path>) -> ResolvedAudio {
    let mut resolved = resolve_audio_source(custom_path);
    if resolved.active_custom_path.is_some() {
        resolved.clip = Arc::new(Arc::unwrap_or_clone(resolved.clip).with_seamless_loop());
    }
    resolved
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
        SwitchSoundSetting::Custom(path) => match load_audio_from_path(path, MAX_SWITCH_SECONDS) {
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
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn unique_temp_file(name: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .expect("system time")
            .as_nanos();
        std::env::temp_dir().join(format!("draw-sound-player-{nanos}-{name}"))
    }

    fn write_test_wav(
        path: &Path,
        format_tag: u16,
        channels: u16,
        sample_rate: u32,
        bits_per_sample: u16,
        data: &[u8],
    ) {
        let block_align = channels * (bits_per_sample / 8);
        let byte_rate = sample_rate * u32::from(block_align);
        let data_size = u32::try_from(data.len()).expect("data size fits u32");
        let riff_size = 36 + data_size;

        let mut buf = Vec::with_capacity(44 + data.len());
        buf.extend_from_slice(b"RIFF");
        buf.extend_from_slice(&riff_size.to_le_bytes());
        buf.extend_from_slice(b"WAVE");
        buf.extend_from_slice(b"fmt ");
        buf.extend_from_slice(&16_u32.to_le_bytes());
        buf.extend_from_slice(&format_tag.to_le_bytes());
        buf.extend_from_slice(&channels.to_le_bytes());
        buf.extend_from_slice(&sample_rate.to_le_bytes());
        buf.extend_from_slice(&byte_rate.to_le_bytes());
        buf.extend_from_slice(&block_align.to_le_bytes());
        buf.extend_from_slice(&bits_per_sample.to_le_bytes());
        buf.extend_from_slice(b"data");
        buf.extend_from_slice(&data_size.to_le_bytes());
        buf.extend_from_slice(data);
        fs::write(path, buf).expect("write test wav");
    }

    fn write_test_wav_i16(path: &Path, channels: u16, sample_rate: u32, samples: &[i16]) {
        let mut data = Vec::with_capacity(samples.len() * 2);
        for &s in samples {
            data.extend_from_slice(&s.to_le_bytes());
        }
        write_test_wav(path, WAVE_FORMAT_PCM, channels, sample_rate, 16, &data);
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
        let mut data = Vec::new();
        for s in [0.25_f32, -0.75_f32, 1.5_f32, f32::NAN] {
            data.extend_from_slice(&s.to_le_bytes());
        }
        write_test_wav(&path, WAVE_FORMAT_IEEE_FLOAT, 2, 44_100, 32, &data);

        let clip = load_audio_from_path(&path, MAX_DRAW_SECONDS).expect("load float wav");
        assert_eq!(clip.frame_count(), 2);
        assert_eq!(clip.stereo_frame(0), (0.25, -0.75));
        assert_eq!(clip.stereo_frame(1), (1.0, 0.0));

        let _ = fs::remove_file(&path);
    }

    fn load_silent_wav(
        channels: u16,
        sample_rate: u32,
        frames: usize,
    ) -> Result<AudioClip, AudioLoadError> {
        let path = unique_temp_file(&format!("silent-{channels}-{sample_rate}-{frames}.wav"));
        write_test_wav(
            &path,
            WAVE_FORMAT_PCM,
            channels,
            sample_rate,
            8,
            &vec![128; frames * usize::from(channels)],
        );
        let result = load_audio_from_path(&path, 60);
        let _ = fs::remove_file(&path);
        result
    }

    #[test]
    fn wav_longer_than_limit_is_rejected() {
        let clip = load_silent_wav(2, 8_000, 60 * 8_000).expect("exactly 60 seconds");
        assert_eq!(clip.frame_count(), 60 * 8_000);
        assert!(matches!(
            load_silent_wav(2, 8_000, 60 * 8_000 + 1),
            Err(AudioLoadError::TooLong { max_seconds: 60 })
        ));
    }

    #[test]
    fn mp3_longer_than_limit_is_rejected() {
        // 1フレームは1152サンプル。44100Hzの10秒は約383フレーム。
        let frame = &minimal_valid_mp3_bytes(false)[..417];
        assert!(load_mp3_from_bytes(frame.repeat(384), 10).is_ok());
        assert_eq!(
            load_mp3_from_bytes(frame.repeat(500), 10).err(),
            Some(AudioLoadError::TooLong { max_seconds: 10 })
        );
    }

    #[test]
    fn draw_sound_and_switch_sound_have_their_own_limits() {
        let path = unique_temp_file("11-seconds.wav");
        write_test_wav(&path, WAVE_FORMAT_PCM, 1, 8_000, 8, &vec![128; 11 * 8_000]);

        assert!(!resolve_audio_source(Some(&path)).fell_back_to_default);
        let switch = resolve_switch_sound(&SwitchSoundSetting::Custom(path.clone()));
        assert!(switch.fell_back_to_default);
        assert!(
            switch
                .error_message
                .is_some_and(|m| m.contains("最大 10 秒まで"))
        );
        let _ = fs::remove_file(&path);
    }

    #[test]
    fn too_large_file_is_rejected() {
        let path = unique_temp_file("large.wav");
        let file = File::create(&path).expect("create");
        file.set_len(MAX_FILE_BYTES + 1).expect("set_len");
        assert_eq!(
            load_audio_from_path(&path, 60).err(),
            Some(AudioLoadError::FileTooLarge)
        );
        file.set_len(MAX_FILE_BYTES).expect("set_len");
        assert_ne!(
            load_audio_from_path(&path, 60).err(),
            Some(AudioLoadError::FileTooLarge)
        );
        drop(file);
        let _ = fs::remove_file(&path);
    }

    #[test]
    fn abnormal_wav_headers_are_rejected() {
        for (channels, sample_rate) in [(0, 44_100), (9, 44_100), (1, 0), (1, 3_999), (1, u32::MAX)]
        {
            let wav = |chunk_size: u32| {
                let mut wav = b"RIFF\0\0\0\0WAVEfmt \x10\0\0\0\x01\0".to_vec();
                wav.extend_from_slice(&u16::to_le_bytes(channels));
                wav.extend_from_slice(&u32::to_le_bytes(sample_rate));
                wav.extend_from_slice(&[0, 0, 0, 0, 2, 0, 16, 0]);
                wav.extend_from_slice(b"data");
                wav.extend_from_slice(&chunk_size.to_le_bytes());
                wav.extend_from_slice(&[0; 32]);
                wav
            };
            for chunk_size in [32, u32::MAX] {
                assert!(matches!(
                    load_wav_from_bytes(&wav(chunk_size), 60),
                    Err(AudioLoadError::InvalidAudio(_))
                ));
            }
        }
    }

    fn mono_clip(samples: Vec<f32>, sample_rate: u32) -> AudioClip {
        AudioClip::from_interleaved(samples, 1, sample_rate).expect("clip")
    }

    /// 末尾から先頭への折り返しも含めた、隣り合うフレームの差の最大値。
    fn largest_step(clip: &AudioClip) -> f32 {
        (0..clip.frame_count())
            .map(|i| (clip.stereo_frame(i + 1).0 - clip.stereo_frame(i).0).abs())
            .fold(0.0, f32::max)
    }

    #[test]
    fn seam_of_a_cut_off_sound_becomes_continuous() {
        // -0.9から0.9まで上がり続ける音。そのままつなぐと、折り返しで1.8の段差ができる。
        let ramp: Vec<f32> = (0..1000).map(|i| -0.9 + 1.8 * i as f32 / 999.0).collect();
        let original = mono_clip(ramp, 10_000);
        assert!(largest_step(&original) > 1.7);

        // 20ms = 200フレームかけて1.8を戻すので、1フレームあたり約0.009。
        let looped = original.with_seamless_loop();
        assert_eq!(looped.frame_count(), 800);
        assert!(largest_step(&looped) < 0.02);
    }

    #[test]
    fn seamless_loop_keeps_channels_apart_and_the_middle_untouched() {
        let samples: Vec<f32> = (0..1000)
            .flat_map(|i| [i as f32 / 1000.0, -i as f32 / 1000.0])
            .collect();
        let clip = AudioClip::from_interleaved(samples, 2, 10_000).expect("clip");
        let looped = clip.clone().with_seamless_loop();
        for i in 0..looped.frame_count() {
            let (l, r) = looped.stereo_frame(i);
            assert!((l + r).abs() < 1e-6);
            if i >= 200 {
                assert_eq!((l, r), clip.stereo_frame(i));
            }
        }
    }

    #[test]
    fn very_short_sounds_can_be_looped() {
        for frames in 1..=64 {
            let looped = mono_clip(vec![0.5; frames], 44_100).with_seamless_loop();
            assert_eq!(looped.frame_count(), frames - frames / 2);
            assert!((0..looped.frame_count()).all(|i| looped.stereo_frame(i) == (0.5, 0.5)));
        }
    }

    #[test]
    fn only_custom_draw_sound_is_processed_for_looping() {
        let default = resolve_draw_loop(None);
        assert_eq!(
            default.clip.frame_count(),
            default_audio_clip().frame_count()
        );

        let missing = resolve_draw_loop(Some(Path::new("does-not-exist.wav")));
        assert!(missing.fell_back_to_default);
        assert!(missing.error_message.is_some());
    }

    #[test]
    fn bundled_draw_sound_has_no_jump_at_the_seam() {
        let clip = default_audio_clip();
        let last = clip.frame_count() - 1;
        let seam = (clip.stereo_frame(0).0 - clip.stereo_frame(last).0).abs();
        let inside = (0..last)
            .map(|i| (clip.stereo_frame(i + 1).0 - clip.stereo_frame(i).0).abs())
            .fold(0.0, f32::max);
        assert!(seam <= inside, "seam={seam}, inside={inside}");
    }

    #[test]
    fn single_audio_file_can_be_dropped() {
        for name in [
            r"C:\音源\鉛筆 1.wav",
            "a.WAV",
            "a.mp3",
            "a.Mp3",
            "v1.0 final.wav",
        ] {
            let paths = [PathBuf::from(name)];
            assert_eq!(single_dropped_audio_file(&paths), Ok(Path::new(name)));
        }
    }

    #[test]
    fn unsupported_or_multiple_dropped_files_are_refused_with_reason() {
        for name in ["a.ogg", "a.wav.txt", "folder", ".wav", ""] {
            let err = single_dropped_audio_file(&[PathBuf::from(name)]).expect_err(name);
            assert!(err.contains("WAV"), "{err}");
        }
        let wavs = [PathBuf::from("a.wav"), PathBuf::from("b.wav")];
        let err = single_dropped_audio_file(&wavs).expect_err("multiple");
        assert!(err.contains("1 つだけ"));
        assert!(single_dropped_audio_file(&[]).is_err());
    }
}
