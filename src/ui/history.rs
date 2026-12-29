//! Everything generated before.
use gpui_kit::component::{
    Sizable as _,
    button::{Button, ButtonVariants as _},
    scroll::ScrollableElement as _,
};

use super::{
    widgets::{ago, clock, empty_state, page_header},
    *,
};

fn id(prefix: &str, entry: &str) -> SharedString {
    format!("{prefix}-{entry}").into()
}

impl Studio {
    pub(super) fn render_history(
        &self,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let list = if self.history.is_empty() {
            empty_state(
                "Nothing here yet",
                "Speech you generate in the Studio is kept here.",
                None,
                cx,
            )
            .into_any_element()
        } else {
            div()
                .size_full()
                .overflow_y_scrollbar()
                .child(
                    v_flex()
                        .px_6()
                        .pb_8()
                        .children(self.history.iter().map(|entry| self.history_row(entry, cx))),
                )
                .into_any_element()
        };
        let clear = (!self.history.is_empty()).then(|| {
            Button::new("clear-history")
                .ghost()
                .icon(IconName::Trash)
                .accessibility_label("Clear history")
                .tooltip("Clear history")
                .on_click(cx.listener(|this, _, window, cx| this.ask_clear_history(window, cx)))
                .into_any_element()
        });
        v_flex()
            .size_full()
            .child(page_header("History", clear))
            .child(div().flex_1().min_h_0().child(list))
    }

    fn history_row(
        &self,
        entry: &HistoryEntry,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let playing = self.is_playing(&format!("history:{}", entry.id));
        let theme = cx.theme();
        let [listen, reuse, export, delete] = std::array::from_fn(|_| entry.id.clone());
        h_flex()
            .id(id("entry", &entry.id))
            .py_2()
            .px_2()
            .gap_3()
            .rounded(theme.radius)
            .hover(|el| el.bg(theme.list_hover))
            .child(
                Button::new(id("listen", &entry.id))
                    .ghost()
                    .small()
                    .icon(if playing { IconName::Square } else { IconName::Play })
                    .accessibility_label(if playing { "Stop" } else { "Play" })
                    .tooltip(if playing { "Stop" } else { "Play" })
                    .on_click(cx.listener(move |this, _, window, cx| {
                        if this.is_playing(&format!("history:{listen}")) {
                            this.stop(cx)
                        } else {
                            this.open_entry(&listen, false, window, cx)
                        }
                    })),
            )
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .gap_0p5()
                    .child(div().text_sm().truncate().child(
                        entry.text.split_whitespace().take(40).collect::<Vec<_>>().join(" "),
                    ))
                    .child(div().text_xs().text_color(theme.muted_foreground).child(format!(
                        "{} · {} · {}",
                        entry.voice_name,
                        clock(entry.seconds.max(1.0)),
                        ago(entry.created_at)
                    ))),
            )
            .child(
                Button::new(id("reuse", &entry.id))
                    .ghost()
                    .small()
                    .icon(IconName::Pencil)
                    .accessibility_label("Edit in Studio")
                    .tooltip("Edit in Studio")
                    .on_click(
                        cx.listener(move |this, _, window, cx| this.reuse(&reuse, window, cx)),
                    ),
            )
            .child(
                Button::new(id("export", &entry.id))
                    .ghost()
                    .small()
                    .icon(IconName::Download)
                    .accessibility_label("Export")
                    .tooltip("Export as WAV")
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.open_entry(&export, true, window, cx)
                    })),
            )
            .child(
                Button::new(id("delete", &entry.id))
                    .ghost()
                    .small()
                    .icon(IconName::Trash)
                    .accessibility_label("Delete")
                    .tooltip("Delete")
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.ask_delete_entry(&delete, window, cx)
                    })),
            )
    }

    /// Reads the audio in the background, then plays or exports it.
    fn open_entry(&mut self, id: &str, export: bool, window: &mut Window, cx: &mut Context<Self>) {
        let Some(entry) = self.history.iter().find(|e| e.id == id).cloned() else { return };
        let path = self.store.history_audio(id);
        let read = cx.background_spawn(async move {
            decode::read_wav(&path)
                .map(|(samples, rate)| Arc::new(Track::from_samples(rate, &samples)))
        });
        cx.spawn_in(window, async move |this, cx| {
            let result = read.await;
            let _ = this.update_in(cx, |this, window, cx| match result {
                Ok(track) if export => {
                    this.export(track, format!("{}.wav", entry.voice_name), window, cx)
                }
                Ok(track) => {
                    words_of(&entry).into_iter().for_each(|word| track.push_word(word));
                    this.stop(cx);
                    this.leave_text(window, cx);
                    this.play(
                        format!("history:{}", entry.id),
                        entry.voice_name,
                        entry.text,
                        track,
                        cx,
                    );
                }
                Err(error) => {
                    notify_error("Can't open the recording", format!("{error:#}"), window, cx)
                }
            });
        })
        .detach();
    }

    fn reuse(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(entry) = self.history.iter().find(|e| e.id == id).cloned() else { return };
        self.script.update(cx, |script, cx| script.set_value(entry.text, window, cx));
        self.choose_voice(&entry.voice, window, cx);
        self.show(Page::Studio, window, cx);
    }

    fn ask_clear_history(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let studio = cx.entity().downgrade();
        let title = match self.history.len() {
            1 => "Delete the 1 recording in History?".to_owned(),
            n => format!("Delete all {n} recordings in History?"),
        };
        window.open_alert_dialog(cx, move |alert, _, _| {
            let studio = studio.clone();
            alert
                .title(title.clone())
                .description("They are deleted from this computer. This can't be undone. Exported copies stay.")
                .confirm()
                .ok_text("Delete all")
                .ok_variant(gpui_kit::component::button::ButtonVariant::Danger)
                .on_ok(move |_, window, cx| {
                    let _ = studio.update(cx, |this, cx| this.clear_history(window, cx));
                    true
                })
        });
    }

    fn clear_history(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        // The player lets go of a recording that no longer exists.
        if self.now.as_ref().is_some_and(|now| now.key.starts_with("history:")) {
            self.stop(cx);
            self.now = None;
        }
        if let Err(error) = self.store.clear_history() {
            notify_error("Can't clear the history", format!("{error:#}"), window, cx);
        }
        self.history = self.store.history();
        cx.notify();
    }

    fn ask_delete_entry(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let (studio, id) = (cx.entity().downgrade(), id.to_owned());
        window.open_alert_dialog(cx, move |alert, _, _| {
            let (studio, id) = (studio.clone(), id.clone());
            alert
                .title("Delete this recording?")
                .description("It is deleted from this computer. Exported copies stay.")
                .confirm()
                .ok_text("Delete")
                .ok_variant(gpui_kit::component::button::ButtonVariant::Danger)
                .on_ok(move |_, window, cx| {
                    let _ = studio.update(cx, |this, cx| {
                        match this.store.delete_history(&id) {
                            Ok(()) => this.history.retain(|e| e.id != id),
                            Err(error) => notify_error(
                                "Can't delete the recording",
                                format!("{error:#}"),
                                window,
                                cx,
                            ),
                        }
                        cx.notify();
                    });
                    true
                })
        });
    }
}
