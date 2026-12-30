//! The window: its state, and what the engine and the user do to it. Each page draws itself in its own file.
mod history;
mod new_voice;
mod settings;
mod studio;
mod transport;
mod voices;
mod widgets;

use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    time::{Duration, SystemTime, UNIX_EPOCH},
};

use futures::StreamExt as _;
use gpui_kit::{
    assets::IconName,
    component::{
        ActiveTheme as _, Icon, IndexPath, TitleBar, WindowExt as _, h_flex,
        input::{InputEvent, InputState, TextareaState},
        notification::Notification,
        select::{SelectEvent, SelectState},
        sidebar::{Sidebar, SidebarCollapsible, SidebarMenu, SidebarMenuItem},
        slider::{SliderEvent, SliderState},
        v_flex,
    },
    prelude::FluentBuilder as _,
    *,
};
use voice_me::{
    audio::{
        self, Direction, decode,
        player::Player,
        track::{Track, Word},
    },
    engine::{Engine, EngineConfig, Event, SpeechJob, SpeechStats},
    models::{self, Part},
    neutts, paths,
    store::{self, HistoryEntry, LANGUAGES, Settings, Store, Voice},
};

use crate::{
    NewScript, ShowHistory, ShowSettings, ShowStudio, ShowVoices, SpaceKey, StopAll, TogglePlayback,
};
use new_voice::NewVoice;
use widgets::{Choice, window_controls};

type Choices = SelectState<Vec<Choice>>;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Page {
    Studio,
    Voices,
    NewVoice,
    History,
    Settings,
}

enum EngineState {
    NoModel,
    Loading,
    Ready,
    Failed(String),
}

/// What the transport at the bottom shows and plays.
struct NowPlaying {
    key: String,
    title: SharedString,
    text: SharedString,
    track: Arc<Track>,
}

struct Generation {
    id: u64,
    key: String,
    cancel: Arc<AtomicBool>,
    track: Arc<Track>,
    text: String,
    language: String,
    voice: Voice,
    keep: bool,
}

struct Download {
    part: Part,
    done: Arc<AtomicU64>,
    total: Arc<AtomicU64>,
    cancel: Arc<AtomicBool>,
}

pub struct Studio {
    focus: FocusHandle,
    store: Store,
    settings: Settings,
    engine: Engine,
    engine_state: EngineState,
    player: Player,
    page: Page,
    voices: Vec<Voice>,
    history: Vec<HistoryEntry>,
    now: Option<NowPlaying>,
    generation: Option<Generation>,
    next_id: u64,
    last_stats: Option<SpeechStats>,
    download: Option<Download>,
    new_voice: NewVoice,

    script: Entity<TextareaState>,
    voice_select: Entity<Choices>,
    language_select: Entity<Choices>,
    volume: Entity<SliderState>,
    token: Entity<InputState>,
    input_select: Entity<Choices>,
    output_select: Entity<Choices>,
    threads_select: Entity<Choices>,

    animation: Option<Task<()>>,
    settings_save: Option<Task<()>>,
    _subscriptions: Vec<Subscription>,
    _events: Task<()>,
}

fn select(
    items: Vec<Choice>,
    value: &str,
    window: &mut Window,
    cx: &mut Context<Studio>,
) -> Entity<Choices> {
    let index = items.iter().position(|c| c.value == value).map(IndexPath::new);
    cx.new(|cx| SelectState::new(items, index, window, cx))
}

fn language_choices() -> Vec<Choice> {
    LANGUAGES.iter().map(|(code, name, _)| Choice::new(*code, *name)).collect()
}

fn voice_choices(voices: &[Voice]) -> Vec<Choice> {
    voices.iter().map(|v| Choice::new(&v.id, format!("{} · {}", v.name, v.detail))).collect()
}

const DEFAULT_DEVICE: &str = "";

fn default_device_choice() -> Choice {
    Choice::new(DEFAULT_DEVICE, "System default")
}

impl Studio {
    pub fn new(store: Store, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let mut settings = store.settings();
        let voices = store.voices(&paths::stock_voices());
        if !voices.iter().any(|v| v.id == settings.voice) {
            settings.voice = Settings::default().voice;
        }
        let history = store.history();
        let (engine, mut events) = Engine::start();
        let player = Player::new(settings.output_device.clone(), settings.volume);

        let script = cx.new(|cx| {
            TextareaState::new(window, cx).placeholder("Write or paste what you want to hear…")
        });
        let voice_select = select(voice_choices(&voices), &settings.voice, window, cx);
        let language_select = select(language_choices(), &settings.language, window, cx);
        let volume = cx
            .new(|_| SliderState::new().min(0.).max(1.).step(0.01).default_value(settings.volume));
        let token =
            cx.new(|cx| InputState::new(window, cx).placeholder("hf_… (read access is enough)"));
        let input_select = select(vec![default_device_choice()], DEFAULT_DEVICE, window, cx);
        let output_select = select(vec![default_device_choice()], DEFAULT_DEVICE, window, cx);
        let cores = std::thread::available_parallelism().map_or(4, |n| n.get());
        let threads = std::iter::once(Choice::new("0", "Automatic (recommended)"))
            .chain((1..=cores.min(16)).map(|n| Choice::new(n.to_string(), n.to_string())))
            .collect();
        let threads_select = select(threads, &settings.threads.to_string(), window, cx);
        let new_voice = NewVoice::new(window, cx);

        let subscriptions = vec![
            // Closing a menu or a dialog can leave nothing focused, and shortcuts need a focus.
            cx.on_focus_lost(window, |this, window, cx| this.focus.focus(window, cx)),
            cx.subscribe_in(&script, window, |this, _, event, window, cx| match event {
                InputEvent::PressEnter { secondary: true, .. } => {
                    // From the keyboard, the cursor stays where it is to go on writing.
                    this.generate(window, cx);
                    this.script.update(cx, |script, cx| script.focus(window, cx));
                }
                InputEvent::Change => cx.notify(),
                _ => {}
            }),
            cx.subscribe_in(&voice_select, window, |this, _, event, window, cx| {
                let SelectEvent::Confirm(Some(id)) = event else { return };
                this.choose_voice(&id.clone(), window, cx);
            }),
            cx.subscribe_in(&language_select, window, |this, _, event, _, cx| {
                let SelectEvent::Confirm(Some(code)) = event else { return };
                this.settings.language = code.to_string();
                this.save_settings(cx);
            }),
            cx.subscribe_in(&volume, window, |this, _, event, _, cx| {
                let (SliderEvent::Change(value) | SliderEvent::Release(value)) = event;
                this.settings.volume = value.end();
                this.player.set_volume(this.settings.volume);
                this.save_settings(cx);
            }),
            cx.subscribe_in(&input_select, window, |this, _, event, _, cx| {
                let SelectEvent::Confirm(Some(id)) = event else { return };
                this.settings.input_device = (id != DEFAULT_DEVICE).then(|| id.to_string());
                this.save_settings(cx);
            }),
            cx.subscribe_in(&output_select, window, |this, _, event, _, cx| {
                let SelectEvent::Confirm(Some(id)) = event else { return };
                this.settings.output_device = (id != DEFAULT_DEVICE).then(|| id.to_string());
                this.player.set_device(this.settings.output_device.clone());
                this.save_settings(cx);
            }),
            cx.subscribe_in(&threads_select, window, |this, _, event, _, cx| {
                let SelectEvent::Confirm(Some(count)) = event else { return };
                this.settings.threads = count.parse().unwrap_or(0);
                this.save_settings(cx);
                this.load_model();
            }),
        ];
        let events = cx.spawn_in(window, async move |this, cx| {
            while let Some(event) = events.next().await {
                if this.update_in(cx, |this, window, cx| this.on_event(event, window, cx)).is_err()
                {
                    break;
                }
            }
        });

        let focus = cx.focus_handle();
        script.update(cx, |script, cx| script.focus(window, cx));
        let mut this = Self {
            focus,
            store,
            settings,
            engine,
            engine_state: EngineState::NoModel,
            player,
            page: Page::Studio,
            voices,
            history,
            now: None,
            generation: None,
            next_id: 0,
            last_stats: None,
            download: None,
            new_voice,
            script,
            voice_select,
            language_select,
            volume,
            token,
            input_select,
            output_select,
            threads_select,
            animation: None,
            settings_save: None,
            _subscriptions: subscriptions,
            _events: events,
        };
        this.load_model();
        this.refresh_devices(window, cx);
        this
    }

    // ---- Engine ----

    fn load_model(&mut self) {
        let models = self.store.models_dir();
        if !Part::Core.is_installed(&models) {
            self.engine_state = EngineState::NoModel;
            return;
        }
        self.engine_state = EngineState::Loading;
        self.engine.load(EngineConfig {
            models,
            data: paths::engine_data(),
            threads: self.settings.threads,
        });
    }

    fn is_ready(&self) -> bool {
        matches!(self.engine_state, EngineState::Ready)
    }

    fn on_event(&mut self, event: Event, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            Event::Loading => self.engine_state = EngineState::Loading,
            Event::Loaded { .. } => self.engine_state = EngineState::Ready,
            Event::LoadFailed(error) => self.engine_state = EngineState::Failed(error),
            Event::SpeechDone { id, cancelled, result } => {
                if self.generation.as_ref().is_none_or(|g| g.id != id) {
                    return;
                }
                let generation = self.generation.take().unwrap();
                match result {
                    Ok(stats) => {
                        self.last_stats = Some(stats);
                        if !cancelled && generation.keep && self.settings.save_history {
                            self.keep_in_history(generation, window, cx);
                        }
                    }
                    Err(error) => notify_error("Can't generate speech", error, window, cx),
                }
            }
            Event::CloneDone(result) => self.on_voice_created(result, window, cx),
        }
        cx.notify();
    }

    fn voice(&self, id: &str) -> Option<&Voice> {
        self.voices.iter().find(|v| v.id == id)
    }

    fn generate(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.script.read(cx).value().to_string();
        let Some(voice) = self.voice(&self.settings.voice).cloned() else { return };
        let language = self.settings.language.clone();
        self.speak("script".into(), text, language, voice, true, window, cx);
    }

    fn preview(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(voice) = self.voice(id).cloned() else { return };
        let language = voice.language().to_owned();
        let text = store::preview_text(&language).to_owned();
        self.speak(format!("voice:{id}"), text, language, voice, false, window, cx);
    }

    #[allow(clippy::too_many_arguments)]
    fn speak(
        &mut self,
        key: String,
        text: String,
        language: String,
        voice: Voice,
        keep: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.is_ready() || !text.chars().any(char::is_alphanumeric) {
            return;
        }
        if language == "ja" && !Part::Japanese.is_installed(&self.store.models_dir()) {
            window.push_notification(
                Notification::info(
                    "Japanese needs an extra dictionary (107 MB). You can download it in Settings.",
                ),
                cx,
            );
            return;
        }
        self.stop(cx);
        self.leave_text(window, cx);
        self.next_id += 1;
        let seed = if self.settings.fixed_seed {
            1
        } else {
            SystemTime::now().duration_since(UNIX_EPOCH).map_or(1, |d| d.as_nanos() as u64 | 1)
        };
        let track = Arc::new(Track::new(neutts::SAMPLE_RATE));
        let cancel = Arc::new(AtomicBool::new(false));
        self.engine.speak(SpeechJob {
            id: self.next_id,
            text: text.clone(),
            language: language.clone(),
            voice: voice.source.clone(),
            seed,
            track: track.clone(),
            cancel: cancel.clone(),
        });
        self.play(key.clone(), voice.name.clone(), text.clone(), track.clone(), cx);
        self.generation =
            Some(Generation { id: self.next_id, key, cancel, track, text, language, voice, keep });
        cx.notify();
    }

    fn keep_in_history(&mut self, g: Generation, window: &mut Window, cx: &mut Context<Self>) {
        let store = self.store.clone();
        let track = g.track.clone();
        let write = cx.background_spawn(async move {
            let words = g.track.words();
            let samples = g.track.to_vec();
            store.add_history(&g.text, &g.voice, &g.language, &samples, neutts::SAMPLE_RATE, &words)
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = write.await;
            let _ = this.update_in(cx, |this, window, cx| {
                match result {
                    Ok(entry) => {
                        // What is playing is now this entry, so the list shows it as such.
                        if let Some(now) = &mut this.now
                            && Arc::ptr_eq(&now.track, &track)
                        {
                            now.key = format!("history:{}", entry.id);
                        }
                        this.history.insert(0, entry);
                    }
                    Err(error) => {
                        notify_error("Can't save to history", format!("{error:#}"), window, cx)
                    }
                }
                cx.notify();
            });
        })
        .detach();
    }

    // ---- Playback ----

    fn play(
        &mut self,
        key: String,
        title: impl Into<SharedString>,
        text: impl Into<SharedString>,
        track: Arc<Track>,
        cx: &mut Context<Self>,
    ) {
        self.player.play(track.clone(), 0);
        self.now = Some(NowPlaying { key, title: title.into(), text: text.into(), track });
        self.animate(cx);
        cx.notify();
    }

    fn cancel_generation(&mut self) {
        if let Some(generation) = self.generation.take() {
            generation.cancel.store(true, Ordering::Release);
        }
    }

    fn stop(&mut self, cx: &mut Context<Self>) {
        self.cancel_generation();
        self.player.stop();
        cx.notify();
    }

    fn toggle_playback(&mut self, cx: &mut Context<Self>) {
        let Some(now) = &self.now else { return };
        if !self.player.is_active() {
            self.player.play(now.track.clone(), 0);
        } else if self.player.is_paused() {
            self.player.resume();
        } else {
            self.player.pause();
        }
        self.animate(cx);
        cx.notify();
    }

    /// Space plays and pauses, except where it already means something: in text and on a control.
    fn on_space(&mut self, _: &SpaceKey, window: &mut Window, cx: &mut Context<Self>) {
        if self.focus.is_focused(window) && self.now.is_some() {
            self.toggle_playback(cx);
        } else {
            cx.propagate();
        }
    }

    /// Leaves the text after a click that plays something, so that Space pauses it.
    fn leave_text(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.focus.focus(window, cx);
    }

    fn seek(&mut self, fraction: f32, cx: &mut Context<Self>) {
        let Some(now) = &self.now else { return };
        let sample = (now.track.len() as f64 * fraction.clamp(0.0, 1.0) as f64) as usize;
        if self.player.is_active() {
            self.player.seek(sample);
        } else {
            self.player.play(now.track.clone(), sample);
        }
        self.animate(cx);
        cx.notify();
    }

    /// Playing and not paused, for the item with this key.
    fn is_playing(&self, key: &str) -> bool {
        self.now.as_ref().is_some_and(|now| now.key == key)
            && self.player.is_active()
            && !self.player.is_paused()
    }

    /// Redraws while something moves, and stops when nothing does.
    fn animate(&mut self, cx: &mut Context<Self>) {
        if self.animation.is_some() {
            return;
        }
        self.animation = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_millis(33)).await;
                let moving = this.update(cx, |this, cx| {
                    let moving = (this.player.is_active() && !this.player.is_paused())
                        || this.generation.is_some()
                        || this.download.is_some()
                        || this.new_voice.is_recording();
                    if !moving {
                        this.animation = None;
                    }
                    cx.notify();
                    moving
                });
                if !matches!(moving, Ok(true)) {
                    break;
                }
            }
        }));
    }

    fn export(
        &mut self,
        track: Arc<Track>,
        name: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let folder = dirs::audio_dir().or_else(dirs::home_dir).unwrap_or_default();
        let answer = cx.prompt_for_new_path(&folder, Some(&name));
        cx.spawn_in(window, async move |this, cx| {
            let path = match answer.await {
                Ok(Ok(Some(path))) => path,
                Ok(Err(error)) => {
                    let _ = this.update_in(cx, |_, window, cx| {
                        notify_error("Can't open the file dialog", format!("{error:#}"), window, cx)
                    });
                    return;
                }
                _ => return,
            };
            let path = if path.extension().is_some() { path } else { path.with_extension("wav") };
            let target = path.clone();
            let result = cx
                .background_spawn(async move {
                    decode::write_wav(&target, &track.to_vec(), track.sample_rate)
                })
                .await;
            let _ = this.update_in(cx, |_, window, cx| match result {
                Ok(()) => window.push_notification(
                    Notification::success(format!("Exported to {}", path.display())),
                    cx,
                ),
                Err(error) => notify_error("Can't export", format!("{error:#}"), window, cx),
            });
        })
        .detach();
    }

    // ---- Voices and settings ----

    fn choose_voice(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(voice) = self.voice(id) else { return };
        // A voice is at its best in its own language, so that is the starting point.
        let language = voice.language().to_owned();
        let same = self.settings.language.split('-').next() == language.split('-').next();
        self.settings.voice = id.to_owned();
        if !same {
            self.settings.language = language;
        }
        let (voice, language) =
            (SharedString::from(id.to_owned()), SharedString::from(self.settings.language.clone()));
        self.voice_select.update(cx, |s, cx| s.set_selected_value(&voice, window, cx));
        self.language_select.update(cx, |s, cx| s.set_selected_value(&language, window, cx));
        self.save_settings(cx);
        cx.notify();
    }

    fn reload_voices(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.voices = self.store.voices(&paths::stock_voices());
        let items = voice_choices(&self.voices);
        self.voice_select.update(cx, |s, cx| s.set_items(items, window, cx));
        let id = match self.voice(&self.settings.voice) {
            Some(voice) => voice.id.clone(),
            None => Settings::default().voice,
        };
        self.choose_voice(&id, window, cx);
    }

    /// Waits a moment, so that dragging a slider doesn't write the file each time.
    fn save_settings(&mut self, cx: &mut Context<Self>) {
        self.settings_save = Some(cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(250)).await;
            let _ = this.update(cx, |this, _| {
                if let Err(error) = this.store.save_settings(&this.settings) {
                    eprintln!("can't save the settings: {error:#}");
                }
            });
        }));
    }

    fn refresh_devices(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let list = cx.background_spawn(async {
            let list = |direction| audio::devices(direction).unwrap_or_default();
            (list(Direction::Input), list(Direction::Output))
        });
        cx.spawn_in(window, async move |this, cx| {
            let (inputs, outputs) = list.await;
            let _ = this.update_in(cx, |this, window, cx| {
                let targets = [
                    (inputs, this.settings.input_device.clone(), this.input_select.clone()),
                    (outputs, this.settings.output_device.clone(), this.output_select.clone()),
                ];
                for (devices, chosen, select) in targets {
                    let mut items = vec![default_device_choice()];
                    items.extend(devices.into_iter().map(|d| Choice::new(d.id, d.name)));
                    let chosen = chosen.unwrap_or_default();
                    if !items.iter().any(|c| c.value == chosen) {
                        items.push(Choice::new(chosen.clone(), "Unplugged device (using default)"));
                    }
                    select.update(cx, |s, cx| {
                        s.set_items(items, window, cx);
                        s.set_selected_value(&chosen.into(), window, cx);
                    });
                }
            });
        })
        .detach();
    }

    fn start_download(&mut self, part: Part, window: &mut Window, cx: &mut Context<Self>) {
        if self.download.is_some() {
            return;
        }
        let typed = self.token.read(cx).value().trim().to_owned();
        let Some(token) = Some(typed).filter(|t| !t.is_empty()).or_else(models::saved_token) else {
            window
                .push_notification(Notification::info("Paste your Hugging Face token first."), cx);
            return;
        };
        let (done, total) = (Arc::new(AtomicU64::new(0)), Arc::new(AtomicU64::new(0)));
        let cancel = Arc::new(AtomicBool::new(false));
        let (sender, receiver) = futures::channel::oneshot::channel();
        let dir = self.store.models_dir();
        {
            let (done, total, cancel) = (done.clone(), total.clone(), cancel.clone());
            std::thread::spawn(move || {
                let result = models::download(&dir, part, &token, &cancel, |now, all| {
                    done.store(now, Ordering::Relaxed);
                    total.store(all, Ordering::Relaxed);
                });
                let _ = sender.send(result);
            });
        }
        self.download = Some(Download { part, done, total, cancel });
        self.animate(cx);
        cx.spawn_in(window, async move |this, cx| {
            let result = receiver.await;
            let _ = this.update_in(cx, |this, window, cx| {
                let cancelled =
                    this.download.take().is_some_and(|d| d.cancel.load(Ordering::Acquire));
                match result {
                    Ok(Ok(())) => {
                        // The token was for this download; it isn't kept.
                        this.token.update(cx, |t, cx| t.set_value("", window, cx));
                        this.load_model();
                    }
                    Ok(Err(error)) if !cancelled => {
                        notify_error("Download stopped", format!("{error:#}"), window, cx)
                    }
                    _ => {}
                }
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    fn show(&mut self, page: Page, window: &mut Window, cx: &mut Context<Self>) {
        if self.page == Page::NewVoice && page != Page::NewVoice {
            self.new_voice.cancel_recording();
        }
        if page == Page::Settings {
            self.refresh_devices(window, cx);
        }
        self.page = page;
        if page == Page::Studio {
            self.script.update(cx, |script, cx| script.focus(window, cx));
        } else {
            self.focus.focus(window, cx);
        }
        cx.notify();
    }

    fn render_sidebar(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let item = |page: Page, id: &'static str, label: &'static str, icon: IconName| {
            let active = self.page == page || (page == Page::Voices && self.page == Page::NewVoice);
            SidebarMenuItem::new(label)
                .id(id)
                .icon(icon)
                .active(active)
                .on_click(cx.listener(move |this, _, window, cx| this.show(page, window, cx)))
        };
        let (color, status) = match &self.engine_state {
            EngineState::NoModel => (cx.theme().muted_foreground, "Model not installed"),
            EngineState::Loading => (cx.theme().warning, "Loading model…"),
            EngineState::Failed(_) => (cx.theme().danger, "Model failed to load"),
            EngineState::Ready if self.generation.is_some() => (cx.theme().primary, "Generating…"),
            EngineState::Ready => (cx.theme().success, "Ready"),
        };
        Sidebar::new("navigation")
            .collapsible(SidebarCollapsible::None)
            .w(px(190.))
            .child(SidebarMenu::new().children([
                item(Page::Studio, "nav-studio", "Studio", IconName::AudioLines),
                item(Page::Voices, "nav-voices", "Voices", IconName::Mic),
                item(Page::History, "nav-history", "History", IconName::Clock),
                item(Page::Settings, "nav-settings", "Settings", IconName::Settings2),
            ]))
            .footer(
                h_flex()
                    .gap_2()
                    .px_2()
                    .text_xs()
                    .text_color(cx.theme().muted_foreground)
                    .child(div().size(px(7.)).rounded_full().bg(color))
                    .child(status),
            )
    }
}

fn notify_error(
    title: &'static str,
    message: impl Into<SharedString>,
    window: &mut Window,
    cx: &mut App,
) {
    window.push_notification(Notification::error(message).title(title), cx);
}

fn words_of(entry: &HistoryEntry) -> Vec<Word> {
    entry.words.iter().map(|&(b, e, start, end)| Word { source: b..e, start, end }).collect()
}

impl Focusable for Studio {
    fn focus_handle(&self, _: &App) -> FocusHandle {
        self.focus.clone()
    }
}

impl Render for Studio {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let Some(error) = self.player.take_error() {
            // Not while drawing: a notification changes the window.
            cx.defer_in(window, move |_, window, cx| {
                notify_error("Can't play audio", error, window, cx)
            });
        }
        self.poll_recording(window, cx);
        let page = match self.page {
            Page::Studio => self.render_studio(window, cx).into_any_element(),
            Page::Voices => self.render_voices(window, cx).into_any_element(),
            Page::NewVoice => self.render_new_voice(window, cx).into_any_element(),
            Page::History => self.render_history(window, cx).into_any_element(),
            Page::Settings => self.render_settings(window, cx).into_any_element(),
        };
        let layout = cx.button_layout().unwrap_or_else(WindowButtonLayout::linux_default);
        v_flex()
            .size_full()
            .key_context("VoiceMe")
            .track_focus(&self.focus)
            .bg(cx.theme().background)
            .text_color(cx.theme().foreground)
            .on_action(cx.listener(|this, _: &StopAll, _, cx| this.stop(cx)))
            .on_action(cx.listener(|this, _: &TogglePlayback, _, cx| this.toggle_playback(cx)))
            .on_action(cx.listener(Self::on_space))
            .on_action(cx.listener(|this, _: &NewScript, w, cx| this.new_script(w, cx)))
            .on_action(cx.listener(|this, _: &ShowStudio, w, cx| this.show(Page::Studio, w, cx)))
            .on_action(cx.listener(|this, _: &ShowVoices, w, cx| this.show(Page::Voices, w, cx)))
            .on_action(cx.listener(|this, _: &ShowHistory, w, cx| this.show(Page::History, w, cx)))
            .on_action(
                cx.listener(|this, _: &ShowSettings, w, cx| this.show(Page::Settings, w, cx)),
            )
            .child(
                TitleBar::new()
                    .window_controls(false)
                    .child(h_flex().gap_3().children(window_controls(layout.left, window)).child(
                        div().text_sm().text_color(cx.theme().muted_foreground).child("Voice Me"),
                    ))
                    .children(window_controls(layout.right, window)),
            )
            .child(
                h_flex()
                    .flex_1()
                    .min_h_0()
                    .items_stretch()
                    .child(self.render_sidebar(cx))
                    .child(div().flex_1().min_w_0().h_full().child(page)),
            )
            .when(self.now.is_some(), |el| el.child(self.render_transport(window, cx)))
    }
}
