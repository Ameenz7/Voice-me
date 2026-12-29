//! Playback. A feeder thread moves samples from the track into a lock-free ring; the audio callback
//! only reads that ring and a few atomics, so it never locks, allocates or waits.
use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicUsize, Ordering},
        mpsc::{self, Receiver, RecvTimeoutError, Sender},
    },
    thread,
    time::{Duration, Instant},
};

use anyhow::{Context, Result};
use cpal::{
    BufferSize, Stream, StreamConfig,
    traits::{DeviceTrait, StreamTrait},
};

use super::{Direction, find_device, track::Track};

const TICK: Duration = Duration::from_millis(4);
/// Lets the sound server play what it has buffered before the stream is suspended.
const TAIL: Duration = Duration::from_millis(400);
const RING_SECONDS: f32 = 0.25;

enum Command {
    Play(Arc<Track>, usize),
    Resume,
    Seek(usize),
    Stop,
    Device(Option<String>),
}

/// Shared with the audio callback: atomics only.
#[derive(Default)]
struct Shared {
    paused: AtomicBool,
    /// The feeder raises `flush`; the callback empties the ring and copies it to `flushed`.
    flush: AtomicU64,
    flushed: AtomicU64,
    played: AtomicUsize,
    volume: AtomicU32,
    failed: AtomicBool,
}

struct Status {
    active: AtomicBool,
    position: AtomicUsize,
    error: Mutex<Option<String>>,
}

pub struct Player {
    commands: Sender<Command>,
    shared: Arc<Shared>,
    status: Arc<Status>,
}

impl Player {
    pub fn new(device: Option<String>, volume: f32) -> Self {
        let (commands, receiver) = mpsc::channel();
        let shared = Arc::new(Shared::default());
        shared.volume.store(volume.to_bits(), Ordering::Relaxed);
        let status = Arc::new(Status {
            active: AtomicBool::new(false),
            position: AtomicUsize::new(0),
            error: Mutex::new(None),
        });
        let feeder = Feeder {
            shared: shared.clone(),
            status: status.clone(),
            device,
            output: None,
            current: None,
            finished_at: None,
        };
        thread::Builder::new()
            .name("playback".into())
            .spawn(move || feeder.run(receiver))
            .expect("can't start the playback thread");
        Self { commands, shared, status }
    }

    pub fn play(&self, track: Arc<Track>, from: usize) {
        self.shared.paused.store(false, Ordering::Release);
        self.status.position.store(from, Ordering::Release);
        self.status.active.store(true, Ordering::Release);
        let _ = self.commands.send(Command::Play(track, from));
    }

    pub fn pause(&self) {
        self.shared.paused.store(true, Ordering::Release);
    }

    pub fn resume(&self) {
        self.shared.paused.store(false, Ordering::Release);
        let _ = self.commands.send(Command::Resume);
    }

    pub fn stop(&self) {
        self.status.active.store(false, Ordering::Release);
        self.status.position.store(0, Ordering::Release);
        let _ = self.commands.send(Command::Stop);
    }

    pub fn seek(&self, sample: usize) {
        self.status.position.store(sample, Ordering::Release);
        let _ = self.commands.send(Command::Seek(sample));
    }

    pub fn set_device(&self, id: Option<String>) {
        let _ = self.commands.send(Command::Device(id));
    }

    pub fn set_volume(&self, volume: f32) {
        self.shared.volume.store(volume.clamp(0.0, 1.0).to_bits(), Ordering::Relaxed);
    }

    /// Playing or paused, as opposed to stopped or finished.
    pub fn is_active(&self) -> bool {
        self.status.active.load(Ordering::Acquire)
    }

    pub fn is_paused(&self) -> bool {
        self.shared.paused.load(Ordering::Acquire)
    }

    pub fn position(&self) -> usize {
        self.status.position.load(Ordering::Acquire)
    }

    pub fn take_error(&self) -> Option<String> {
        self.status.error.lock().ok()?.take()
    }
}

struct Output {
    stream: Stream,
    ring: rtrb::Producer<f32>,
    sample_rate: u32,
    running: bool,
}

struct Current {
    track: Arc<Track>,
    /// Where the samples since the last flush started.
    base: usize,
    fed: usize,
}

struct Feeder {
    shared: Arc<Shared>,
    status: Arc<Status>,
    device: Option<String>,
    output: Option<Output>,
    current: Option<Current>,
    finished_at: Option<Instant>,
}

impl Feeder {
    fn run(mut self, commands: Receiver<Command>) {
        loop {
            let idle = self.current.is_none() && self.finished_at.is_none();
            let command = if idle {
                match commands.recv() {
                    Ok(command) => Some(command),
                    Err(_) => return,
                }
            } else {
                match commands.recv_timeout(TICK) {
                    Ok(command) => Some(command),
                    Err(RecvTimeoutError::Timeout) => None,
                    Err(RecvTimeoutError::Disconnected) => return,
                }
            };
            let result = match command {
                Some(command) => self.handle(command),
                None => Ok(()),
            };
            if let Err(error) = result.and_then(|()| self.feed()) {
                self.fail(error);
            }
        }
    }

    fn fail(&mut self, error: anyhow::Error) {
        self.output = None;
        self.current = None;
        self.finished_at = None;
        self.status.active.store(false, Ordering::Release);
        if let Ok(mut slot) = self.status.error.lock() {
            *slot = Some(format!("{error:#}"));
        }
    }

    fn handle(&mut self, command: Command) -> Result<()> {
        match command {
            Command::Play(track, from) => {
                self.finished_at = None;
                self.current = Some(Current { track, base: from, fed: from });
                self.start()?;
            }
            Command::Seek(to) => {
                if let Some(current) = &mut self.current {
                    let to = to.min(current.track.len());
                    (current.base, current.fed) = (to, to);
                    self.flush();
                }
            }
            Command::Resume => {}
            Command::Stop => {
                self.current = None;
                self.flush();
                self.finished_at = Some(Instant::now());
            }
            Command::Device(id) => {
                self.device = id;
                self.output = None;
                if let Some(current) = &mut self.current {
                    current.base = self.status.position.load(Ordering::Acquire);
                    current.fed = current.base;
                    self.start()?;
                }
            }
        }
        Ok(())
    }

    fn start(&mut self) -> Result<()> {
        let Some(current) = &self.current else { return Ok(()) };
        let rate = current.track.sample_rate;
        if self.shared.failed.swap(false, Ordering::AcqRel)
            || self.output.as_ref().is_none_or(|o| o.sample_rate != rate)
        {
            self.output = None; // closes the old stream first
            self.output = Some(open(self.device.as_deref(), rate, self.shared.clone())?);
        }
        self.flush();
        let output = self.output.as_mut().unwrap();
        if !output.running {
            output.stream.play().context("can't start audio output")?;
            output.running = true;
        }
        Ok(())
    }

    /// Asks the callback to drop what is queued. Nothing is fed until it has.
    fn flush(&self) {
        self.shared.flush.fetch_add(1, Ordering::AcqRel);
    }

    fn feed(&mut self) -> Result<()> {
        if self.shared.failed.load(Ordering::Acquire) && self.current.is_some() {
            anyhow::bail!("the audio device stopped working");
        }
        if let Some(at) = self.finished_at
            && at.elapsed() > TAIL
        {
            self.finished_at = None;
            if let Some(output) = &mut self.output {
                let _ = output.stream.pause();
                output.running = false;
            }
        }
        let (Some(current), Some(output)) = (&mut self.current, &mut self.output) else {
            return Ok(());
        };
        if self.shared.flushed.load(Ordering::Acquire) != self.shared.flush.load(Ordering::Acquire)
        {
            return Ok(());
        }
        // Read before the length: audio added in between is then picked up on the next tick.
        let complete = current.track.is_complete();
        let mut block = [0.0f32; 1024];
        loop {
            let room = output.ring.slots().min(block.len());
            let n = current.track.read(current.fed, &mut block[..room]);
            if n == 0 {
                break;
            }
            let (pushed, _) = output.ring.push_partial_slice(&block[..n]);
            current.fed += pushed.len();
        }
        let position = current.base + self.shared.played.load(Ordering::Acquire);
        self.status.position.store(position, Ordering::Release);
        if complete && current.fed >= current.track.len() && position >= current.fed {
            self.current = None;
            self.finished_at = Some(Instant::now());
            self.status.active.store(false, Ordering::Release);
        }
        Ok(())
    }
}

fn open(device: Option<&str>, sample_rate: u32, shared: Arc<Shared>) -> Result<Output> {
    let device = find_device(Direction::Output, device)?;
    let (ring, mut queue) =
        rtrb::RingBuffer::<f32>::new((sample_rate as f32 * RING_SECONDS) as usize);
    let config = StreamConfig {
        channels: 2,
        sample_rate,
        // 20 ms: quick to respond, and long enough for a loaded machine.
        buffer_size: BufferSize::Fixed(sample_rate / 50),
    };
    let failed = shared.clone();
    // Fades over a few milliseconds, so that pausing and seeking don't click.
    let step = 1.0 / (sample_rate as f32 * 0.005);
    let mut gain = 0.0f32;
    let stream = device
        .build_output_stream(
            config,
            move |out: &mut [f32], _| {
                let wanted = shared.flush.load(Ordering::Acquire);
                if shared.flushed.load(Ordering::Relaxed) != wanted {
                    let queued = queue.slots();
                    if let Ok(chunk) = queue.read_chunk(queued) {
                        chunk.commit_all();
                    }
                    shared.played.store(0, Ordering::Release);
                    shared.flushed.store(wanted, Ordering::Release);
                    gain = 0.0;
                }
                let paused = shared.paused.load(Ordering::Acquire);
                let volume = f32::from_bits(shared.volume.load(Ordering::Relaxed));
                let mut played = 0;
                for frame in out.as_chunks_mut::<2>().0 {
                    let target = if paused { 0.0 } else { 1.0 };
                    gain += (target - gain).clamp(-step, step);
                    let sample = if paused && gain <= 0.0 {
                        0.0
                    } else if let Ok(sample) = queue.pop() {
                        played += 1;
                        sample * gain * volume
                    } else {
                        0.0
                    };
                    frame.fill(sample);
                }
                shared.played.fetch_add(played, Ordering::AcqRel);
            },
            move |error: cpal::Error| {
                if !matches!(error.kind(), cpal::ErrorKind::Xrun) {
                    failed.failed.store(true, Ordering::Release);
                }
            },
            Some(Duration::from_secs(3)),
        )
        .context("can't open the audio output")?;
    Ok(Output { stream, ring, sample_rate, running: false })
}
