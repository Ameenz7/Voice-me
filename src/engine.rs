//! The inference thread. It owns the model; the interface sends it jobs and gets events back.
use std::{
    ops::Range,
    path::PathBuf,
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
        mpsc::{self, Receiver, Sender},
    },
    thread,
    time::Instant,
};

use anyhow::Result;
use futures::channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};

use crate::{
    audio::{
        process::Cleaned,
        track::{Track, Word},
    },
    neutts::{NeuTts, SAMPLE_RATE, SpeechBackend, SpeechSink, VoiceSource},
    store::Store,
    text,
};

const PARAGRAPH_PAUSE: f64 = 0.35;

#[derive(Clone, Debug)]
pub struct EngineConfig {
    pub models: PathBuf,
    pub data: PathBuf,
    pub threads: usize,
}

pub struct SpeechJob {
    pub id: u64,
    pub text: String,
    pub language: String,
    pub voice: VoiceSource,
    pub seed: u64,
    /// The audio goes here as it is made.
    pub track: Arc<Track>,
    pub cancel: Arc<AtomicBool>,
}

pub struct CloneJob {
    pub name: String,
    pub language: String,
    pub transcript: String,
    pub recording: Cleaned,
}

#[derive(Debug)]
pub struct SpeechStats {
    pub first_audio_ms: f64,
    pub total_ms: f64,
    pub audio_seconds: f64,
}

#[derive(Debug)]
pub enum Event {
    Loading,
    Loaded { ms: f64 },
    LoadFailed(String),
    SpeechDone { id: u64, cancelled: bool, result: Result<SpeechStats, String> },
    CloneDone(Result<(String, Vec<&'static str>), String>),
}

enum Job {
    Load(EngineConfig),
    Speak(SpeechJob),
    Clone(CloneJob, Store),
}

#[derive(Clone)]
pub struct Engine {
    jobs: Sender<Job>,
}

impl Engine {
    pub fn start() -> (Self, UnboundedReceiver<Event>) {
        let (jobs, receiver) = mpsc::channel();
        let (events, stream) = unbounded();
        thread::Builder::new()
            .name("inference".into())
            .spawn(move || run(receiver, events))
            .expect("can't start the inference thread");
        (Self { jobs }, stream)
    }

    /// Opens the model, or opens it again with other settings.
    pub fn load(&self, config: EngineConfig) {
        let _ = self.jobs.send(Job::Load(config));
    }

    pub fn speak(&self, job: SpeechJob) {
        let _ = self.jobs.send(Job::Speak(job));
    }

    pub fn clone_voice(&self, job: CloneJob, store: Store) {
        let _ = self.jobs.send(Job::Clone(job, store));
    }
}

fn run(jobs: Receiver<Job>, events: UnboundedSender<Event>) {
    let mut backend: Option<Box<dyn SpeechBackend>> = None;
    let not_ready = || "The speech model isn't loaded.".to_owned();
    for job in jobs {
        let event = match job {
            Job::Load(config) => {
                backend = None; // frees the old model first
                let _ = events.unbounded_send(Event::Loading);
                let started = Instant::now();
                match NeuTts::open(&config.models, &config.data, config.threads) {
                    Ok(model) => {
                        backend = Some(Box::new(model));
                        Event::Loaded { ms: ms_since(started) }
                    }
                    Err(error) => Event::LoadFailed(format!("{error:#}")),
                }
            }
            Job::Speak(job) => {
                let result = match &mut backend {
                    Some(backend) => speak(backend.as_mut(), &job).map_err(|e| format!("{e:#}")),
                    None => Err(not_ready()),
                };
                job.track.finish();
                let cancelled = job.cancel.load(Ordering::Acquire);
                Event::SpeechDone { id: job.id, cancelled, result }
            }
            Job::Clone(job, store) => Event::CloneDone(match &mut backend {
                Some(backend) => {
                    let recording = &job.recording;
                    store
                        .create_voice(
                            &job.name,
                            &job.language,
                            &job.transcript,
                            (&recording.samples, recording.sample_rate),
                            |path| {
                                backend.create_voice(
                                    &recording.samples,
                                    recording.sample_rate,
                                    &job.transcript,
                                    &job.language,
                                    path,
                                )
                            },
                        )
                        .map_err(|e| format!("{e:#}"))
                }
                None => Err(not_ready()),
            }),
        };
        if events.unbounded_send(event).is_err() {
            return;
        }
    }
}

fn ms_since(start: Instant) -> f64 {
    start.elapsed().as_secs_f64() * 1000.0
}

struct TrackSink<'a> {
    track: &'a Track,
    cancel: &'a AtomicBool,
    started: Instant,
    first_audio_ms: Option<f64>,
    /// Where the current piece starts, in the text and in the audio.
    text_offset: usize,
    time_offset: f64,
}

impl SpeechSink for TrackSink<'_> {
    fn audio(&mut self, samples: &[f32]) -> bool {
        if self.cancel.load(Ordering::Acquire) {
            return false;
        }
        self.first_audio_ms.get_or_insert_with(|| ms_since(self.started));
        self.track.push(samples);
        true
    }

    fn word(&mut self, source: Range<usize>, start: f64, end: f64) {
        self.track.push_word(Word {
            source: source.start + self.text_offset..source.end + self.text_offset,
            start: start + self.time_offset,
            end: end + self.time_offset,
        });
    }
}

fn speak(backend: &mut dyn SpeechBackend, job: &SpeechJob) -> Result<SpeechStats> {
    let started = Instant::now();
    let mut sink = TrackSink {
        track: &job.track,
        cancel: &job.cancel,
        started,
        first_audio_ms: None,
        text_offset: 0,
        time_offset: 0.0,
    };
    for piece in text::split(&job.text) {
        if job.cancel.load(Ordering::Acquire) {
            break;
        }
        sink.text_offset = piece.range.start;
        sink.time_offset = job.track.duration();
        let text = &job.text[piece.range];
        backend.speak(&job.voice, text, &job.language, job.seed, &mut sink)?;
        if piece.paragraph_end {
            job.track.push(&vec![0.0; (PARAGRAPH_PAUSE * SAMPLE_RATE as f64) as usize]);
        }
    }
    Ok(SpeechStats {
        first_audio_ms: sink.first_audio_ms.unwrap_or(0.0),
        total_ms: ms_since(started),
        audio_seconds: job.track.duration(),
    })
}
