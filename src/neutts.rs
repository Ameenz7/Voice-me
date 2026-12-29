//! Safe wrapper over the native NeuTTS Mini 1 runtime, and the backend trait the app talks to.
use std::{
    ffi::{CStr, CString, c_char, c_int, c_void},
    ops::Range,
    panic::{AssertUnwindSafe, catch_unwind},
    path::{Path, PathBuf},
    ptr,
};

use anyhow::{Context, Result, bail};

use crate::ffi;

pub const SAMPLE_RATE: u32 = 24_000;

/// What a backend needs to speak in a voice.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VoiceSource {
    pub path: PathBuf,
    pub transcript: String,
    pub language: String,
}

/// Receives audio and word timings while speech is being made.
pub trait SpeechSink {
    /// Return false to stop.
    fn audio(&mut self, samples: &[f32]) -> bool;
    /// `source` is the byte range of the text that this word reads.
    fn word(&mut self, source: Range<usize>, start: f64, end: f64);
}

/// The seam that keeps the inference engine replaceable. Lives on the inference thread.
pub trait SpeechBackend {
    fn speak(
        &mut self,
        voice: &VoiceSource,
        text: &str,
        language: &str,
        seed: u64,
        sink: &mut dyn SpeechSink,
    ) -> Result<()>;

    /// Writes a reusable voice file and returns advice about the recording.
    fn create_voice(
        &mut self,
        samples: &[f32],
        sample_rate: u32,
        transcript: &str,
        language: &str,
        out: &Path,
    ) -> Result<Vec<&'static str>>;
}

pub struct NeuTts {
    model: *mut ffi::Model,
    voice: Option<(VoiceSource, *mut ffi::Voice)>,
    encoder: PathBuf,
}

fn c_path(path: &Path) -> Result<CString> {
    use std::os::unix::ffi::OsStrExt;
    CString::new(path.as_os_str().as_bytes()).context("the path contains a NUL byte")
}

fn c_text(text: &str) -> CString {
    CString::new(text.replace('\0', " ")).expect("NUL bytes were replaced")
}

fn check(status: c_int) -> Result<()> {
    if status == 0 {
        return Ok(());
    }
    let message = unsafe { CStr::from_ptr(ffi::neutts_last_error()) }.to_string_lossy();
    if message.is_empty() {
        bail!("the speech engine failed (status {status})");
    }
    bail!("{message}")
}

pub fn version() -> String {
    unsafe { CStr::from_ptr(ffi::neutts_version()) }.to_string_lossy().into_owned()
}

impl NeuTts {
    /// `threads` of 0 uses the runtime's own choice for this processor.
    pub fn open(models: &Path, data: &Path, threads: usize) -> Result<Self> {
        let backbone = c_path(&models.join(crate::models::BACKBONE))?;
        let decoder = c_path(&models.join(crate::models::DECODER))?;
        let data = c_path(data)?;
        let mut model = ptr::null_mut();
        unsafe {
            let mut options = ffi::neutts_options_default();
            options.n_threads = threads as c_int;
            options.data_dir = data.as_ptr();
            options.telemetry = 0;
            check(ffi::neutts_model_open(
                backbone.as_ptr(),
                decoder.as_ptr(),
                &options,
                &mut model,
            ))?;
        }
        Ok(Self { model, voice: None, encoder: models.join(crate::models::ENCODER) })
    }

    fn open_voice(&mut self, source: &VoiceSource) -> Result<*mut ffi::Voice> {
        if let Some((current, voice)) = &self.voice
            && current == source
        {
            return Ok(*voice);
        }
        self.close_voice();
        let (path, transcript, language) =
            (c_path(&source.path)?, c_text(&source.transcript), c_text(&source.language));
        let mut voice = ptr::null_mut();
        check(unsafe {
            ffi::neutts_voice_open(
                self.model,
                path.as_ptr(),
                transcript.as_ptr(),
                language.as_ptr(),
                &mut voice,
            )
        })?;
        self.voice = Some((source.clone(), voice));
        Ok(voice)
    }

    fn close_voice(&mut self) {
        if let Some((_, voice)) = self.voice.take() {
            unsafe { ffi::neutts_voice_close(voice) }
        }
    }
}

impl Drop for NeuTts {
    fn drop(&mut self) {
        self.close_voice();
        unsafe { ffi::neutts_model_close(self.model) }
    }
}

struct StreamState<'a> {
    sink: &'a mut dyn SpeechSink,
    sources: Vec<Range<usize>>,
}

// Unwinding across C is undefined behaviour, so every callback catches panics.
extern "C" fn on_audio(samples: *const f32, n: usize, user: *mut c_void) -> c_int {
    catch_unwind(AssertUnwindSafe(|| {
        let state = unsafe { &mut *(user as *mut StreamState) };
        if n == 0 || samples.is_null() {
            return 1;
        }
        state.sink.audio(unsafe { std::slice::from_raw_parts(samples, n) }) as c_int
    }))
    .unwrap_or(0)
}

extern "C" fn on_sources(n: c_int, begins: *const usize, ends: *const usize, user: *mut c_void) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        if n <= 0 {
            return;
        }
        let state = unsafe { &mut *(user as *mut StreamState) };
        let (begins, ends) = unsafe {
            (
                std::slice::from_raw_parts(begins, n as usize),
                std::slice::from_raw_parts(ends, n as usize),
            )
        };
        state.sources = begins.iter().zip(ends).map(|(b, e)| *b..*e).collect();
    }));
}

extern "C" fn on_word(index: c_int, _: *const c_char, start: f64, end: f64, user: *mut c_void) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        let state = unsafe { &mut *(user as *mut StreamState) };
        if let Some(source) = state.sources.get(index as usize).cloned() {
            state.sink.word(source, start, end);
        }
    }));
}

impl SpeechBackend for NeuTts {
    fn speak(
        &mut self,
        voice: &VoiceSource,
        text: &str,
        language: &str,
        seed: u64,
        sink: &mut dyn SpeechSink,
    ) -> Result<()> {
        let voice = self.open_voice(voice)?;
        let (text, language) = (c_text(text), c_text(language));
        let mut state = StreamState { sink, sources: Vec::new() };
        let mut audio = ptr::null_mut();
        let status = unsafe {
            let mut options = ffi::neutts_stream_options_default();
            options.sentences = 1;
            ffi::neutts_synthesize_stream_ex(
                self.model,
                voice,
                text.as_ptr(),
                language.as_ptr(),
                seed,
                &options,
                on_audio,
                Some(on_sources),
                Some(on_word),
                &mut state as *mut _ as *mut c_void,
                &mut audio,
            )
        };
        let cut_short = !audio.is_null() && unsafe { ffi::neutts_audio_cut_short(audio) } == 1;
        if !audio.is_null() {
            unsafe { ffi::neutts_audio_free(audio) }
        }
        check(status)?;
        if cut_short {
            bail!(
                "a sentence is longer than 30 seconds of speech; split it into shorter sentences"
            );
        }
        Ok(())
    }

    fn create_voice(
        &mut self,
        samples: &[f32],
        sample_rate: u32,
        transcript: &str,
        language: &str,
        out: &Path,
    ) -> Result<Vec<&'static str>> {
        let (encoder, out) = (c_path(&self.encoder)?, c_path(out)?);
        let (transcript, language) = (c_text(transcript), c_text(language));
        let mut warnings = 0u32;
        check(unsafe {
            ffi::neutts_voice_create_ex(
                self.model,
                encoder.as_ptr(),
                samples.as_ptr(),
                samples.len(),
                sample_rate as c_int,
                transcript.as_ptr(),
                language.as_ptr(),
                out.as_ptr(),
                &mut warnings,
            )
        })?;
        Ok(describe_warnings(warnings))
    }
}

fn describe_warnings(bits: u32) -> Vec<&'static str> {
    const TEXT: [&str; 8] = [
        "There are under 3 seconds of speech, so the voice may sound less like the speaker.",
        "There are over 15 seconds of speech, which makes every generation slower.",
        "There may be a noise just before the first word or after the last.",
        "Some word timings may be off.",
        "The transcript doesn't seem to match what is said.",
        "The recording has steady background noise, which the voice will copy.",
        "The recording has phone-call quality, which the voice will copy.",
        "The recording has a lot of echo, which the voice will copy.",
    ];
    TEXT.iter().enumerate().filter(|(i, _)| bits & (1 << i) != 0).map(|(_, text)| *text).collect()
}
