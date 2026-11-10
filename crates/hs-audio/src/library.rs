//! The audio library: decoded files keyed by project asset, plus the RAM budget.
//!
//! Every file is decoded once and kept, because a show cannot afford to read from disk in
//! the middle of a cue. That costs about 690 MB per hour of 48 kHz stereo f32, so this
//! module also keeps the running total and reports when a project goes over budget: the
//! UI warns, and the operator decides (shorter files, mono, lower rate), rather than the
//! app refusing to open a show at the last minute.
//!
//! Peaks are computed in the background and cached; a missing or damaged cache only costs
//! a moment of drawing, never correctness.

use std::collections::BTreeMap;
use std::sync::Arc;

use hs_model::{AssetId, Project};

use crate::decode::{decode, DecodedAudio, Source};
use crate::error::AudioError;
use crate::peaks::{PeakBuilder, Peaks};
use crate::resample;

/// Default warning threshold: 2 GB of decoded audio (about 3 hours of stereo).
pub const DEFAULT_RAM_BUDGET: u64 = 2 * 1024 * 1024 * 1024;

/// Bytes an [`DecodedAudio`] occupies.
pub fn bytes_of(audio: &DecodedAudio) -> u64 {
    (audio.samples.capacity() * std::mem::size_of::<f32>()) as u64
}

/// What happened while loading.
#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub struct LoadReport {
    /// Assets that could not be decoded, with the reason. The show still loads; those clips
    /// play silence and the UI must show the problem.
    pub failed: Vec<(AssetId, String)>,
    /// Total decoded bytes after loading.
    pub bytes: u64,
    /// True when the total is over the budget.
    pub over_budget: bool,
}

/// Decoded assets.
#[derive(Debug, Default)]
pub struct Library {
    audio: BTreeMap<AssetId, Arc<DecodedAudio>>,
    peaks: BTreeMap<AssetId, Arc<Peaks>>,
    rate: u32,
    budget: u64,
    bytes: u64,
}

impl Library {
    /// A library whose files are resampled to `rate`.
    pub fn new(rate: u32) -> Self {
        Self {
            rate,
            budget: DEFAULT_RAM_BUDGET,
            ..Self::default()
        }
    }

    pub fn with_budget(mut self, budget: u64) -> Self {
        self.budget = budget;
        self
    }

    pub fn rate(&self) -> u32 {
        self.rate
    }

    /// Change the output rate (the device changed). Everything is resampled again, which is
    /// slow for a big project: call it when the device really changed, not speculatively.
    pub fn set_rate(&mut self, rate: u32) {
        if rate == self.rate {
            return;
        }
        for (id, audio) in std::mem::take(&mut self.audio) {
            let resampled = Arc::new(DecodedAudio {
                rate,
                channels: audio.channels,
                samples: if audio.rate == rate {
                    audio.samples.clone()
                } else {
                    resample::resample(&audio.samples, audio.channels, audio.rate, rate)
                },
            });
            self.bytes = self
                .bytes
                .saturating_sub(bytes_of(&audio))
                .saturating_add(bytes_of(&resampled));
            self.audio.insert(id, resampled);
        }
        self.rate = rate;
    }

    pub fn get(&self, id: &AssetId) -> Option<&Arc<DecodedAudio>> {
        self.audio.get(id)
    }

    /// The asset at `rate`, resampled on the fly when the library was built for another
    /// rate (the device changed while this asset was already loaded). The resampled copy is
    /// cached, so a recital that plays the same clip many times pays once.
    pub fn get_at(&mut self, id: &AssetId, rate: u32) -> Option<Arc<DecodedAudio>> {
        let current = self.audio.get(id)?.clone();
        if current.rate == rate || rate == 0 {
            return Some(current);
        }
        let resampled = Arc::new(DecodedAudio {
            rate,
            channels: current.channels,
            samples: resample::resample(&current.samples, current.channels, current.rate, rate),
        });
        self.bytes = self
            .bytes
            .saturating_sub(bytes_of(&current))
            .saturating_add(bytes_of(&resampled));
        self.audio.insert(id.clone(), Arc::clone(&resampled));
        Some(resampled)
    }

    pub fn peaks(&self, id: &AssetId) -> Option<&Arc<Peaks>> {
        self.peaks.get(id)
    }

    pub fn bytes(&self) -> u64 {
        self.bytes
    }

    pub fn over_budget(&self) -> bool {
        self.bytes > self.budget
    }

    pub fn len(&self) -> usize {
        self.audio.len()
    }

    pub fn is_empty(&self) -> bool {
        self.audio.is_empty()
    }

    pub fn asset_ids(&self) -> impl Iterator<Item = &AssetId> {
        self.audio.keys()
    }

    /// Decode and add one asset. `peaks_cache` is used when it is valid for this audio.
    pub fn insert(
        &mut self,
        id: AssetId,
        bytes: &[u8],
        name: &str,
        ext: &str,
        peaks_cache: Option<&[u8]>,
    ) -> Result<(), AudioError> {
        let audio = Arc::new(decode(bytes, Source::new(name, ext), Some(self.rate))?);
        self.bytes = self.bytes.saturating_add(bytes_of(&audio));
        self.audio.insert(id.clone(), audio);
        let cached = peaks_cache
            .and_then(Peaks::from_bytes)
            .filter(|p| p.frames > 0);
        if let Some(peaks) = cached {
            self.peaks.insert(id, Arc::new(peaks));
        }
        Ok(())
    }

    /// Decode every asset of `project` that is not loaded yet.
    ///
    /// `peaks_of` supplies a candidate cache per asset. A file that fails is reported, not
    /// fatal: the rest of the show still loads.
    pub fn load_project(
        &mut self,
        project: &Project,
        mut bytes_of_asset: impl FnMut(&AssetId) -> Option<Vec<u8>>,
        mut peaks_of: impl FnMut(&AssetId) -> Option<Vec<u8>>,
    ) -> LoadReport {
        let mut report = LoadReport::default();
        for asset in &project.assets {
            if self.audio.contains_key(&asset.id) {
                continue;
            }
            let Some(bytes) = bytes_of_asset(&asset.id) else {
                report.failed.push((
                    asset.id.clone(),
                    "audio data is missing from the project".into(),
                ));
                continue;
            };
            if let Err(e) = self.insert(
                asset.id.clone(),
                &bytes,
                &asset.name,
                &asset.ext,
                peaks_of(&asset.id).as_deref(),
            ) {
                report.failed.push((asset.id.clone(), e.to_string()));
            }
        }
        report.bytes = self.bytes;
        report.over_budget = self.over_budget();
        report
    }

    /// Drop everything the project no longer uses, so an edited show frees its memory.
    pub fn retain_only(&mut self, project: &Project) {
        let wanted: Vec<AssetId> = project.assets.iter().map(|a| a.id.clone()).collect();
        let before = self.bytes;
        self.audio.retain(|id, audio| {
            let keep = wanted.contains(id);
            if !keep {
                self.bytes = self.bytes.saturating_sub(bytes_of(audio));
            }
            keep
        });
        self.peaks.retain(|id, _| wanted.contains(id));
        if self.bytes != before {
            tracing::info!(
                freed = before - self.bytes,
                "freed audio no longer in the project"
            );
        }
    }

    /// Start computing peaks for every asset that has none yet. The returned builders must
    /// be polled (or dropped) by the caller.
    pub fn start_peaks(&self) -> Vec<(AssetId, PeakBuilder)> {
        self.audio
            .iter()
            .filter(|(id, _)| !self.peaks.contains_key(*id))
            .map(|(id, audio)| (id.clone(), PeakBuilder::spawn(Arc::clone(audio))))
            .collect()
    }

    /// Store computed peaks.
    pub fn set_peaks(&mut self, id: AssetId, peaks: Peaks) {
        self.peaks.insert(id, Arc::new(peaks));
    }

    /// Everything needed to write the project's peak cache.
    pub fn peaks_bytes(&self) -> BTreeMap<AssetId, Vec<u8>> {
        self.peaks
            .iter()
            .map(|(id, p)| (id.clone(), p.to_bytes()))
            .collect()
    }

    /// Forget everything (a different project was opened).
    pub fn clear(&mut self) {
        self.audio.clear();
        self.peaks.clear();
        self.bytes = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::decode::{wav_16, wav_f32};
    use hs_model::{Asset, Project};

    /// `frames` frames of a 440 Hz sine, stereo, interleaved.
    fn sine_bytes(rate: u32, frames: usize) -> Vec<u8> {
        let mut samples = Vec::with_capacity(frames * 2);
        for i in 0..frames {
            let v = (2.0 * std::f64::consts::PI * 440.0 * i as f64 / f64::from(rate)).sin() as f32;
            samples.push(v);
            samples.push(v);
        }
        wav_f32(rate, 2, &samples)
    }

    fn project_with(assets: Vec<(&str, &str, u32)>) -> Project {
        let mut p = Project::new("audio test", hs_timecode::Fps::F25);
        p.assets = assets
            .into_iter()
            .map(|(id, ext, bytes)| Asset {
                id: AssetId(id.to_owned()),
                name: format!("{id}.{ext}"),
                ext: ext.into(),
                bytes: u64::from(bytes),
            })
            .collect();
        p
    }

    const A: &str = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
    const B: &str = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";

    #[test]
    fn a_project_loads_and_memory_is_counted() {
        let mut lib = Library::new(48_000);
        let p = project_with(vec![(A, "wav", 1)]);
        let data = sine_bytes(48_000, 48_000);
        let report = lib.load_project(&p, |id| (id.0 == A).then(|| data.clone()), |_| None);
        assert!(report.failed.is_empty(), "{report:?}");
        assert_eq!(lib.len(), 1);
        let audio = lib.get(&AssetId(A.into())).unwrap();
        assert_eq!((audio.rate, audio.frames()), (48_000, 48_000));
        assert!(report.bytes >= 48_000 * 2 * 4, "{}", report.bytes);
        assert_eq!(report.bytes, lib.bytes());
        assert!(!report.over_budget);
        assert!(
            lib.peaks(&AssetId(A.into())).is_none(),
            "peaks are not computed here"
        );
    }

    #[test]
    fn a_file_at_another_rate_arrives_resampled() {
        let mut lib = Library::new(48_000);
        assert!(lib
            .insert(
                AssetId(A.into()),
                &sine_bytes(44_100, 44_100),
                "a",
                "wav",
                None
            )
            .is_ok());
        let audio = lib.get(&AssetId(A.into())).unwrap();
        assert_eq!(audio.rate, 48_000);
        assert_eq!(audio.frames(), 48_000);
    }

    #[test]
    fn a_failed_asset_is_reported_and_the_rest_load() {
        let mut lib = Library::new(48_000);
        let p = project_with(vec![(A, "wav", 1), (B, "wav", 1)]);
        let good = sine_bytes(48_000, 4800);
        let report = lib.load_project(
            &p,
            |id| match id.0.as_str() {
                A => Some(good.clone()),
                B => Some(b"this is not audio".to_vec()),
                _ => None,
            },
            |_| None,
        );
        assert_eq!(report.failed.len(), 1);
        assert_eq!(report.failed[0].0 .0, B);
        assert!(
            report.failed[0].1.contains("not supported") || report.failed[0].1.contains("damaged"),
            "{}",
            report.failed[0].1
        );
        assert_eq!(lib.len(), 1);
    }

    #[test]
    fn missing_audio_data_is_reported() {
        let mut lib = Library::new(48_000);
        let p = project_with(vec![(A, "wav", 1)]);
        let report = lib.load_project(&p, |_| None, |_| None);
        assert_eq!(report.failed.len(), 1);
        assert!(report.failed[0].1.contains("missing"));
    }

    #[test]
    fn the_budget_is_reported_not_enforced() {
        let mut lib = Library::new(48_000).with_budget(1000);
        let p = project_with(vec![(A, "wav", 1)]);
        let report = lib.load_project(&p, |_| Some(sine_bytes(48_000, 48_000)), |_| None);
        assert!(report.over_budget);
        assert!(lib.over_budget());
        assert!(
            lib.get(&AssetId(A.into())).is_some(),
            "the file still loads: the operator decides"
        );
    }

    #[test]
    fn loading_the_same_project_twice_does_not_decode_twice() {
        let mut lib = Library::new(48_000);
        let p = project_with(vec![(A, "wav", 1)]);
        let mut calls = 0;
        let load = |lib: &mut Library, calls: &mut i32| {
            lib.load_project(
                &p,
                |_| {
                    *calls += 1;
                    Some(sine_bytes(48_000, 4800))
                },
                |_| None,
            );
        };
        load(&mut lib, &mut calls);
        let bytes = lib.bytes();
        load(&mut lib, &mut calls);
        assert_eq!(calls, 1, "the second load used what was already there");
        assert_eq!(lib.bytes(), bytes);
    }

    #[test]
    fn retaining_frees_memory_for_removed_assets() {
        let mut lib = Library::new(48_000);
        let p = project_with(vec![(A, "wav", 1), (B, "wav", 1)]);
        let lib_data = sine_bytes(48_000, 4800);
        lib.load_project(&p, |_| Some(lib_data.clone()), |_| None);
        let both = lib.bytes();
        let only_a = project_with(vec![(A, "wav", 1)]);
        lib.retain_only(&only_a);
        assert_eq!(lib.len(), 1);
        assert!(lib.bytes() < both);
        assert!(lib.get(&AssetId(B.into())).is_none());
        assert!(lib.get(&AssetId(A.into())).is_some());
        lib.retain_only(&only_a);
        assert_eq!(lib.len(), 1, "retaining twice is harmless");
    }

    #[test]
    fn changing_the_device_rate_resamples_everything() {
        let mut lib = Library::new(48_000);
        assert!(lib
            .insert(
                AssetId(A.into()),
                &sine_bytes(48_000, 48_000),
                "a",
                "wav",
                None
            )
            .is_ok());
        lib.set_rate(44_100);
        let audio = lib.get(&AssetId(A.into())).unwrap();
        assert_eq!((audio.rate, audio.frames()), (44_100, 44_100));
        // Setting the same rate again does nothing.
        let before = lib.bytes();
        lib.set_rate(44_100);
        assert_eq!(lib.bytes(), before);
    }

    #[test]
    fn a_valid_peaks_cache_is_used_and_a_bad_one_ignored() {
        let mut lib = Library::new(48_000);
        let bytes = sine_bytes(48_000, 4800);
        let audio = decode(&bytes, Source::new("a.wav", "wav"), Some(48_000)).unwrap();
        let good = crate::peaks::compute(&audio).to_bytes();
        lib.insert(AssetId(A.into()), &bytes, "a", "wav", Some(&good))
            .unwrap();
        assert!(lib.peaks(&AssetId(A.into())).is_some());

        let mut lib2 = Library::new(48_000);
        lib2.insert(AssetId(B.into()), &bytes, "a", "wav", Some(b"garbage"))
            .unwrap();
        assert!(
            lib2.peaks(&AssetId(B.into())).is_none(),
            "a damaged cache is ignored"
        );
        assert_eq!(lib2.get(&AssetId(B.into())).unwrap().frames(), 4800);
    }

    #[test]
    fn peaks_can_be_computed_in_the_background_and_stored() {
        let mut lib = Library::new(48_000);
        let p = project_with(vec![(A, "wav", 1)]);
        lib.load_project(&p, |_| Some(sine_bytes(48_000, 48_000)), |_| None);
        let builders = lib.start_peaks();
        assert_eq!(builders.len(), 1);
        for (id, builder) in builders {
            let peaks = builder.wait(std::time::Duration::from_secs(10)).unwrap();
            lib.set_peaks(id, peaks);
        }
        let id = AssetId(A.into());
        assert!(lib.peaks(&id).is_some());
        assert!(!lib.peaks_bytes().is_empty());
        // Starting again finds nothing to do.
        assert!(lib.start_peaks().is_empty());
    }

    #[test]
    fn clearing_frees_everything() {
        let mut lib = Library::new(48_000);
        let p = project_with(vec![(A, "wav", 1)]);
        lib.load_project(&p, |_| Some(sine_bytes(48_000, 4800)), |_| None);
        assert!(!lib.is_empty());
        lib.clear();
        assert!(lib.is_empty());
        assert_eq!(lib.bytes(), 0);
        assert!(lib.asset_ids().next().is_none());
    }

    #[test]
    fn sixteen_bit_files_are_supported_too() {
        let mut lib = Library::new(48_000);
        lib.insert(
            AssetId(A.into()),
            &wav_16(48_000, 1, &[0.5, -0.5]),
            "a",
            "wav",
            None,
        )
        .unwrap();
        assert_eq!(lib.get(&AssetId(A.into())).unwrap().frames(), 2);
    }
}
