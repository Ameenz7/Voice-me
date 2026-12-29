//! Runs the engine and the player without the interface: `cargo run --release --example core_check`.
use futures::{StreamExt, executor::block_on};
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::{Duration, Instant},
};
use voice_me::{
    audio::{self, player::Player, track::Track},
    engine::*,
    neutts, paths,
    store::Store,
};

fn main() -> anyhow::Result<()> {
    let store = Store::open()?;
    println!("engine {}", neutts::version());
    println!("outputs {:?}", audio::devices(audio::Direction::Output)?);
    println!("inputs {:?}", audio::devices(audio::Direction::Input)?);
    let (engine, mut events) = Engine::start();
    engine.load(EngineConfig {
        models: store.models_dir(),
        data: paths::engine_data(),
        threads: 0,
    });
    println!("{:?} {:?}", block_on(events.next()), block_on(events.next()));
    let voices = store.voices(&paths::stock_voices());
    println!("{} voices", voices.len());
    let voice = voices.iter().find(|v| v.id == "stock:nora").unwrap();
    let speak = |text: &str, id| {
        let (track, cancel) =
            (Arc::new(Track::new(neutts::SAMPLE_RATE)), Arc::new(AtomicBool::new(false)));
        engine.speak(SpeechJob {
            id,
            text: text.into(),
            language: "en".into(),
            voice: voice.source.clone(),
            seed: 1,
            track: track.clone(),
            cancel: cancel.clone(),
        });
        (track, cancel)
    };
    let text = "It costs $5 on 3 May.\n\nThis second paragraph is separate.";
    let (track, _) = speak(text, 1);
    let player = Player::new(None, 0.0); // silent: this checks timing, not sound
    let started = Instant::now();
    player.play(track.clone(), 0);
    while player.position() == 0 && started.elapsed() < Duration::from_secs(5) {
        std::thread::sleep(Duration::from_millis(1));
    }
    println!("first sample reached the sound server after {:?}", started.elapsed());
    println!("{:?}", block_on(events.next()));
    for w in track.words() {
        print!("[{} {:.2}-{:.2}] ", &text[w.source.clone()], w.start, w.end);
    }
    println!();
    std::thread::sleep(Duration::from_millis(500));
    player.pause();
    std::thread::sleep(Duration::from_millis(100));
    let at = player.position();
    std::thread::sleep(Duration::from_millis(300));
    println!("pause holds: {}", at == player.position() && player.is_active());
    player.seek(0);
    player.resume();
    std::thread::sleep(Duration::from_millis(300));
    println!("after seek to 0: {:.2}s", player.position() as f64 / 24000.0);
    while player.is_active() {
        std::thread::sleep(Duration::from_millis(5));
    }
    println!(
        "finished at {}/{} after {:?}, error {:?}",
        player.position(),
        track.len(),
        started.elapsed(),
        player.take_error()
    );
    let (track, cancel) = speak(&"This is a long script that will be cancelled. ".repeat(200), 2);
    std::thread::sleep(Duration::from_millis(300));
    let t = Instant::now();
    cancel.store(true, Ordering::Release);
    println!(
        "{:?} stopped in {:?}, {:.1}s made",
        block_on(events.next()),
        t.elapsed(),
        track.duration()
    );
    Ok(())
}
