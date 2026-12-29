//! Mono audio that can still be growing while it plays, with its waveform and word timings.
use std::{
    ops::Range,
    sync::{
        Mutex, MutexGuard,
        atomic::{AtomicBool, AtomicUsize, Ordering},
    },
};

/// Waveform resolution: one peak per 10 ms.
const PEAKS_PER_SECOND: usize = 100;

#[derive(Clone, Debug, PartialEq)]
pub struct Word {
    pub source: Range<usize>,
    pub start: f64,
    pub end: f64,
}

#[derive(Default)]
struct Samples {
    pcm: Vec<f32>,
    peaks: Vec<f32>,
}

pub struct Track {
    pub sample_rate: u32,
    samples: Mutex<Samples>,
    words: Mutex<Vec<Word>>,
    len: AtomicUsize,
    complete: AtomicBool,
}

/// A panic elsewhere must not take the audio down with it.
fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

impl Track {
    pub fn new(sample_rate: u32) -> Self {
        Self {
            sample_rate,
            samples: Mutex::default(),
            words: Mutex::default(),
            len: AtomicUsize::new(0),
            complete: AtomicBool::new(false),
        }
    }

    pub fn from_samples(sample_rate: u32, pcm: &[f32]) -> Self {
        let track = Self::new(sample_rate);
        track.push(pcm);
        track.finish();
        track
    }

    pub fn push(&self, pcm: &[f32]) {
        let bucket = self.sample_rate as usize / PEAKS_PER_SECOND;
        let mut samples = lock(&self.samples);
        for (i, sample) in (samples.pcm.len()..).zip(pcm) {
            if i / bucket == samples.peaks.len() {
                samples.peaks.push(0.0);
            }
            let peak = samples.peaks.last_mut().unwrap();
            *peak = peak.max(sample.abs());
        }
        samples.pcm.extend_from_slice(pcm);
        self.len.store(samples.pcm.len(), Ordering::Release);
    }

    pub fn finish(&self) {
        self.complete.store(true, Ordering::Release);
    }

    pub fn is_complete(&self) -> bool {
        self.complete.load(Ordering::Acquire)
    }

    pub fn len(&self) -> usize {
        self.len.load(Ordering::Acquire)
    }

    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }

    pub fn duration(&self) -> f64 {
        self.len() as f64 / self.sample_rate as f64
    }

    /// Copies from `offset` into `out`, and returns how much there was.
    pub fn read(&self, offset: usize, out: &mut [f32]) -> usize {
        let samples = lock(&self.samples);
        let available = samples.pcm.get(offset..).unwrap_or_default();
        let n = available.len().min(out.len());
        out[..n].copy_from_slice(&available[..n]);
        n
    }

    pub fn to_vec(&self) -> Vec<f32> {
        lock(&self.samples).pcm.clone()
    }

    /// The waveform squeezed into `bars` values.
    pub fn waveform(&self, bars: usize) -> Vec<f32> {
        let samples = lock(&self.samples);
        let peaks = &samples.peaks;
        if peaks.is_empty() || bars == 0 {
            return Vec::new();
        }
        (0..bars)
            .map(|bar| {
                let from = bar * peaks.len() / bars;
                let to = ((bar + 1) * peaks.len() / bars).max(from + 1);
                peaks[from..to].iter().copied().fold(0.0, f32::max)
            })
            .collect()
    }

    pub fn push_word(&self, word: Word) {
        lock(&self.words).push(word);
    }

    pub fn words(&self) -> Vec<Word> {
        lock(&self.words).clone()
    }

    /// The part of the text being spoken at `time`.
    pub fn word_at(&self, time: f64) -> Option<Range<usize>> {
        let words = lock(&self.words);
        let next = words.partition_point(|w| w.start <= time);
        let word = words.get(next.checked_sub(1)?)?;
        (time < word.end + 0.25).then(|| word.source.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn grows_and_reads_back() {
        let track = Track::new(1000);
        track.push(&[0.1; 15]);
        track.push(&[-0.9; 5]);
        let mut out = [0.0; 8];
        assert_eq!(track.read(16, &mut out), 4);
        assert_eq!(track.read(99, &mut out), 0);
        assert_eq!(track.waveform(2), [0.1, 0.9]);
        assert_eq!(track.waveform(4).len(), 4);
    }

    #[test]
    fn finds_the_spoken_word() {
        let track = Track::new(1000);
        track.push_word(Word { source: 0..2, start: 0.1, end: 0.3 });
        track.push_word(Word { source: 3..6, start: 0.35, end: 0.6 });
        assert_eq!(track.word_at(0.0), None);
        assert_eq!(track.word_at(0.2), Some(0..2));
        assert_eq!(track.word_at(0.4), Some(3..6));
        assert_eq!(track.word_at(2.0), None);
    }
}
