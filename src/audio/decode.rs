//! Reads audio files the user imports, and writes WAV.
use std::{fs::File, path::Path};

use anyhow::{Context, Result, bail};
use symphonia::core::{
    audio::SampleBuffer, codecs::DecoderOptions, errors::Error, formats::FormatOptions,
    io::MediaSourceStream, meta::MetadataOptions, probe::Hint,
};

pub const EXTENSIONS: &str = "WAV, MP3, FLAC, OGG or M4A";
/// Enough to find a good sample in, without filling the memory with a podcast.
const MAX_SECONDS: usize = 120;

/// Decodes to mono. Returns the samples and their rate.
pub fn read(path: &Path) -> Result<(Vec<f32>, u32)> {
    let file = File::open(path).with_context(|| format!("can't open {}", path.display()))?;
    let mut hint = Hint::new();
    if let Some(extension) = path.extension().and_then(|e| e.to_str()) {
        hint.with_extension(extension);
    }
    let mut format = symphonia::default::get_probe()
        .format(
            &hint,
            MediaSourceStream::new(Box::new(file), Default::default()),
            &FormatOptions::default(),
            &MetadataOptions::default(),
        )
        .with_context(|| format!("this isn't an audio file that can be read; use {EXTENSIONS}"))?
        .format;
    let track = format.default_track().context("the file has no audio")?;
    let id = track.id;
    let mut decoder = symphonia::default::get_codecs()
        .make(&track.codec_params, &DecoderOptions::default())
        .with_context(|| format!("this audio format isn't supported; use {EXTENSIONS}"))?;
    let (mut out, mut rate) = (Vec::new(), 0u32);
    loop {
        let packet = match format.next_packet() {
            Ok(packet) => packet,
            Err(Error::IoError(e)) if e.kind() == std::io::ErrorKind::UnexpectedEof => break,
            Err(Error::ResetRequired) => break,
            Err(error) => return Err(error).context("the file is damaged"),
        };
        if packet.track_id() != id {
            continue;
        }
        match decoder.decode(&packet) {
            Ok(decoded) => {
                let spec = *decoded.spec();
                rate = spec.rate;
                let channels = spec.channels.count().max(1);
                let mut buffer = SampleBuffer::<f32>::new(decoded.capacity() as u64, spec);
                buffer.copy_interleaved_ref(decoded);
                out.extend(
                    buffer
                        .samples()
                        .chunks_exact(channels)
                        .map(|frame| frame.iter().sum::<f32>() / channels as f32),
                );
            }
            Err(Error::DecodeError(_)) => continue,
            Err(error) => return Err(error).context("the file is damaged"),
        }
        if rate > 0 && out.len() > MAX_SECONDS * rate as usize {
            bail!("the file is longer than {MAX_SECONDS} seconds; use a clip of 5 to 8 seconds");
        }
    }
    if out.is_empty() || rate < 8000 {
        bail!("the file has no usable audio");
    }
    Ok((out, rate))
}

/// Reads a file that `write_wav` made, of any length.
pub fn read_wav(path: &Path) -> Result<(Vec<f32>, u32)> {
    let mut reader =
        hound::WavReader::open(path).with_context(|| format!("can't open {}", path.display()))?;
    let rate = reader.spec().sample_rate;
    let samples = reader
        .samples::<i16>()
        .map(|sample| Ok(sample? as f32 / i16::MAX as f32))
        .collect::<Result<Vec<f32>>>()?;
    Ok((samples, rate))
}

/// 16-bit mono WAV, which every program can open. Written beside the target first, so that a
/// failure never leaves half a file.
pub fn write_wav(path: &Path, samples: &[f32], sample_rate: u32) -> Result<()> {
    let part = path.with_extension("wav.part");
    let spec = hound::WavSpec {
        channels: 1,
        sample_rate,
        bits_per_sample: 16,
        sample_format: hound::SampleFormat::Int,
    };
    let write = || -> Result<()> {
        let mut writer = hound::WavWriter::create(&part, spec)?;
        for sample in samples {
            writer.write_sample((sample.clamp(-1.0, 1.0) * i16::MAX as f32).round() as i16)?;
        }
        writer.finalize()?;
        std::fs::rename(&part, path)?;
        Ok(())
    };
    write()
        .inspect_err(|_| drop(std::fs::remove_file(&part)))
        .with_context(|| format!("can't write {}", path.display()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn wav_round_trip() {
        let path = std::env::temp_dir().join(format!("voice-me-test-{}.wav", std::process::id()));
        let samples: Vec<f32> = (0..4800).map(|i| (i as f32 * 0.05).sin() * 0.5).collect();
        write_wav(&path, &samples, 24_000).unwrap();
        let (back, rate) = read(&path).unwrap();
        std::fs::remove_file(&path).unwrap();
        assert_eq!((back.len(), rate), (samples.len(), 24_000));
        assert!(back.iter().zip(&samples).all(|(a, b)| (a - b).abs() < 1e-3));
    }
}
