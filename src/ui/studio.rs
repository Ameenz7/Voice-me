//! Where a script becomes speech.
use gpui_kit::component::{
    Disableable as _,
    button::{Button, ButtonVariant, ButtonVariants as _},
    input::Textarea,
    kbd::Kbd,
    select::Select,
};

use super::{widgets::page_header, *};

impl Studio {
    pub(super) fn render_studio(&self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if let EngineState::NoModel = self.engine_state {
            return self.render_setup(cx).into_any_element();
        }
        let script = self.script.read(cx).value();
        let empty = !script.chars().any(char::is_alphanumeric);
        let characters = script.chars().count();
        let generating = self.generation.as_ref().is_some_and(|g| g.key == "script");
        let muted = cx.theme().muted_foreground;
        let status = match (&self.engine_state, &self.last_stats) {
            (EngineState::Failed(error), _) => format!("The model can't be loaded: {error}"),
            (_, Some(stats)) if stats.audio_seconds > 0.0 && self.generation.is_none() => format!(
                "{:.1} s made in {:.2} s · first sound {:.0} ms",
                stats.audio_seconds,
                stats.total_ms / 1000.0,
                stats.first_audio_ms
            ),
            _ if characters > 0 => format!("{characters} characters"),
            _ => String::new(),
        };

        let new = Button::new("new-script")
            .ghost()
            .icon(IconName::Plus)
            .label("New")
            .tooltip("Start a new script (Ctrl+N)")
            .on_click(cx.listener(|this, _, window, cx| this.new_script(window, cx)));

        v_flex()
            .size_full()
            .child(page_header("Studio", Some(new.into_any_element())))
            .child(
                div().flex_1().min_h_0().px_4().child(
                    Textarea::new(&self.script)
                        .appearance(false)
                        .aria_label("Script")
                        .size_full()
                        .text_size(px(16.)),
                ),
            )
            .child(
                h_flex()
                    .flex_shrink_0()
                    .gap_3()
                    .px_6()
                    .py_4()
                    .border_t_1()
                    .border_color(cx.theme().border)
                    .child(
                        div().w(px(280.)).child(
                            Select::new(&self.voice_select)
                                .accessibility_label("Voice")
                                .placeholder("Voice"),
                        ),
                    )
                    .child(
                        div().w(px(150.)).child(
                            Select::new(&self.language_select).accessibility_label("Language"),
                        ),
                    )
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .truncate()
                            .text_xs()
                            .text_color(muted)
                            .child(status),
                    )
                    .children(
                        Keystroke::parse("ctrl-enter").ok().filter(|_| !generating).map(Kbd::new),
                    )
                    .child(if generating {
                        Button::new("cancel")
                            .icon(IconName::Square)
                            .label("Stop")
                            .on_click(cx.listener(|this, _, _, cx| this.stop(cx)))
                    } else {
                        Button::new("generate")
                            .primary()
                            .icon(IconName::AudioLines)
                            .label("Generate")
                            .disabled(empty || !self.is_ready())
                            .on_click(cx.listener(|this, _, window, cx| this.generate(window, cx)))
                    }),
            )
            .into_any_element()
    }

    /// Asks first when the text would be lost: History keeps only what was generated.
    pub(super) fn new_script(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let text = self.script.read(cx).value();
        if text.trim().is_empty() || self.history.iter().any(|entry| entry.text == *text) {
            self.clear_script(window, cx);
            return;
        }
        let studio = cx.entity().downgrade();
        window.open_alert_dialog(cx, move |alert, _, _| {
            let studio = studio.clone();
            alert
                .title("Discard this script?")
                .description("It isn't in History, so the text will be lost.")
                .confirm()
                .ok_text("Discard")
                .ok_variant(ButtonVariant::Danger)
                .on_ok(move |_, window, cx| {
                    let studio = studio.clone();
                    // After the dialog has closed and given the focus back.
                    window.defer(cx, move |window, cx| {
                        let _ = studio.update(cx, |this, cx| this.clear_script(window, cx));
                    });
                    true
                })
        });
    }

    fn clear_script(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.stop(cx);
        self.now = None;
        self.last_stats = None;
        self.script.update(cx, |script, cx| script.set_value("", window, cx));
        self.show(Page::Studio, window, cx);
    }

    /// The first run: the model has to be downloaded once.
    fn render_setup(&self, cx: &mut Context<Self>) -> impl IntoElement {
        v_flex()
            .size_full()
            .items_center()
            .justify_center()
            .child(
                v_flex()
                    .w(px(460.))
                    .gap_5()
                    .child(
                        v_flex()
                            .gap_1()
                            .child(
                                div()
                                    .text_lg()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child("Download the voice model"),
                            )
                            .child(div().text_sm().text_color(cx.theme().muted_foreground).child(
                                "NeuTTS Mini 1 is a one-time download of 122 MB. After that, everything runs on this computer.",
                            )),
                    )
                    .child(self.render_download(Part::Core, cx)),
            )
    }
}
