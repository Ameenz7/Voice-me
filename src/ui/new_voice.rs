//! Making a voice: record or import a sample, say what it says, and confirm permission.
use std::path::PathBuf;

use gpui_kit::component::{
    Disableable as _, Sizable as _,
    button::{Button, ButtonVariants as _},
    checkbox::Checkbox,
    input::{Input, Textarea},
    scroll::ScrollableElement as _,
    select::Select,
};
use voice_me::{
    audio::{
        process::{self, Cleaned},
        recorder::{MAX_SECONDS, Recorder},
    },
    engine::CloneJob,
};

use super::{
    widgets::{clock, page_header, section_title, waveform},
    *,
};

/// Something natural to read aloud, 5 to 8 seconds long.
const PROMPTS: [(&str, &str); 9] = [
    (
        "en",
        "I usually start the morning with a cup of coffee, then take a short walk before I sit down to work.",
    ),
    (
        "fr",
        "Le matin, je commence par un café, puis je fais une petite promenade avant de me mettre au travail.",
    ),
    (
        "de",
        "Morgens trinke ich zuerst einen Kaffee und gehe dann ein bisschen spazieren, bevor ich mit der Arbeit anfange.",
    ),
    (
        "es",
        "Por la mañana suelo tomar un café y después doy un paseo corto antes de sentarme a trabajar.",
    ),
    (
        "pt",
        "De manhã costumo tomar um café e depois faço uma pequena caminhada antes de começar a trabalhar.",
    ),
    (
        "it",
        "La mattina di solito bevo un caffè e poi faccio una breve passeggiata prima di mettermi al lavoro.",
    ),
    ("ko", "저는 보통 아침에 커피를 한 잔 마시고, 일을 시작하기 전에 잠깐 산책을 해요."),
    ("zh", "我早上通常先喝一杯咖啡，然后出去散散步，再坐下来开始工作。"),
    ("ja", "朝はいつもコーヒーを一杯飲んで、少し散歩をしてから仕事を始めます。"),
];

fn prompt(language: &str) -> &'static str {
    let language = language.split('-').next().unwrap_or_default();
    PROMPTS.iter().find(|(code, _)| *code == language).map_or(PROMPTS[0].1, |(_, text)| text)
}

enum Sample {
    None,
    /// The microphone is being opened.
    Opening,
    Recording(Recorder),
    Processing,
    Ready {
        cleaned: Cleaned,
        track: Arc<Track>,
    },
}

pub struct NewVoice {
    sample: Sample,
    name: Entity<InputState>,
    transcript: Entity<TextareaState>,
    language: Entity<Choices>,
    consent: bool,
    creating: bool,
    _subscriptions: Vec<Subscription>,
}

impl NewVoice {
    pub fn new(window: &mut Window, cx: &mut Context<Studio>) -> Self {
        let name = cx.new(|cx| InputState::new(window, cx).placeholder("For example, My voice"));
        let transcript = cx.new(|cx| {
            TextareaState::new(window, cx)
                .rows(3)
                .placeholder("Every word that is said in the recording")
        });
        let language = select(language_choices(), "en", window, cx);
        let subscriptions = vec![
            cx.subscribe(&name, |_, _, _: &InputEvent, cx| cx.notify()),
            cx.subscribe(&transcript, |_, _, _: &InputEvent, cx| cx.notify()),
            cx.subscribe(&language, |_, _, _: &SelectEvent<Vec<Choice>>, cx| cx.notify()),
        ];
        Self {
            sample: Sample::None,
            name,
            transcript,
            language,
            consent: false,
            creating: false,
            _subscriptions: subscriptions,
        }
    }

    pub fn is_recording(&self) -> bool {
        matches!(self.sample, Sample::Opening | Sample::Recording(_))
    }

    pub fn cancel_recording(&mut self) {
        if self.is_recording() {
            self.sample = Sample::None;
        }
    }

    fn language(&self, cx: &App) -> String {
        self.language.read(cx).selected_value().map_or("en".into(), |code| code.to_string())
    }
}

impl Studio {
    fn start_recording(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.stop(cx); // or the microphone would hear it
        self.new_voice.sample = Sample::Opening;
        self.animate(cx);
        let device = self.settings.input_device.clone();
        let open = cx.background_spawn(async move { Recorder::start(device.as_deref()) });
        cx.spawn_in(window, async move |this, cx| {
            let result = open.await;
            let _ = this.update_in(cx, |this, window, cx| {
                if !matches!(this.new_voice.sample, Sample::Opening) {
                    return; // cancelled meanwhile
                }
                this.new_voice.sample = match result {
                    Ok(recorder) => Sample::Recording(recorder),
                    Err(error) => {
                        notify_error("Can't record", format!("{error:#}"), window, cx);
                        Sample::None
                    }
                };
                this.animate(cx);
                cx.notify();
            });
        })
        .detach();
    }

    /// Ends a recording that reached the limit, or whose microphone was unplugged.
    pub(super) fn poll_recording(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if let Sample::Recording(recorder) = &self.new_voice.sample
            && recorder.is_finished()
        {
            cx.defer_in(window, |this, window, cx| this.finish_recording(window, cx));
        }
    }

    fn finish_recording(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !matches!(self.new_voice.sample, Sample::Recording(_)) {
            return;
        }
        let Sample::Recording(recorder) =
            std::mem::replace(&mut self.new_voice.sample, Sample::Processing)
        else {
            unreachable!()
        };
        if self.new_voice.transcript.read(cx).value().trim().is_empty() {
            let text = prompt(&self.new_voice.language(cx));
            self.new_voice.transcript.update(cx, |t, cx| t.set_value(text, window, cx));
        }
        self.process(
            move || {
                let track = recorder.finish()?;
                Ok((track.to_vec(), track.sample_rate))
            },
            window,
            cx,
        );
    }

    fn import_sample(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let answer = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: false,
            prompt: Some("Import".into()),
        });
        cx.spawn_in(window, async move |this, cx| {
            let answer = answer.await;
            let _ = this.update_in(cx, |this, window, cx| match answer {
                Ok(Ok(Some(paths))) => {
                    if let Some(path) = paths.into_iter().next() {
                        this.load_sample(path, window, cx);
                    }
                }
                Ok(Err(error)) => {
                    notify_error("Can't open the file dialog", format!("{error:#}"), window, cx)
                }
                _ => {}
            });
        })
        .detach();
    }

    fn load_sample(&mut self, path: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        self.new_voice.sample = Sample::Processing;
        self.process(move || decode::read(&path), window, cx);
    }

    fn process(
        &mut self,
        read: impl FnOnce() -> anyhow::Result<(Vec<f32>, u32)> + Send + 'static,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let work = cx.background_spawn(async move {
            let (samples, rate) = read()?;
            process::clean(&samples, rate)
        });
        cx.notify();
        cx.spawn_in(window, async move |this, cx| {
            let result = work.await;
            let _ = this.update_in(cx, |this, window, cx| {
                this.new_voice.sample = match result {
                    Ok(cleaned) => {
                        let track = Track::from_samples(cleaned.sample_rate, &cleaned.samples);
                        Sample::Ready { cleaned, track: Arc::new(track) }
                    }
                    Err(error) => {
                        notify_error("Can't use this recording", format!("{error:#}"), window, cx);
                        Sample::None
                    }
                };
                cx.notify();
            });
        })
        .detach();
    }

    fn create_voice(&mut self, cx: &mut Context<Self>) {
        let Sample::Ready { cleaned, .. } = &self.new_voice.sample else { return };
        if !self.new_voice.consent || self.new_voice.creating {
            return;
        }
        self.engine.clone_voice(
            CloneJob {
                name: self.new_voice.name.read(cx).value().trim().to_owned(),
                language: self.new_voice.language(cx),
                transcript: self.new_voice.transcript.read(cx).value().trim().to_owned(),
                recording: cleaned.clone(),
            },
            self.store.clone(),
        );
        self.new_voice.creating = true;
        cx.notify();
    }

    pub(super) fn on_voice_created(
        &mut self,
        result: Result<(String, Vec<&'static str>), String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.new_voice.creating = false;
        match result {
            Ok((id, warnings)) => {
                self.new_voice = NewVoice::new(window, cx);
                self.reload_voices(window, cx);
                self.choose_voice(&id, window, cx);
                if self.page == Page::NewVoice {
                    self.show(Page::Voices, window, cx);
                }
                if !warnings.is_empty() {
                    window.push_notification(
                        Notification::warning(warnings.join(" "))
                            .title("The voice is ready, but could be better")
                            .autohide(false),
                        cx,
                    );
                }
                self.preview(&id, window, cx);
            }
            Err(error) => notify_error("Can't create the voice", error, window, cx),
        }
    }

    pub(super) fn render_new_voice(
        &self,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let form = &self.new_voice;
        let filled = |value: SharedString| !value.trim().is_empty();
        let complete = matches!(form.sample, Sample::Ready { .. })
            && filled(form.name.read(cx).value())
            && filled(form.transcript.read(cx).value())
            && form.consent
            && self.is_ready();
        let back = Button::new("back")
            .ghost()
            .label("Cancel")
            .on_click(cx.listener(|this, _, window, cx| this.show(Page::Voices, window, cx)));
        v_flex()
            .size_full()
            .child(page_header("New voice", Some(back.into_any_element())))
            .child(div().flex_1().min_h_0().child(div().size_full().overflow_y_scrollbar().child(
                v_flex()
                    .max_w(px(680.))
                    .px_6()
                    .pb_8()
                    .gap_6()
                    .child(
                        h_flex()
                            .gap_4()
                            .items_start()
                            .child(
                                v_flex().flex_1().gap_2().child(section_title("Name", cx)).child(
                                    Input::new(&form.name).aria_label("Name"),
                                ),
                            )
                            .child(
                                v_flex()
                                    .w(px(200.))
                                    .gap_2()
                                    .child(section_title("Language spoken", cx))
                                    .child(Select::new(&form.language).accessibility_label("Language spoken")),
                            ),
                    )
                    .child(
                        v_flex().gap_2().child(section_title("Recording", cx)).child(self.render_sample(cx)),
                    )
                    .child(
                        v_flex()
                            .gap_2()
                            .child(section_title("Transcript", cx))
                            .child(Textarea::new(&form.transcript).aria_label("Transcript"))
                            .child(div().text_xs().text_color(cx.theme().muted_foreground).child(
                                "It has to match the recording word for word, or the voice will sound wrong.",
                            )),
                    )
                    .child(
                        Checkbox::new("consent")
                            .label(store::CONSENT)
                            .checked(form.consent)
                            .on_change(cx.listener(|this, on, _, cx| {
                                this.new_voice.consent = *on;
                                cx.notify();
                            })),
                    )
                    .child(
                        h_flex().child(
                            Button::new("create")
                                .primary()
                                .label(if form.creating { "Creating…" } else { "Create voice" })
                                .loading(form.creating)
                                .disabled(!complete || form.creating)
                                .on_click(cx.listener(|this, _, _, cx| this.create_voice(cx))),
                        ),
                    ),
            )))
    }

    fn render_sample(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = cx.theme();
        let (muted, accent) = (theme.muted_foreground, theme.primary);
        let (danger, warning) = (theme.danger, theme.warning);
        let panel = v_flex()
            .gap_4()
            .p_4()
            .rounded(theme.radius_lg)
            .border_1()
            .border_color(theme.border)
            .text_sm();
        let read_aloud = || {
            v_flex()
                .gap_1()
                .child(
                    div()
                        .text_xs()
                        .text_color(muted)
                        .child("Read this aloud, in your normal voice:"),
                )
                .child(div().text_size(px(16.)).child(prompt(&self.new_voice.language(cx))))
        };
        match &self.new_voice.sample {
            Sample::None => panel.child(read_aloud()).child(
                h_flex()
                    .gap_2()
                    .child(Button::new("record").icon(IconName::Mic).label("Record").on_click(
                        cx.listener(|this, _, window, cx| this.start_recording(window, cx)),
                    ))
                    .child(
                        Button::new("import")
                            .ghost()
                            .icon(IconName::Upload)
                            .label("Import a file…")
                            .on_click(
                                cx.listener(|this, _, window, cx| this.import_sample(window, cx)),
                            ),
                    ),
            ),
            Sample::Opening => {
                panel.child(read_aloud()).child(div().text_color(muted).child("Get ready…"))
            }
            Sample::Recording(recorder) => {
                let ready = recorder.is_ready();
                let track = recorder.track.clone();
                let seconds = track.duration();
                panel
                    .child(read_aloud())
                    .child(div().h(px(40.)).child(waveform(
                        move |n| {
                            // Drawn from the left on a fixed scale, so that it fills up as you speak.
                            let part = track.duration() / MAX_SECONDS;
                            track.waveform(((n as f64 * part) as usize).max(1))
                        },
                        1.0,
                        danger,
                        danger,
                    )))
                    .child(
                        h_flex()
                            .gap_3()
                            .child(
                                Button::new("finish")
                                    .danger()
                                    .icon(IconName::Square)
                                    .label("Finish")
                                    .disabled(!ready)
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        this.finish_recording(window, cx)
                                    })),
                            )
                            .child(if ready {
                                div().child(format!("Speak now · {}", clock(seconds)))
                            } else {
                                div().text_color(muted).child("Get ready…")
                            })
                            .when(ready && seconds > 2.0 && recorder.level() < 0.01, |el| {
                                el.child(
                                    div().text_color(warning).child("The microphone hears nothing"),
                                )
                            }),
                    )
            }
            Sample::Processing => {
                panel.child(div().text_color(muted).child("Preparing the recording…"))
            }
            Sample::Ready { cleaned, track } => {
                let playing = self.is_playing("sample");
                let position = if playing {
                    self.player.position() as f32 / track.len().max(1) as f32
                } else {
                    0.0
                };
                let (bars, played) = (track.clone(), track.clone());
                let advice = cleaned.advice();
                panel
                    .child(
                        h_flex()
                            .gap_3()
                            .child(
                                Button::new("listen-sample")
                                    .icon(if playing { IconName::Square } else { IconName::Play })
                                    .accessibility_label(if playing { "Stop" } else { "Listen" })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.stop(cx);
                                        if !playing {
                                            this.play(
                                                "sample".into(),
                                                "Recording",
                                                "",
                                                played.clone(),
                                                cx,
                                            );
                                        }
                                    })),
                            )
                            .child(div().flex_1().h(px(40.)).child(waveform(
                                move |n| bars.waveform(n),
                                position,
                                accent,
                                muted.opacity(0.6),
                            )))
                            .child(
                                div()
                                    .text_color(muted)
                                    .child(format!("{:.1} s", cleaned.seconds())),
                            ),
                    )
                    .child(
                        h_flex()
                            .gap_3()
                            .justify_between()
                            .child(match advice {
                                Some(advice) => {
                                    div().flex_1().min_w_0().text_color(warning).child(advice)
                                }
                                None => div().flex_1().min_w_0().text_color(muted).child(
                                    "Sounds good. Silence was trimmed and the level evened out.",
                                ),
                            })
                            .child(
                                Button::new("discard")
                                    .flex_shrink_0()
                                    .ghost()
                                    .small()
                                    .icon(IconName::RotateCcw)
                                    .label("Start over")
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.stop(cx);
                                        this.new_voice.sample = Sample::None;
                                        cx.notify();
                                    })),
                            ),
                    )
            }
        }
    }
}
