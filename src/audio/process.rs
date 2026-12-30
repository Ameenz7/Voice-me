//! Prepares a recording for cloning: cuts the silence and thumps around the speech, evens out the level.
use std::ops::Range;

use anyhow::{Result, bail};

const FRAME_SECONDS: f64 = 0.02;
const TARGET_PEAK: f32 = 0.7;
const MAX_GAIN: f32 = 6.0;

#[derive(Clone, Debug)]
pub struct Cleaned {
    pub samples: Vec<f32>,
    pub sample_rate: u32,
    /// How far the speech is above the background, in dB.
    pub signal_to_noise: f32,
    pub clipped: bool,
}

impl Cleaned {
    pub fn seconds(&self) -> f64 {
        self.samples.len() as f64 / self.sample_rate as f64
    }

    /// What the user should know before cloning, most important first.
    pub fn advice(&self) -> Option<&'static str> {
        if self.clipped {
            Some(
                "The recording is distorted because it was too loud. Move back a little and try again.",
            )
        } else if self.seconds() < 3.0 {
            Some("This is short. 5 to 8 seconds of speech gives a closer match.")
        } else if self.seconds() > 15.0 {
            Some("This is long, which slows down every generation. 5 to 8 seconds is best.")
        } else if self.signal_to_noise < 20.0 {
            Some("There is a lot of background noise, and the voice will copy it.")
        } else {
            None
        }
    }
}

/// Loudness per frame in dB, with rumble below the voice left out. Used for detection only: the
/// recording itself isn't filtered, because that changes how the clone sounds.
fn loudness(samples: &[f32], sample_rate: u32) -> Vec<f32> {
    let w = 2.0 * std::f32::consts::PI * 90.0 / sample_rate as f32;
    let (cos, alpha) = (w.cos(), w.sin() / std::f32::consts::SQRT_2);
    let a0 = 1.0 + alpha;
    let (b0, b1) = ((1.0 + cos) / 2.0 / a0, -(1.0 + cos) / a0);
    let (a1, a2) = (-2.0 * cos / a0, (1.0 - alpha) / a0);
    let (mut x1, mut x2, mut y1, mut y2) = (0.0f32, 0.0f32, 0.0f32, 0.0f32);
    let filtered: Vec<f32> = samples
        .iter()
        .map(|&x| {
            let y = b0 * x + b1 * x1 + b0 * x2 - a1 * y1 - a2 * y2;
            (x2, x1, y2, y1) = (x1, x, y1, y);
            y
        })
        .collect();
    filtered
        .chunks((sample_rate as f64 * FRAME_SECONDS) as usize)
        .map(|frame| {
            let power = frame.iter().map(|s| s * s).sum::<f32>() / frame.len() as f32;
            10.0 * (power + 1e-10).log10()
        })
        .collect()
}

fn percentile(values: &[f32], at: f32) -> f32 {
    let mut sorted = values.to_vec();
    sorted.sort_by(f32::total_cmp);
    sorted[((sorted.len() - 1) as f32 * at) as usize]
}

/// The frames from the first word to the last. Sounds far from the main speech are left out.
fn speech_frames(levels: &[f32]) -> Option<(Range<usize>, f32)> {
    let noise = percentile(levels, 0.05);
    let speech = percentile(levels, 0.9);
    if speech < -55.0 || speech - noise < 6.0 {
        return None;
    }
    let threshold = (speech - 20.0).max(noise + (speech - noise) * 0.3);
    let gap = (0.7 / FRAME_SECONDS) as usize;
    let mut groups: Vec<(Range<usize>, usize)> = Vec::new();
    for (i, _) in levels.iter().enumerate().filter(|(_, level)| **level > threshold) {
        match groups.last_mut() {
            Some((range, loud)) if i - range.end < gap => {
                range.end = i + 1;
                *loud += 1;
            }
            _ => groups.push((i..i + 1, 1)),
        }
    }
    // A thump or a click lasts a moment; phrases of the same recording are much longer.
    let longest = groups.iter().map(|(_, loud)| *loud).max()?;
    let mut kept = groups.iter().filter(|(_, loud)| *loud * 5 >= longest).map(|(range, _)| range);
    let first = kept.next()?.clone();
    let end = kept.next_back().map_or(first.end, |range| range.end);
    Some((first.start..end, speech - noise))
}

/// Clipping cuts the waves off at one level, so many samples share the peak; in clean speech only a few
/// come near it. The level itself says nothing: a microphone that is amplified in software goes above 1
/// undamaged, and one that clipped can have been turned down afterwards.
fn is_clipped(samples: &[f32], peak: f32) -> bool {
    let at_peak = samples.iter().filter(|s| s.abs() > peak * 0.99).count();
    at_peak as f32 > samples.len() as f32 * 0.001
}

pub fn clean(samples: &[f32], sample_rate: u32) -> Result<Cleaned> {
    if (samples.len() as f64) < sample_rate as f64 * 0.5 {
        bail!("The recording is too short.");
    }
    let levels = loudness(samples, sample_rate);
    let Some((frames, signal_to_noise)) = speech_frames(&levels) else {
        bail!("No speech was found. Check that the right microphone is selected and not muted.");
    };
    let frame = (sample_rate as f64 * FRAME_SECONDS) as usize;
    let margin = |seconds: f64| (seconds * sample_rate as f64) as usize;
    let start = (frames.start * frame).saturating_sub(margin(0.12));
    let end = (frames.end * frame + margin(0.2)).min(samples.len());
    let mut out = samples[start..end].to_vec();
    let peak = out.iter().fold(0.0f32, |m, s| m.max(s.abs()));
    let clipped = is_clipped(&out, peak);
    let gain = (TARGET_PEAK / peak.max(1e-6)).min(MAX_GAIN);
    let fade = margin(0.01);
    let len = out.len();
    for (i, sample) in out.iter_mut().enumerate() {
        let edge = (i.min(len - 1 - i) as f32 / fade as f32).min(1.0);
        *sample *= gain * edge;
    }
    Ok(Cleaned { samples: out, sample_rate, signal_to_noise, clipped })
}

#[cfg(test)]
mod tests {
    use super::*;

    const RATE: u32 = 16_000;

    fn tone(seconds: f64, level: f32) -> Vec<f32> {
        (0..(seconds * RATE as f64) as usize).map(|i| (i as f32 * 0.2).sin() * level).collect()
    }

    /// Like speech, it gets louder and softer.
    fn voice(seconds: f64, level: f32) -> Vec<f32> {
        let swell = |i: usize| 0.2 + 0.8 * (i as f32 / RATE as f32 % 1.0);
        tone(seconds, level).iter().enumerate().map(|(i, s)| s * swell(i)).collect()
    }

    #[test]
    fn cuts_a_thump_and_silence() {
        let parts = [tone(0.1, 0.9), tone(2.0, 0.001), voice(4.0, 0.2), tone(1.5, 0.001)];
        let cleaned = clean(&parts.concat(), RATE).unwrap();
        assert!((4.0..4.5).contains(&cleaned.seconds()), "{}", cleaned.seconds());
        let peak = cleaned.samples.iter().fold(0.0f32, |m, s| m.max(s.abs()));
        assert!((peak - TARGET_PEAK).abs() < 0.02);
        assert!(cleaned.advice().is_none());
    }

    #[test]
    fn tells_clipping_from_a_high_level() {
        let clip =
            |level: f32| voice(5.0, 1.0).iter().map(|s| s.clamp(-0.6, 0.6) * level).collect();
        let clipped = |samples: Vec<f32>| clean(&samples, RATE).unwrap().clipped;
        assert!(!clipped(voice(5.0, 0.5)));
        assert!(!clipped(voice(5.0, 2.6)));
        assert!(clipped(clip(1.0)));
        assert!(clipped(clip(0.3)));
        assert!(clipped(clip(2.6)));
    }

    #[test]
    fn keeps_a_pause_between_phrases() {
        let parts = [tone(2.0, 0.2), tone(1.0, 0.001), tone(2.0, 0.2), tone(0.5, 0.001)];
        assert!(clean(&parts.concat(), RATE).unwrap().seconds() > 5.0);
    }

    #[test]
    fn refuses_silence_and_steady_noise() {
        assert!(clean(&tone(3.0, 0.0), RATE).is_err());
        assert!(clean(&tone(3.0, 0.01), RATE).is_err());
        assert!(clean(&[], RATE).is_err());
    }
}
