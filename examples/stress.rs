//! Long scripts, rapid cancelling, every language and voice: `cargo run --release --example stress`.
use futures::{StreamExt, executor::block_on};
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};
use voice_me::{
    audio::track::Track,
    engine::*,
    neutts, paths,
    store::{self, Store},
};

fn memory_mb() -> f64 {
    let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
    let line = status.lines().find(|l| l.starts_with("VmRSS")).unwrap_or_default();
    line.split_whitespace().nth(1).and_then(|n| n.parse::<f64>().ok()).unwrap_or(0.0) / 1024.0
}

fn main() -> anyhow::Result<()> {
    let store = Store::open()?;
    let (engine, mut events) = Engine::start();
    engine.load(EngineConfig {
        models: store.models_dir(),
        data: paths::engine_data(),
        threads: 0,
    });
    block_on(events.next());
    block_on(events.next());
    let voices = store.voices(&paths::stock_voices());
    let mut id = 0;
    let mut speak = |text: String, voice: &store::Voice, language: &str| {
        id += 1;
        let (track, cancel) =
            (Arc::new(Track::new(neutts::SAMPLE_RATE)), Arc::new(AtomicBool::new(false)));
        engine.speak(SpeechJob {
            id,
            text,
            language: language.into(),
            voice: voice.source.clone(),
            seed: id,
            track: track.clone(),
            cancel: cancel.clone(),
        });
        (track, cancel)
    };
    println!("loaded: {:.0} MB", memory_mb());
    for voice in voices.iter().filter(|v| v.stock && v.language() != "ja") {
        let (track, _) =
            speak(store::preview_text(voice.language()).into(), voice, voice.language());
        match block_on(events.next()) {
            Some(Event::SpeechDone { result: Ok(s), .. }) => println!(
                "{:8} {} first {:3.0} ms, {:.1} s in {:3.0} ms, {} words",
                voice.name,
                voice.language(),
                s.first_audio_ms,
                s.audio_seconds,
                s.total_ms,
                track.words().len()
            ),
            other => println!("{:8} FAILED {other:?}", voice.name),
        }
    }
    let nora = voices.iter().find(|v| v.id == "stock:nora").unwrap();
    for i in 0..60 {
        let (_, cancel) = speak(
            format!("Take number {i}. This one is stopped almost at once, again and again."),
            nora,
            "en",
        );
        std::thread::sleep(Duration::from_millis(i * 3 % 70));
        cancel.store(true, Ordering::Release);
        assert!(matches!(block_on(events.next()), Some(Event::SpeechDone { result: Ok(_), .. })));
    }
    println!("60 cancelled takes: {:.0} MB", memory_mb());
    let long = "The quick brown fox jumps over the lazy dog, and then it rests for a while. It was 25 °C on 3 May 2026! Was it worth $19.99?\n\n".repeat(60);
    let (track, _) = speak(long.clone(), nora, "en");
    match block_on(events.next()) {
        Some(Event::SpeechDone { result: Ok(s), .. }) => {
            let words = track.words();
            assert!(
                words
                    .windows(2)
                    .all(|w| w[0].start <= w[1].start && w[0].source.start <= w[1].source.start),
                "word order"
            );
            assert!(
                words.last().unwrap().source.end > long.len() - 8,
                "the end of the script was not spoken"
            );
            println!(
                "{} characters: {:.0} s of audio in {:.1} s, first {:.0} ms, {} words, {:.0} MB",
                long.len(),
                s.audio_seconds,
                s.total_ms / 1000.0,
                s.first_audio_ms,
                words.len(),
                memory_mb()
            );
        }
        other => println!("long FAILED {other:?}"),
    }
    Ok(())
}
