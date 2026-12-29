//! Makes the voice samples of the website: `cargo run --release --example site_samples`.
use futures::{StreamExt, executor::block_on};
use std::{
    fs,
    sync::{Arc, atomic::AtomicBool},
};
use voice_me::{audio::track::Track, engine::*, neutts, paths, store::Store};

const SAMPLES: [(&str, &str, &str); 9] = [
    ("nora", "en", "Voice Me turns writing into speech, on your own computer."),
    ("arthur", "en-GB", "The kettle is on, and there is no hurry at all."),
    ("camille", "fr", "Le train part dans dix minutes, on a encore le temps."),
    ("jonas", "de", "Am Wochenende fahren wir endlich ans Meer."),
    ("valeria", "es", "Esta noche cenamos en la terraza, con todos los amigos."),
    ("giulia", "it", "Il pane è appena uscito dal forno."),
    ("rafael", "pt", "Amanhã cedo a gente caminha na praia."),
    ("minji", "ko", "오늘은 하늘이 정말 맑네요."),
    ("wei", "zh", "雨停了，我们出去走走吧。"),
];

fn main() -> anyhow::Result<()> {
    let store = Store::open()?;
    let (engine, mut events) = Engine::start();
    engine.load(EngineConfig {
        models: store.models_dir(),
        data: paths::engine_data(),
        threads: 0,
    });
    println!("{:?} {:?}", block_on(events.next()), block_on(events.next()));
    let voices = store.voices(&paths::stock_voices());
    let mut samples = serde_json::Map::new();
    for (id, (key, language, text)) in SAMPLES.into_iter().enumerate() {
        let voice = voices.iter().find(|v| v.id == format!("stock:{key}")).unwrap();
        let track = Arc::new(Track::new(neutts::SAMPLE_RATE));
        engine.speak(SpeechJob {
            id: id as u64 + 1,
            text: text.into(),
            language: language.into(),
            voice: voice.source.clone(),
            seed: 1,
            track: track.clone(),
            cancel: Arc::new(AtomicBool::new(false)),
        });
        println!("{key} {:?}", block_on(events.next()));
        fs::write(format!("docs/audio/{key}.wav"), wav(&track.to_vec()))?;
        // The text in pieces: spoken words with their times, and what is between them.
        let (mut pieces, mut at) = (Vec::new(), 0);
        for word in track.words() {
            if word.source.start < at {
                continue;
            }
            if word.source.start > at {
                pieces.push(serde_json::json!([text[at..word.source.start]]));
            }
            at = word.source.end;
            let time = |t: f64| (t * 100.0).round() / 100.0;
            pieces.push(serde_json::json!([text[word.source], time(word.start), time(word.end)]));
        }
        if at < text.len() {
            pieces.push(serde_json::json!([text[at..]]));
        }
        let bars: Vec<f64> =
            track.waveform(96).iter().map(|v| (*v as f64 * 100.0).round() / 100.0).collect();
        samples.insert(
            key.into(),
            serde_json::json!({ "seconds": track.duration(), "words": pieces, "bars": bars }),
        );
    }
    let json = serde_json::to_string(&samples)?;
    fs::write("docs/samples.js", format!("const SAMPLES = {json};\n"))?;
    Ok(())
}

fn wav(samples: &[f32]) -> Vec<u8> {
    let (rate, bytes) = (neutts::SAMPLE_RATE, samples.len() as u32 * 2);
    let mut out = b"RIFF".to_vec();
    out.extend((36 + bytes).to_le_bytes());
    out.extend(b"WAVEfmt \x10\0\0\0\x01\0\x01\0");
    out.extend(rate.to_le_bytes());
    out.extend((rate * 2).to_le_bytes());
    out.extend(b"\x02\0\x10\0data");
    out.extend(bytes.to_le_bytes());
    out.extend(samples.iter().flat_map(|s| ((s.clamp(-1.0, 1.0) * 32767.0) as i16).to_le_bytes()));
    out
}
