//! Everything kept between sessions: settings, voices and history, as plain files.
use std::{
    fs,
    path::{Path, PathBuf},
    time::{SystemTime, UNIX_EPOCH},
};

use anyhow::{Context, Result};
use serde::{Deserialize, Serialize, de::DeserializeOwned};

use crate::{
    audio::{decode, track::Word},
    neutts::VoiceSource,
};

pub const CONSENT: &str = "This is my own voice, or I have the speaker's permission to clone it.";

/// Code, name, and what a preview says.
pub const LANGUAGES: [(&str, &str, &str); 10] = [
    ("en", "English (US)", "Hello! This is how I sound. I can read anything you write for me."),
    ("en-GB", "English (UK)", "Hello! This is how I sound. I can read anything you write for me."),
    ("fr", "French", "Bonjour ! Voici ma voix. Je peux lire tout ce que vous écrivez."),
    ("de", "German", "Hallo! So klingt meine Stimme. Ich kann alles vorlesen, was du schreibst."),
    ("es", "Spanish", "¡Hola! Así suena mi voz. Puedo leer todo lo que escribas."),
    ("pt", "Portuguese", "Olá! Esta é a minha voz. Posso ler tudo o que você escrever."),
    ("it", "Italian", "Ciao! Questa è la mia voce. Posso leggere tutto quello che scrivi."),
    ("ko", "Korean", "안녕하세요! 제 목소리는 이렇습니다. 무엇이든 읽어 드릴게요."),
    ("zh", "Chinese", "你好！这就是我的声音。你写什么，我都可以读出来。"),
    ("ja", "Japanese", "こんにちは。これが私の声です。書いた文章を何でも読み上げます。"),
];

pub fn language_name(code: &str) -> &'static str {
    LANGUAGES.iter().find(|(c, ..)| *c == code).map_or("Unknown", |(_, name, _)| name)
}

pub fn preview_text(code: &str) -> &'static str {
    LANGUAGES.iter().find(|(c, ..)| *c == code).map_or(LANGUAGES[0].2, |(.., text)| text)
}

pub fn now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

fn new_id() -> String {
    let nanos = SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_nanos());
    format!("{nanos:x}")
}

fn write_json(path: &Path, value: &impl Serialize) -> Result<()> {
    let part = path.with_extension("json.part");
    fs::write(&part, serde_json::to_vec_pretty(value)?)
        .and_then(|()| fs::rename(&part, path))
        .with_context(|| format!("can't write {}", path.display()))
}

fn read_json<T: DeserializeOwned>(path: &Path) -> Option<T> {
    serde_json::from_slice(&fs::read(path).ok()?).ok()
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Appearance {
    #[default]
    Dark,
    Light,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub voice: String,
    pub language: String,
    pub input_device: Option<String>,
    pub output_device: Option<String>,
    pub volume: f32,
    /// 0: the engine chooses.
    pub threads: usize,
    /// Keeps the same delivery every time, instead of a new take.
    pub fixed_seed: bool,
    pub save_history: bool,
    pub appearance: Appearance,
}

impl Default for Settings {
    fn default() -> Self {
        Self {
            voice: "stock:nora".into(),
            language: "en".into(),
            input_device: None,
            output_device: None,
            volume: 1.0,
            threads: 0,
            fixed_seed: false,
            save_history: true,
            appearance: Appearance::Dark,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Consent {
    pub statement: String,
    pub confirmed_at: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
struct Profile {
    name: String,
    language: String,
    transcript: String,
    created_at: u64,
    consent: Consent,
}

#[derive(Clone, Debug)]
pub struct Voice {
    pub id: String,
    pub name: String,
    pub detail: String,
    pub stock: bool,
    pub source: VoiceSource,
}

impl Voice {
    pub fn language(&self) -> &str {
        &self.source.language
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct HistoryEntry {
    pub id: String,
    pub text: String,
    pub voice: String,
    pub voice_name: String,
    pub language: String,
    pub seconds: f64,
    pub created_at: u64,
    #[serde(default)]
    pub words: Vec<(usize, usize, f64, f64)>,
}

#[derive(Clone)]
pub struct Store {
    data: PathBuf,
    config: PathBuf,
}

impl Store {
    pub fn open() -> Result<Self> {
        let data = dirs::data_dir().context("no home folder was found")?.join("voice-me");
        let config = dirs::config_dir().context("no home folder was found")?.join("voice-me");
        Self::at(data, config)
    }

    pub fn at(data: PathBuf, config: PathBuf) -> Result<Self> {
        for dir in [&data.join("voices"), &data.join("history"), &data.join("models"), &config] {
            fs::create_dir_all(dir).with_context(|| format!("can't create {}", dir.display()))?;
        }
        // Recordings of people's voices are private.
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&data, fs::Permissions::from_mode(0o700));
        Ok(Self { data, config })
    }

    pub fn models_dir(&self) -> PathBuf {
        self.data.join("models")
    }

    pub fn settings(&self) -> Settings {
        read_json(&self.config.join("settings.json")).unwrap_or_default()
    }

    pub fn save_settings(&self, settings: &Settings) -> Result<()> {
        write_json(&self.config.join("settings.json"), settings)
    }

    /// The user's voices, newest first, then the built-in ones.
    pub fn voices(&self, stock_dir: &Path) -> Vec<Voice> {
        let mut own: Vec<(u64, Voice)> = fs::read_dir(self.data.join("voices"))
            .into_iter()
            .flatten()
            .flatten()
            .filter_map(|entry| {
                let dir = entry.path();
                let profile: Profile = read_json(&dir.join("profile.json"))?;
                let path = dir.join("voice.mtv");
                path.exists().then(|| {
                    let voice = Voice {
                        id: entry.file_name().to_string_lossy().into_owned(),
                        name: profile.name,
                        detail: language_name(&profile.language).to_owned(),
                        stock: false,
                        source: VoiceSource {
                            path,
                            transcript: profile.transcript,
                            language: profile.language,
                        },
                    };
                    (profile.created_at, voice)
                })
            })
            .collect();
        own.sort_by(|a, b| b.0.cmp(&a.0).then_with(|| b.1.id.cmp(&a.1.id)));
        own.into_iter().map(|(_, voice)| voice).chain(stock_voices(stock_dir)).collect()
    }

    /// `make` writes the voice file. The profile only appears once everything is in place.
    pub fn create_voice<T>(
        &self,
        name: &str,
        language: &str,
        transcript: &str,
        recording: (&[f32], u32),
        make: impl FnOnce(&Path) -> Result<T>,
    ) -> Result<(String, T)> {
        let id = new_id();
        let part = self.data.join("voices").join(format!(".{id}.part"));
        let build = || -> Result<T> {
            fs::create_dir_all(&part)?;
            let made = make(&part.join("voice.mtv"))?;
            decode::write_wav(&part.join("recording.wav"), recording.0, recording.1)?;
            let profile = Profile {
                name: name.to_owned(),
                language: language.to_owned(),
                transcript: transcript.to_owned(),
                created_at: now(),
                consent: Consent { statement: CONSENT.to_owned(), confirmed_at: now() },
            };
            write_json(&part.join("profile.json"), &profile)?;
            fs::rename(&part, self.voice_dir(&id))?;
            Ok(made)
        };
        match build() {
            Ok(made) => Ok((id, made)),
            Err(error) => {
                let _ = fs::remove_dir_all(&part);
                Err(error)
            }
        }
    }

    fn voice_dir(&self, id: &str) -> PathBuf {
        self.data.join("voices").join(id)
    }

    pub fn rename_voice(&self, id: &str, name: &str) -> Result<()> {
        let path = self.voice_dir(id).join("profile.json");
        let mut profile: Profile = read_json(&path).context("the voice no longer exists")?;
        profile.name = name.to_owned();
        write_json(&path, &profile)
    }

    pub fn delete_voice(&self, id: &str) -> Result<()> {
        fs::remove_dir_all(self.voice_dir(id)).context("can't delete the voice")
    }

    /// Newest first.
    pub fn history(&self) -> Vec<HistoryEntry> {
        let mut entries: Vec<HistoryEntry> = fs::read_dir(self.data.join("history"))
            .into_iter()
            .flatten()
            .flatten()
            .filter(|entry| entry.path().extension().is_some_and(|e| e == "json"))
            .filter_map(|entry| read_json(&entry.path()))
            .collect();
        entries.sort_by(|a, b| b.created_at.cmp(&a.created_at).then_with(|| b.id.cmp(&a.id)));
        entries
    }

    pub fn history_audio(&self, id: &str) -> PathBuf {
        self.data.join("history").join(format!("{id}.wav"))
    }

    pub fn add_history(
        &self,
        text: &str,
        voice: &Voice,
        language: &str,
        samples: &[f32],
        sample_rate: u32,
        words: &[Word],
    ) -> Result<HistoryEntry> {
        let entry = HistoryEntry {
            id: new_id(),
            text: text.to_owned(),
            voice: voice.id.clone(),
            voice_name: voice.name.clone(),
            language: language.to_owned(),
            seconds: samples.len() as f64 / sample_rate as f64,
            created_at: now(),
            words: words.iter().map(|w| (w.source.start, w.source.end, w.start, w.end)).collect(),
        };
        decode::write_wav(&self.history_audio(&entry.id), samples, sample_rate)?;
        write_json(&self.data.join("history").join(format!("{}.json", entry.id)), &entry)?;
        Ok(entry)
    }

    pub fn delete_history(&self, id: &str) -> Result<()> {
        fs::remove_file(self.data.join("history").join(format!("{id}.json")))
            .context("can't delete the recording")?;
        let _ = fs::remove_file(self.history_audio(id));
        Ok(())
    }

    pub fn clear_history(&self) -> Result<()> {
        for file in fs::read_dir(self.data.join("history"))? {
            fs::remove_file(file?.path()).context("can't delete a recording")?;
        }
        Ok(())
    }
}

fn stock_voices(dir: &Path) -> Vec<Voice> {
    #[derive(Deserialize)]
    struct Entry {
        language: String,
        transcript: String,
        replaced_by: Option<String>,
    }
    const FEMALE: [&str; 10] = [
        "nora", "lena", "valeria", "camille", "elise", "giulia", "haruka", "minji", "sofia", "lin",
    ];
    let all: std::collections::BTreeMap<String, Entry> =
        read_json(&dir.join("voices.json")).unwrap_or_default();
    let order = |code: &str| LANGUAGES.iter().position(|(c, ..)| *c == code).unwrap_or(usize::MAX);
    let mut voices: Vec<Voice> = all
        .into_iter()
        .filter(|(_, entry)| entry.replaced_by.is_none())
        .map(|(key, entry)| {
            let mut name = key.clone();
            name[..1].make_ascii_uppercase();
            let kind = match key.as_str() {
                "arthur" => "British, male",
                "nora" => "American, female",
                k if FEMALE.contains(&k) => "female",
                _ => "male",
            };
            let language = language_name(&entry.language).trim_end_matches(" (US)");
            Voice {
                id: format!("stock:{key}"),
                name,
                detail: format!("{language}, {kind}"),
                stock: true,
                source: VoiceSource {
                    path: dir.join(format!("{key}.mtv")),
                    transcript: entry.transcript,
                    language: entry.language,
                },
            }
        })
        .collect();
    voices.sort_by_key(|v| order(v.language()));
    voices
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_store(name: &str) -> (Store, PathBuf) {
        let root = std::env::temp_dir().join(format!("voice-me-{name}-{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        (Store::at(root.join("data"), root.join("config")).unwrap(), root)
    }

    fn write(path: &Path) -> Result<()> {
        Ok(fs::write(path, b"voice")?)
    }

    #[test]
    fn voices_survive_and_can_be_managed() {
        let (store, root) = temp_store("voices");
        let none = Path::new("/nonexistent");
        let (id, ()) =
            store.create_voice("Ada", "en", "Hi.", (&[0.1; 100], 24_000), write).unwrap();
        store.rename_voice(&id, "Ada L.").unwrap();
        let reopened = Store::at(root.join("data"), root.join("config")).unwrap();
        let voices = reopened.voices(none);
        assert_eq!((voices.len(), voices[0].name.as_str()), (1, "Ada L."));
        store.delete_voice(&id).unwrap();
        assert!(store.voices(none).is_empty());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn a_failed_voice_leaves_nothing_behind() {
        let (store, root) = temp_store("failed");
        let failed = store.create_voice("X", "en", "Hi.", (&[0.1; 100], 24_000), |path| {
            write(path)?;
            anyhow::bail!("no") as Result<()>
        });
        assert!(failed.is_err());
        assert_eq!(fs::read_dir(root.join("data/voices")).unwrap().count(), 0);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn clearing_history_removes_every_file() {
        let (store, root) = temp_store("history");
        for id in ["a", "b"] {
            fs::write(root.join(format!("data/history/{id}.json")), "{}").unwrap();
            fs::write(store.history_audio(id), "").unwrap();
        }
        store.clear_history().unwrap();
        assert_eq!(fs::read_dir(root.join("data/history")).unwrap().count(), 0);
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn settings_tolerate_missing_and_unknown_fields() {
        let (store, root) = temp_store("settings");
        assert_eq!(store.settings(), Settings::default());
        fs::write(root.join("config/settings.json"), r#"{"threads": 3, "old": true}"#).unwrap();
        assert_eq!(store.settings(), Settings { threads: 3, ..Settings::default() });
        fs::remove_dir_all(root).unwrap();
    }
}
