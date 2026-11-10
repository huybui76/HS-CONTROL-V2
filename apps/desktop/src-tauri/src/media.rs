//! Audio assets and their waveform data.
//!
//! A project stores audio as bytes inside the bundle; the UI needs a waveform. Peaks are
//! computed once when a file is imported and kept next to the bytes, so drawing never
//! touches a decoder and scrolling stays smooth.
//!
//! Peaks are *not* part of the 30 Hz snapshot: a full-song waveform is megabytes. The UI
//! asks for one asset at a time through `asset_peaks`, caches the answer, and redraws from
//! the cache.

use std::collections::BTreeMap;

use hs_audio::{decode, peaks, DecodedAudio, Source};
use hs_model::{Asset, AssetId};
use hs_project::bundle::hash_bytes;
use serde::Serialize;

/// Sample rate everything is converted to. Matches the audio output default, so playback
/// needs no further resampling.
pub const RATE: u32 = 48_000;

/// Buckets above this are not sent to the UI: a level with more is beyond what a screen can
/// show and would cost megabytes of JSON.
pub const MAX_BUCKETS_PER_LEVEL: usize = 8_192;

/// A waveform level: `bucket_frames` samples per bar, and the min/max of each bar.
#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PeaksLevel {
    pub bucket_frames: u64,
    pub min: Vec<f32>,
    pub max: Vec<f32>,
}

#[derive(Debug, Clone, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PeaksView {
    pub rate: u32,
    pub frames: u64,
    /// Length in nanoseconds, so the timeline can size a clip without decoding again.
    pub duration: String,
    /// Coarsest first, finest last, matching `hs_audio::peaks`.
    pub levels: Vec<PeaksLevel>,
}

#[derive(Debug, Default)]
pub struct Media {
    bytes: BTreeMap<AssetId, Vec<u8>>,
    peaks: BTreeMap<AssetId, PeaksView>,
    durations: BTreeMap<AssetId, i64>,
}

/// A file that has been decoded and has its peaks, but is not yet in the project.
///
/// Decoding a song is seconds of work, so it happens off the UI thread. This is the value
/// that work produces: everything [`Media::insert_prepared`] needs, and no borrow of the
/// `Media` itself, so it can be built on a worker thread and handed back.
#[derive(Debug)]
pub struct Prepared {
    pub asset: Asset,
    peaks: PeaksView,
    duration: i64,
    bytes: Vec<u8>,
}

/// The supported extension of `name`, or why there is not one.
fn extension_of(name: &str) -> Result<String, String> {
    let ext = name
        .rsplit_once('.')
        .map(|(_, ext)| ext.to_ascii_lowercase())
        .ok_or_else(|| format!("{name} has no file extension"))?;
    if !hs_model::AUDIO_EXTENSIONS.contains(&ext.as_str()) {
        return Err(format!("{name} is not a supported audio file"));
    }
    Ok(ext)
}

impl Media {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn bytes(&self) -> &BTreeMap<AssetId, Vec<u8>> {
        &self.bytes
    }

    pub fn insert_bytes(&mut self, id: AssetId, bytes: Vec<u8>) {
        self.bytes.insert(id, bytes);
    }

    pub fn duration(&self, id: &AssetId) -> Option<i64> {
        self.durations.get(id).copied()
    }

    /// Decode `bytes` and build its peaks, without registering anything.
    ///
    /// This is the expensive half of an import and the only part that may run on a worker
    /// thread, because it borrows nothing but its own arguments.
    pub fn prepare(name: &str, bytes: Vec<u8>) -> Result<Prepared, String> {
        let ext = extension_of(name)?;
        let id = hash_bytes(&bytes);
        let audio = decode(&bytes, Source::new(name, &ext), Some(RATE))
            .map_err(|e| format!("{name}: {e}"))?;
        let peaks = peaks_view(&audio);
        let asset = Asset {
            id,
            name: name.to_owned(),
            ext,
            bytes: u64::try_from(bytes.len()).unwrap_or(u64::MAX),
        };
        Ok(Prepared {
            asset,
            peaks,
            duration: audio.duration_nanos(),
            bytes,
        })
    }

    /// Register a prepared file, returning the asset record for the project.
    ///
    /// Identical content imported twice keeps one set of bytes and peaks; only the record
    /// the project gets is new.
    pub fn insert_prepared(&mut self, prepared: Prepared) -> Asset {
        let Prepared {
            asset,
            peaks,
            duration,
            bytes,
        } = prepared;
        if let Some(known) = self.peaks.get(&asset.id) {
            return Asset {
                id: asset.id,
                name: asset.name,
                ext: asset.ext,
                bytes: known.frames * 4,
            };
        }
        self.durations.insert(asset.id.clone(), duration);
        self.peaks.insert(asset.id.clone(), peaks);
        self.insert_bytes(asset.id.clone(), bytes);
        asset
    }

    /// The cached waveform, if this asset has been imported. Only used by the tests, which
    /// check what `import` produced without going through a command.
    #[cfg(test)]
    pub fn cached_peaks(&self, id: &AssetId) -> Option<&PeaksView> {
        self.peaks.get(id)
    }

    /// Decode `bytes`, compute peaks and register the asset. Returns the `Asset` record for
    /// the project, or why the file was refused.
    pub fn import(&mut self, name: &str, bytes: Vec<u8>) -> Result<Asset, String> {
        let id = hash_bytes(&bytes);
        if let Some(view) = self.peaks.get(&id) {
            // Same content imported twice: reuse the decode, only the name is new.
            let ext = extension_of(name)?;
            return Ok(Asset {
                id,
                name: name.to_owned(),
                ext,
                bytes: view.frames * 4,
            });
        }
        let prepared = Self::prepare(name, bytes)?;
        Ok(self.insert_prepared(prepared))
    }

    /// Peaks for an asset, computing them if the bytes are here but the cache is not.
    pub fn ensure_peaks(&mut self, id: &AssetId, ext: &str) -> Option<PeaksView> {
        if let Some(view) = self.peaks.get(id) {
            return Some(view.clone());
        }
        let bytes = self.bytes.get(id)?.clone();
        let audio = decode(&bytes, Source::new("asset", ext), Some(RATE)).ok()?;
        let view = peaks_view(&audio);
        self.durations.insert(id.clone(), audio.duration_nanos());
        self.peaks.insert(id.clone(), view.clone());
        Some(view)
    }
}

/// Read an audio file from disk and prepare it for import.
///
/// Everything here is off the state lock: the file is read, decoded and turned into peaks on
/// whichever thread calls this, which is the blocking pool when the app imports a song.
pub fn prepare_file(path: &std::path::Path) -> Result<Prepared, String> {
    let bytes = std::fs::read(path).map_err(|e| format!("cannot read {}: {e}", path.display()))?;
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "audio".into());
    Media::prepare(&name, bytes)
}

fn peaks_view(audio: &DecodedAudio) -> PeaksView {
    let computed = peaks::compute(audio);
    let mut levels: Vec<PeaksLevel> = computed
        .levels
        .iter()
        .filter(|level| level.buckets.len() <= MAX_BUCKETS_PER_LEVEL)
        .map(|level| PeaksLevel {
            bucket_frames: u64::try_from(level.bucket_frames).unwrap_or(u64::MAX),
            min: level.buckets.iter().map(|b| b.min).collect(),
            max: level.buckets.iter().map(|b| b.max).collect(),
        })
        .collect();
    // Keep the finest level even if it is over the cap, thinned to fit: a file with no
    // usable level would draw as silence.
    if levels.is_empty() {
        if let Some(finest) = computed.levels.last() {
            let step = finest.buckets.len().div_ceil(MAX_BUCKETS_PER_LEVEL).max(1);
            let mut min = Vec::new();
            let mut max = Vec::new();
            for group in finest.buckets.chunks(step) {
                min.push(group.iter().map(|b| b.min).fold(f32::MAX, f32::min));
                max.push(group.iter().map(|b| b.max).fold(f32::MIN, f32::max));
            }
            levels.push(PeaksLevel {
                bucket_frames: u64::try_from(finest.bucket_frames.saturating_mul(step))
                    .unwrap_or(1),
                min,
                max,
            });
        }
    }
    PeaksView {
        rate: computed.rate,
        frames: u64::try_from(computed.frames).unwrap_or(0),
        duration: audio.duration_nanos().to_string(),
        levels,
    }
}

/// Write mono or stereo f32 samples as a 16-bit PCM WAV. Used for the demo project, so the
/// waveform and playback paths are exercised with a real file rather than a stub.
pub fn wav_from_f32(samples: &[f32], channels: u16, rate: u32) -> Vec<u8> {
    let data_bytes = samples.len() * 2;
    let mut out = Vec::with_capacity(44 + data_bytes);
    out.extend_from_slice(b"RIFF");
    out.extend_from_slice(
        &u32::try_from(36 + data_bytes)
            .unwrap_or(u32::MAX)
            .to_le_bytes(),
    );
    out.extend_from_slice(b"WAVE");
    out.extend_from_slice(b"fmt ");
    out.extend_from_slice(&16u32.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&channels.to_le_bytes());
    out.extend_from_slice(&rate.to_le_bytes());
    let block_align = channels.saturating_mul(2);
    out.extend_from_slice(&rate.saturating_mul(u32::from(block_align)).to_le_bytes());
    out.extend_from_slice(&block_align.to_le_bytes());
    out.extend_from_slice(&16u16.to_le_bytes());
    out.extend_from_slice(b"data");
    out.extend_from_slice(&u32::try_from(data_bytes).unwrap_or(u32::MAX).to_le_bytes());
    for sample in samples {
        let clamped = sample.clamp(-1.0, 1.0);
        #[allow(clippy::cast_possible_truncation)]
        let value = (clamped * f32::from(i16::MAX)) as i16;
        out.extend_from_slice(&value.to_le_bytes());
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tone(seconds: f32) -> Vec<f32> {
        let frames = (RATE as f32 * seconds) as usize;
        (0..frames)
            .map(|i| (i as f32 / RATE as f32 * 440.0 * std::f32::consts::TAU).sin() * 0.5)
            .collect()
    }

    #[test]
    fn a_wav_round_trips_through_the_decoder() {
        let samples = tone(0.25);
        let bytes = wav_from_f32(&samples, 1, RATE);
        let audio = decode(&bytes, Source::new("t.wav", "wav"), Some(RATE)).unwrap();
        assert_eq!(audio.channels, 1);
        assert!((audio.frames() as i64 - 12_000).abs() <= 1);
    }

    #[test]
    fn importing_gives_peaks_and_a_duration() {
        let mut media = Media::new();
        let bytes = wav_from_f32(&tone(0.5), 1, RATE);
        let asset = media.import("tone.wav", bytes).unwrap();
        assert_eq!(asset.ext, "wav");
        let view = media.cached_peaks(&asset.id).unwrap();
        assert!(view.frames > 0);
        assert!(!view.levels.is_empty());
        assert!(view.levels.iter().all(|l| l.min.len() == l.max.len()));
        assert!(media.duration(&asset.id).unwrap() > 400_000_000);
    }

    #[test]
    fn a_non_audio_file_is_refused() {
        let mut media = Media::new();
        assert!(media.import("notes.txt", b"hello".to_vec()).is_err());
        assert!(media.import("notes", b"hello".to_vec()).is_err());
    }

    #[test]
    fn peaks_stay_under_the_cap() {
        let mut media = Media::new();
        let bytes = wav_from_f32(&tone(20.0), 1, RATE);
        let asset = media.import("long.wav", bytes).unwrap();
        let view = media.cached_peaks(&asset.id).unwrap();
        assert!(view
            .levels
            .iter()
            .all(|l| l.min.len() <= MAX_BUCKETS_PER_LEVEL));
    }

    #[test]
    fn hashing_identifies_identical_content() {
        let mut media = Media::new();
        let bytes = wav_from_f32(&tone(0.1), 1, RATE);
        let a = media.import("a.wav", bytes.clone()).unwrap();
        let b = media.import("b.wav", bytes).unwrap();
        assert_eq!(a.id, b.id);
    }
}
