//! Model, devices, performance and preferences.
use gpui_kit::component::{
    Disableable as _, Sizable as _,
    button::{Button, ButtonVariants as _},
    input::Input,
    link::Link,
    progress::Progress,
    scroll::ScrollableElement as _,
    select::Select,
    switch::Switch,
};

use super::{
    widgets::{page_header, section_title},
    *,
};

fn row(
    label: &'static str,
    detail: impl Into<SharedString>,
    control: impl IntoElement,
    cx: &App,
) -> impl IntoElement {
    let detail = detail.into();
    h_flex()
        .py_3()
        .gap_6()
        .justify_between()
        .border_b_1()
        .border_color(cx.theme().border)
        .child(
            v_flex().flex_1().min_w_0().gap_0p5().text_sm().child(label).when(
                !detail.is_empty(),
                |el| {
                    el.child(div().text_xs().text_color(cx.theme().muted_foreground).child(detail))
                },
            ),
        )
        .child(div().flex_shrink_0().child(control))
}

impl Studio {
    pub(super) fn render_settings(
        &self,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let models = self.store.models_dir();
        let core = Part::Core.is_installed(&models);
        let japanese = Part::Japanese.is_installed(&models);
        let wide = |select: &Entity<Choices>, label: &'static str| {
            div().w(px(300.)).child(Select::new(select).accessibility_label(label))
        };
        let model_detail = match &self.engine_state {
            EngineState::Failed(error) => format!("Failed to load: {error}"),
            EngineState::Loading => "Loading…".to_owned(),
            EngineState::Ready => {
                format!(
                    "Installed and loaded. Engine {}, running on the processor.",
                    neutts::version()
                )
            }
            EngineState::NoModel => "Not installed. 122 MB.".to_owned(),
        };
        let downloading = self.download.as_ref().map(|d| d.part);

        v_flex()
            .size_full()
            .child(page_header("Settings", None))
            .child(
                div().flex_1().min_h_0().child(
                    div().size_full().overflow_y_scrollbar().child(
                        v_flex()
                            .max_w(px(760.))
                            .px_6()
                            .pb_8()
                            .gap_8()
                            .child(
                                v_flex()
                                    .child(section_title("Model", cx))
                                    .child(row(
                                        "NeuTTS Mini 1",
                                        model_detail,
                                        Button::new("reload")
                                            .outline()
                                            .small()
                                            .label("Reload")
                                            .disabled(!core || self.generation.is_some())
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.load_model();
                                                cx.notify();
                                            })),
                                        cx,
                                    ))
                                    .when(!core, |el| {
                                        el.child(div().py_3().child(self.render_download(Part::Core, cx)))
                                    })
                                    .child(row(
                                        "Japanese dictionary",
                                        if japanese { "Installed." } else { "Only Japanese text needs it. 107 MB." },
                                        Button::new("japanese")
                                            .outline()
                                            .small()
                                            .label(if japanese { "Installed" } else { "Download" })
                                            .disabled(japanese || !core || downloading.is_some())
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.start_download(Part::Japanese, window, cx)
                                            })),
                                        cx,
                                    ))
                                    .when(
                                        core && !japanese
                                            && (downloading.is_some() || models::saved_token().is_none()),
                                        |el| el.child(div().py_3().child(self.render_download(Part::Japanese, cx))),
                                    ),
                            )
                            .child(
                                v_flex()
                                    .child(section_title("Audio", cx))
                                    .child(row("Output", "", wide(&self.output_select, "Output device"), cx))
                                    .child(row("Microphone", "", wide(&self.input_select, "Microphone"), cx)),
                            )
                            .child(
                                v_flex()
                                    .child(section_title("Generation", cx))
                                    .child(row(
                                        "Processor threads",
                                        "More isn't always faster. Changing this reloads the model.",
                                        wide(&self.threads_select, "Processor threads"),
                                        cx,
                                    ))
                                    .child(row(
                                        "Same delivery every time",
                                        "Off: each generation is a new take, with slightly different pacing and tone.",
                                        Switch::new("fixed-seed")
                                            .accessibility_label("Same delivery every time")
                                            .checked(self.settings.fixed_seed)
                                            .on_change(cx.listener(|this, on, _, cx| {
                                                this.settings.fixed_seed = *on;
                                                this.save_settings(cx);
                                                cx.notify();
                                            })),
                                        cx,
                                    )),
                            )
                            .child(
                                v_flex()
                                    .child(section_title("Application", cx))
                                    .child(row(
                                        "Light appearance",
                                        "",
                                        Switch::new("light")
                                            .accessibility_label("Light appearance")
                                            .checked(self.settings.appearance == store::Appearance::Light)
                                            .on_change(cx.listener(|this, on, _, cx| {
                                                this.settings.appearance = if *on {
                                                    store::Appearance::Light
                                                } else {
                                                    store::Appearance::Dark
                                                };
                                                crate::apply_appearance(this.settings.appearance, cx);
                                                this.save_settings(cx);
                                                cx.notify();
                                            })),
                                        cx,
                                    ))
                                    .child(row(
                                        "Keep generated speech in History",
                                        "",
                                        Switch::new("history")
                                            .accessibility_label("Keep generated speech in History")
                                            .checked(self.settings.save_history)
                                            .on_change(cx.listener(|this, on, _, cx| {
                                                this.settings.save_history = *on;
                                                this.save_settings(cx);
                                                cx.notify();
                                            })),
                                        cx,
                                    ))
                                    .child(row(
                                        "Files",
                                        "Voices, history and models are stored only on this computer.",
                                        Button::new("files").outline().small().label("Open folder").on_click(
                                            cx.listener(|this, _, _, cx| {
                                                if let Some(folder) = this.store.models_dir().parent() {
                                                    cx.open_with_system(folder);
                                                }
                                            }),
                                        ),
                                        cx,
                                    )),
                            ),
                    ),
                ),
            )
    }

    /// Token field and button, or the progress of a download.
    pub(super) fn render_download(&self, part: Part, cx: &mut Context<Self>) -> impl IntoElement {
        let muted = cx.theme().muted_foreground;
        if let Some(download) = &self.download {
            let done = download.done.load(Ordering::Relaxed) as f32 / 1e6;
            let total = download.total.load(Ordering::Relaxed) as f32 / 1e6;
            let label = if total > 0.0 {
                format!("{done:.0} of {total:.0} MB")
            } else {
                "Checking files…".to_owned()
            };
            return v_flex()
                .gap_2()
                .child(Progress::new("download").value(if total > 0.0 {
                    done / total * 100.0
                } else {
                    0.0
                }))
                .child(h_flex().justify_between().text_xs().text_color(muted).child(label).child(
                    Button::new("cancel-download").ghost().small().label("Cancel").on_click(
                        cx.listener(|this, _, _, _| {
                            if let Some(download) = &this.download {
                                download.cancel.store(true, Ordering::Release);
                            }
                        }),
                    ),
                ))
                .into_any_element();
        }
        let saved = models::saved_token().is_some();
        v_flex()
            .gap_3()
            .text_sm()
            .child(h_flex().gap_1().child("1.").child(
                Link::new("terms").href(models::PAGE).child("Accept the terms on the model page"),
            ))
            .child(if saved {
                h_flex().child("2. Your saved Hugging Face token will be used.").into_any_element()
            } else {
                v_flex()
                    .gap_2()
                    .child(
                        h_flex()
                            .gap_1()
                            .child("2.")
                            .child(
                                Link::new("token-page")
                                    .href(models::TOKENS_PAGE)
                                    .child("Create a Read token"),
                            )
                            .child("and paste it here:"),
                    )
                    .child(
                        Input::new(&self.token)
                            .content_type(gpui_kit::component::input::InputContentType::Password)
                            .aria_label("Hugging Face token"),
                    )
                    .child(
                        div()
                            .text_xs()
                            .text_color(muted)
                            .child("The token is only used for this download and isn't saved."),
                    )
                    .into_any_element()
            })
            .child(
                h_flex().child(
                    Button::new("download")
                        .primary()
                        .icon(IconName::Download)
                        .label("Download")
                        .on_click(cx.listener(move |this, _, window, cx| {
                            this.start_download(part, window, cx)
                        })),
                ),
            )
            .into_any_element()
    }
}
