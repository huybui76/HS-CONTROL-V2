//! Decoding an audio file into memory.
//!
//! A show needs every note ready before the first cue: reading from disk mid-show risks a
//! late cue, and a missing file must be found at load time, not at showtime. Files are
//! therefore decoded fully, converted to f32, and resampled to the output device's rate
//! once, when the project is opened.
//!
//! Memory: one hour of 48 kHz stereo f32 is about 1.4 GB, so callers should keep an eye on
//! the total and the UI warns above a threshold. Nothing is streamed.

use std::io::Cursor;

use symphonia::core::codecs::CodecParameters;
use symphonia::core::formats::probe::Hint;
use symphonia::core::formats::{FormatOptions, TrackType};
use symphonia::core::io::{MediaSourceStream, MediaSourceStreamOptions};
use symphonia::core::meta::MetadataOptions;
use symphonia::default;

use crate::error::AudioError;
use crate::resample;

/// A fully decoded, device-ready audio file.
#[derive(Debug, Clone, PartialEq)]
pub struct DecodedAudio {
    pub rate: u32,
    pub channels: usize,
    /// Interleaved, one plane after another within each frame.
    pub samples: Vec<f32>,
}

impl DecodedAudio {
    pub fn frames(&self) -> usize {
        self.samples.len().checked_div(self.channels).unwrap_or(0)
    }

    pub fn duration_nanos(&self) -> i64 {
        if self.rate == 0 {
            return 0;
        }
        let secs = self.frames() as i128 * 1_000_000_000 / i128::from(self.rate);
        i64::try_from(secs).unwrap_or(i64::MAX)
    }

    /// A sub-range in frames, as a new buffer. Out-of-range ends are clamped.
    pub fn frames_slice(&self, start: usize, len: usize) -> &[f32] {
        let ch = self.channels.max(1);
        let frames = self.frames();
        let start = start.min(frames);
        let end = start.saturating_add(len).min(frames);
        &self.samples[start * ch..end * ch]
    }
}

/// Something with a name, for the error messages.
#[derive(Debug, Clone, Copy)]
pub struct Source<'a> {
    pub name: &'a str,
    /// File extension, used as a hint for the container format.
    pub ext: &'a str,
}

impl<'a> Source<'a> {
    pub fn new(name: &'a str, ext: &'a str) -> Self {
        Self { name, ext }
    }
}

/// Decode `bytes` and resample to `target_rate`. `None` keeps the file's own rate.
///
/// The result is always f32 interleaved with the file's channel count and the requested
/// rate, so the mixer can be written against one format.
pub fn decode(
    bytes: &[u8],
    source: Source<'_>,
    target_rate: Option<u32>,
) -> Result<DecodedAudio, AudioError> {
    if bytes.is_empty() {
        return Err(AudioError::Read(format!("{} is empty", source.name)));
    }
    let mss = MediaSourceStream::new(
        Box::new(Cursor::new(bytes.to_vec())),
        MediaSourceStreamOptions::default(),
    );
    let mut hint = Hint::new();
    hint.with_extension(source.ext);

    let mut format = default::get_probe()
        .probe(
            &hint,
            mss,
            FormatOptions::default(),
            MetadataOptions::default(),
        )
        .map_err(|e| AudioError::Unsupported(format!("{}: {e}", source.name)))?;

    let track = format
        .first_track(TrackType::Audio)
        .ok_or_else(|| AudioError::Unsupported(format!("{} has no audio track", source.name)))?;
    let track_id = track.id;
    let CodecParameters::Audio(params) = track
        .codec_params
        .as_ref()
        .ok_or_else(|| AudioError::Unsupported(format!("{}: unknown codec", source.name)))?
    else {
        return Err(AudioError::Unsupported(format!(
            "{} is not audio",
            source.name
        )));
    };

    let rate = params.sample_rate.ok_or(AudioError::NoSampleRate)?;
    let channels = params
        .channels
        .as_ref()
        .map_or(0, symphonia::core::audio::Channels::count);
    if channels == 0 {
        return Err(AudioError::NoChannels);
    }
    let mut decoder = default::get_codecs()
        .make_audio_decoder(params, &Default::default())
        .map_err(|e| AudioError::Unsupported(format!("{}: {e}", source.name)))?;

    let mut samples: Vec<f32> = Vec::new();
    let mut scratch: Vec<f32> = Vec::new();
    loop {
        let packet = match format.next_packet() {
            Ok(Some(packet)) => packet,
            Ok(None) => break,
            // A truncated final packet is common in real files; keep what was decoded.
            Err(e) if is_end_of_stream(&e) => break,
            Err(e) => return Err(AudioError::Decode(format!("{}: {e}", source.name))),
        };
        if packet.track_id != track_id {
            continue;
        }
        let buffer = decoder
            .decode(&packet)
            .map_err(|e| AudioError::Decode(format!("{}: {e}", source.name)))?;
        // `copy_to_vec_interleaved` RESIZES the vector to exactly this packet, so it must be
        // used on a scratch buffer and appended: calling it on `samples` would keep only the
        // last packet.
        scratch.clear();
        buffer.copy_to_vec_interleaved(&mut scratch);
        samples.extend_from_slice(&scratch);
    }
    if samples.is_empty() {
        return Err(AudioError::Decode(format!(
            "{} decoded to nothing",
            source.name
        )));
    }
    // A decoder may produce a different channel count than the parameters claimed.
    let channels = channels.min(samples.len().max(1));

    let mut audio = DecodedAudio {
        rate,
        channels,
        samples,
    };
    if let Some(target) = target_rate {
        if target != 0 && target != rate {
            audio.samples = resample::resample(&audio.samples, channels, rate, target);
            audio.rate = target;
        }
    }
    Ok(audio)
}

/// Whether an error is the ordinary end of the stream rather than damage.
fn is_end_of_stream(error: &symphonia::core::errors::Error) -> bool {
    matches!(error, symphonia::core::errors::Error::IoError(e) if e.kind() == std::io::ErrorKind::UnexpectedEof)
        || matches!(error, symphonia::core::errors::Error::ResetRequired)
}

// ---------------------------------------------------------------------------
// Test file builders. Writing the containers by hand keeps the fixtures readable and
// lets a test build exactly the odd case it needs (24-bit, odd channel counts, truncation).
// ---------------------------------------------------------------------------

/// A mono/stereo 16-bit PCM WAV with the given samples (clamped to the range).
pub fn wav_16(rate: u32, channels: u16, interleaved: &[f32]) -> Vec<u8> {
    let quantised: Vec<i16> = interleaved
        .iter()
        .map(|v| (v.clamp(-1.0, 1.0) * 32767.0).round() as i16)
        .collect();
    wav_from_i16(rate, channels, &quantised)
}

fn wav_from_i16(rate: u32, channels: u16, samples: &[i16]) -> Vec<u8> {
    let data_len = u32::try_from(samples.len() * 2).unwrap_or(u32::MAX);
    let block_align = channels * 2;
    let mut out = Vec::with_capacity(44 + samples.len() * 2);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data_len).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&channels.to_le_bytes());
    out.extend_from_slice(&rate.to_le_bytes());
    out.extend_from_slice(&(rate * u32::from(block_align)).to_le_bytes());
    out.extend_from_slice(&block_align.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_len.to_le_bytes());
    for s in samples {
        out.extend_from_slice(&s.to_le_bytes());
    }
    out
}

/// A 32-bit float WAV, for exact round-trip tests.
pub fn wav_f32(rate: u32, channels: u16, interleaved: &[f32]) -> Vec<u8> {
    let data_len = u32::try_from(interleaved.len() * 4).unwrap_or(u32::MAX);
    let block_align = channels * 4;
    let mut out = Vec::with_capacity(44 + interleaved.len() * 4);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(&(36 + data_len).to_le_bytes());
    out.extend_from_slice(b"WAVEfmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&3u16.to_le_bytes()); // IEEE float
    out.extend_from_slice(&channels.to_le_bytes());
    out.extend_from_slice(&rate.to_le_bytes());
    out.extend_from_slice(&(rate * u32::from(block_align)).to_le_bytes());
    out.extend_from_slice(&block_align.to_le_bytes());
    out.extend_from_slice(&32u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&data_len.to_le_bytes());
    for s in interleaved {
        out.extend_from_slice(&s.to_le_bytes());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sine(rate: u32, hz: f64, frames: usize, channels: usize) -> Vec<f32> {
        (0..frames)
            .flat_map(|_| (0..channels).map(move |_| 0.0))
            .enumerate()
            .map(|(i, _)| {
                let frame = i / channels;
                (2.0 * std::f64::consts::PI * hz * frame as f64 / f64::from(rate)).sin() as f32
            })
            .collect()
    }

    fn decode_wav(bytes: &[u8]) -> DecodedAudio {
        decode(bytes, Source::new("t.wav", "wav"), None).unwrap()
    }

    #[test]
    fn decodes_a_stereo_float_wav_exactly() {
        let input: Vec<f32> = (0..2000).map(|i| (i as f32 / 2000.0) - 0.5).collect();
        let bytes = wav_f32(48_000, 2, &input);
        let audio = decode_wav(&bytes);
        assert_eq!(audio.rate, 48_000);
        assert_eq!(audio.channels, 2);
        assert_eq!(audio.frames(), 1000);
        assert_eq!(audio.samples, input);
        assert_eq!(audio.duration_nanos(), 1_000_000_000 * 1000 / 48_000);
    }

    #[test]
    fn decodes_16_bit_at_the_right_level() {
        let bytes = wav_16(44_100, 1, &[0.5, -0.5, 0.0, 1.0]);
        let audio = decode_wav(&bytes);
        assert_eq!(audio.rate, 44_100);
        assert_eq!(audio.channels, 1);
        assert!((audio.samples[0] - 0.5).abs() < 1e-4);
        assert!((audio.samples[1] + 0.5).abs() < 1e-4);
        assert!(audio.samples[2].abs() < 1e-6);
        assert!((audio.samples[3] - 1.0).abs() < 1e-4);
    }

    #[test]
    fn a_long_file_is_not_cut_to_the_last_packet() {
        // 48 000 frames = 42 packets of 1024 frames; a per-packet overwrite would lose most.
        let seconds = sine(48_000, 440.0, 48_000, 2);
        let audio = decode_wav(&wav_16(48_000, 2, &seconds));
        assert_eq!(audio.frames(), 48_000, "all packets must be kept");
    }

    #[test]
    fn resamples_to_the_device_rate() {
        let input = sine(44_100, 1000.0, 44_100, 1);
        let bytes = wav_f32(44_100, 1, &input);
        let audio = decode(&bytes, Source::new("t.wav", "wav"), Some(48_000)).unwrap();
        assert_eq!(audio.rate, 48_000);
        assert_eq!(audio.frames(), 48_000);
        // Still a 1 kHz sine at the new rate: 10 rising zero crossings in 10 ms.
        let mid = &audio.samples[1000..1480];
        let crossings = mid.windows(2).filter(|w| w[0] <= 0.0 && w[1] > 0.0).count();
        assert!(
            (9..=11).contains(&crossings),
            "{crossings} zero crossings in 10 ms"
        );
    }

    #[test]
    fn a_rate_that_matches_is_left_alone() {
        let input = sine(48_000, 1000.0, 4800, 1);
        let a = decode(
            &wav_f32(48_000, 1, &input),
            Source::new("t.wav", "wav"),
            Some(48_000),
        )
        .unwrap();
        assert_eq!(a.samples, input);
    }

    #[test]
    fn bad_input_is_an_error_not_a_panic() {
        assert!(matches!(
            decode(&[], Source::new("e.wav", "wav"), None),
            Err(AudioError::Read(_))
        ));
        assert!(matches!(
            decode(b"not audio at all", Source::new("x.wav", "wav"), None),
            Err(AudioError::Unsupported(_))
        ));
        assert!(decode(
            &wav_16(48_000, 2, &[0.0; 10])[..30],
            Source::new("cut.wav", "wav"),
            None
        )
        .is_err());
    }

    #[test]
    fn a_truncated_tail_keeps_what_came_before() {
        let full = wav_16(48_000, 1, &sine(48_000, 440.0, 48_000, 1));
        let cut = &full[..full.len() - 1234];
        let audio = decode(cut, Source::new("cut.wav", "wav"), None).unwrap();
        assert!(audio.frames() > 40_000, "{} frames", audio.frames());
    }

    #[test]
    fn frames_slice_clamps_and_keeps_channels_aligned() {
        let audio = DecodedAudio {
            rate: 48_000,
            channels: 2,
            samples: (0..100).map(|i| i as f32).collect(),
        };
        assert_eq!(audio.frames(), 50);
        assert_eq!(audio.frames_slice(10, 2), &[20.0, 21.0, 22.0, 23.0]);
        assert_eq!(audio.frames_slice(48, 100), &[96.0, 97.0, 98.0, 99.0]);
        assert!(audio.frames_slice(50, 10).is_empty());
        assert!(audio.frames_slice(99, 10).is_empty());
        let empty = DecodedAudio {
            rate: 48_000,
            channels: 0,
            samples: vec![],
        };
        assert_eq!(empty.frames(), 0);
        assert_eq!(empty.duration_nanos(), 0);
    }

    #[test]
    fn a_single_and_a_three_channel_file_decode() {
        let mono = decode_wav(&wav_16(48_000, 1, &[0.1, 0.2, 0.3]));
        assert_eq!((mono.channels, mono.frames()), (1, 3));
        let three: Vec<f32> = (0..30).map(|i| i as f32 / 30.0).collect();
        let a = decode_wav(&wav_f32(48_000, 3, &three));
        assert_eq!((a.channels, a.frames()), (3, 10));
        assert_eq!(a.samples, three);
    }
}
