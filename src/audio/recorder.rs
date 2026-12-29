//! Microphone recording. The callback writes to a lock-free ring; a thread collects from it.
use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU32, Ordering},
        mpsc,
    },
    thread::{self, JoinHandle},
    time::Duration,
};

use anyhow::{Context, Result, anyhow, bail};
use cpal::{
    BufferSize, StreamConfig,
    traits::{DeviceTrait, StreamTrait},
};

use super::{Direction, find_device, track::Track};

pub const SAMPLE_RATE: u32 = 48_000;
pub const MAX_SECONDS: f64 = 20.0;
/// Many microphones thump when they switch on, so the first moment is thrown away.
const SETTLE_SECONDS: f64 = 0.8;

pub struct Recorder {
    /// What has been recorded so far; it grows while recording.
    pub track: Arc<Track>,
    ready: Arc<AtomicBool>,
    stop: Arc<AtomicBool>,
    level: Arc<AtomicU32>,
    error: Arc<Mutex<Option<String>>>,
    thread: Option<JoinHandle<()>>,
}

impl Recorder {
    /// Opens the microphone. This can take a moment: call it off the UI thread.
    pub fn start(device: Option<&str>) -> Result<Self> {
        let device_id = device.map(str::to_owned);
        let track = Arc::new(Track::new(SAMPLE_RATE));
        let (ready, stop) = (Arc::new(AtomicBool::new(false)), Arc::new(AtomicBool::new(false)));
        let level = Arc::new(AtomicU32::new(0));
        let error = Arc::new(Mutex::new(None));
        let (opened, wait) = mpsc::channel::<Result<()>>();
        let thread = {
            let (track, ready, stop) = (track.clone(), ready.clone(), stop.clone());
            let (level, error) = (level.clone(), error.clone());
            thread::Builder::new().name("recording".into()).spawn(move || {
                let (stream, mut queue, failed) = match open(device_id.as_deref()) {
                    Ok(parts) => {
                        let _ = opened.send(Ok(()));
                        parts
                    }
                    Err(problem) => {
                        let _ = opened.send(Err(problem));
                        return;
                    }
                };
                let mut settle = (SETTLE_SECONDS * SAMPLE_RATE as f64) as usize;
                let limit = (MAX_SECONDS * SAMPLE_RATE as f64) as usize;
                let mut block = Vec::with_capacity(SAMPLE_RATE as usize);
                loop {
                    let stopping = stop.load(Ordering::Acquire);
                    block.clear();
                    while let Ok(sample) = queue.pop() {
                        block.push(sample);
                    }
                    let skip = settle.min(block.len());
                    settle -= skip;
                    if settle == 0 {
                        ready.store(true, Ordering::Release);
                    }
                    let fresh = &block[skip..];
                    let fresh = &fresh[..fresh.len().min(limit - track.len())];
                    if !fresh.is_empty() {
                        let peak = fresh.iter().fold(0.0f32, |m, s| m.max(s.abs()));
                        let previous = f32::from_bits(level.load(Ordering::Relaxed));
                        level.store(peak.max(previous * 0.8).to_bits(), Ordering::Relaxed);
                        track.push(fresh);
                    }
                    if failed.load(Ordering::Acquire) {
                        *error.lock().unwrap_or_else(|p| p.into_inner()) =
                            Some("the microphone stopped working".to_owned());
                        break;
                    }
                    if stopping || track.len() >= limit {
                        break;
                    }
                    thread::sleep(Duration::from_millis(15));
                }
                drop(stream);
                track.finish();
            })?
        };
        wait.recv_timeout(Duration::from_secs(8))
            .map_err(|_| anyhow!("the microphone didn't respond"))??;
        Ok(Self { track, ready, stop, level, error, thread: Some(thread) })
    }

    /// The microphone has settled, and what is said from now on is kept.
    pub fn is_ready(&self) -> bool {
        self.ready.load(Ordering::Acquire)
    }

    pub fn level(&self) -> f32 {
        f32::from_bits(self.level.load(Ordering::Relaxed))
    }

    /// Stopped by itself: the time limit, or an error.
    pub fn is_finished(&self) -> bool {
        self.track.is_complete()
    }

    pub fn finish(mut self) -> Result<Arc<Track>> {
        self.stop.store(true, Ordering::Release);
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
        if let Some(error) = self.error.lock().unwrap_or_else(|p| p.into_inner()).take() {
            bail!(error);
        }
        Ok(self.track.clone())
    }
}

impl Drop for Recorder {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::Release);
    }
}

type Opened = (cpal::Stream, rtrb::Consumer<f32>, Arc<AtomicBool>);

fn open(device: Option<&str>) -> Result<Opened> {
    let device = find_device(Direction::Input, device)?;
    let (mut ring, queue) = rtrb::RingBuffer::<f32>::new(SAMPLE_RATE as usize * 2);
    let failed = Arc::new(AtomicBool::new(false));
    let config = StreamConfig {
        channels: 1,
        sample_rate: SAMPLE_RATE,
        buffer_size: BufferSize::Fixed(SAMPLE_RATE / 50),
    };
    let on_error = failed.clone();
    let stream = device
        .build_input_stream(
            config,
            move |input: &[f32], _| {
                let _ = ring.push_partial_slice(input);
            },
            move |error: cpal::Error| {
                if !matches!(error.kind(), cpal::ErrorKind::Xrun) {
                    on_error.store(true, Ordering::Release);
                }
            },
            Some(Duration::from_secs(5)),
        )
        .context("can't open the microphone")?;
    stream.play().context("can't start the microphone")?;
    Ok((stream, queue, failed))
}
