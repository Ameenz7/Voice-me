//! The voice library.
use gpui_kit::component::{
    Disableable as _, Sizable as _,
    button::{Button, ButtonVariant, ButtonVariants as _},
    dialog::{DialogAction, DialogClose, DialogFooter},
    input::Input,
    menu::{DropdownMenu as _, PopupMenuItem},
    scroll::ScrollableElement as _,
};

use super::{
    widgets::{page_header, section_title},
    *,
};

fn id(prefix: &str, voice: &str) -> SharedString {
    format!("{prefix}-{voice}").into()
}

impl Studio {
    pub(super) fn render_voices(&self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let new_voice = Button::new("new-voice")
            .primary()
            .icon(IconName::Plus)
            .label("New voice")
            .on_click(cx.listener(|this, _, window, cx| this.show(Page::NewVoice, window, cx)));
        let (stock, own): (Vec<&Voice>, Vec<&Voice>) = self.voices.iter().partition(|v| v.stock);
        let mine = if own.is_empty() {
            div()
                .py_4()
                .text_sm()
                .text_color(cx.theme().muted_foreground)
                .child("None yet. A voice needs 5 to 8 seconds of clear speech.")
                .into_any_element()
        } else {
            v_flex().children(own.into_iter().map(|v| self.voice_row(v, cx))).into_any_element()
        };
        v_flex().size_full().child(page_header("Voices", Some(new_voice.into_any_element()))).child(
            div().flex_1().min_h_0().child(
                div().size_full().overflow_y_scrollbar().child(
                    v_flex()
                        .px_6()
                        .pb_8()
                        .gap_6()
                        .child(v_flex().gap_1().child(section_title("Your voices", cx)).child(mine))
                        .child(v_flex().gap_1().child(section_title("Built-in voices", cx)).child(
                            v_flex().children(stock.into_iter().map(|v| self.voice_row(v, cx))),
                        )),
                ),
            ),
        )
    }

    fn voice_row(&self, voice: &Voice, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let key = format!("voice:{}", voice.id);
        let playing = self.is_playing(&key);
        let selected = voice.id == self.settings.voice;
        let (listen, choose) = (voice.id.clone(), voice.id.clone());
        let theme = cx.theme();
        h_flex()
            .id(id("voice", &voice.id))
            .h(px(44.))
            .px_2()
            .gap_3()
            .rounded(theme.radius)
            .hover(|el| el.bg(theme.list_hover))
            .child(
                Button::new(id("listen", &voice.id))
                    .ghost()
                    .small()
                    .icon(if playing { IconName::Square } else { IconName::Play })
                    .accessibility_label(format!(
                        "{} {}",
                        if playing { "Stop" } else { "Preview" },
                        voice.name
                    ))
                    .tooltip(if playing { "Stop" } else { "Preview" })
                    .disabled(!self.is_ready())
                    .on_click(cx.listener(move |this, _, window, cx| {
                        if this.is_playing(&format!("voice:{listen}")) {
                            this.stop(cx)
                        } else {
                            this.preview(&listen, window, cx)
                        }
                    })),
            )
            .child(div().w(px(200.)).truncate().text_sm().child(voice.name.clone()))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_sm()
                    .text_color(theme.muted_foreground)
                    .child(voice.detail.clone()),
            )
            .child(if selected {
                h_flex()
                    .gap_1()
                    .px_2()
                    .text_sm()
                    .text_color(theme.link)
                    .child(Icon::new(IconName::Check).small())
                    .child("In use")
                    .into_any_element()
            } else {
                Button::new(id("use", &voice.id))
                    .ghost()
                    .small()
                    .label("Use")
                    .accessibility_label(format!("Use {}", voice.name))
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.choose_voice(&choose, window, cx);
                        this.show(Page::Studio, window, cx);
                    }))
                    .into_any_element()
            })
            .when(!voice.stock, |el| el.child(self.voice_menu(voice, cx)))
    }

    fn voice_menu(&self, voice: &Voice, cx: &mut Context<Self>) -> impl IntoElement + use<> {
        let studio = cx.entity().downgrade();
        let voice = voice.clone();
        Button::new(id("more", &voice.id))
            .ghost()
            .small()
            .icon(IconName::Ellipsis)
            .accessibility_label(format!("More for {}", voice.name))
            .dropdown_menu_with_anchor(Anchor::TopRight, move |menu, _, _| {
                let (rename, delete) = (studio.clone(), studio.clone());
                let (renamed, deleted) = (voice.clone(), voice.clone());
                menu.item(PopupMenuItem::new("Rename…").icon(IconName::Pencil).on_click(
                    move |_, window, cx| {
                        let _ = rename.update(cx, |this, cx| this.ask_rename(&renamed, window, cx));
                    },
                ))
                .item(
                    PopupMenuItem::new("Delete…").icon(IconName::Trash).danger().on_click(
                        move |_, window, cx| {
                            let _ =
                                delete.update(cx, |this, cx| this.ask_delete(&deleted, window, cx));
                        },
                    ),
                )
            })
    }

    fn ask_rename(&mut self, voice: &Voice, window: &mut Window, cx: &mut Context<Self>) {
        let input = cx.new(|cx| InputState::new(window, cx).default_value(voice.name.clone()));
        let (studio, id) = (cx.entity().downgrade(), voice.id.clone());
        let first = std::cell::Cell::new(true);
        window.open_dialog(cx, move |dialog, window, cx| {
            if first.replace(false) {
                input.focus_handle(cx).focus(window, cx);
            }
            let (studio, id, value) = (studio.clone(), id.clone(), input.clone());
            dialog
                .title("Rename voice")
                .w(px(400.))
                .child(Input::new(&input).aria_label("Name"))
                .footer(
                    DialogFooter::new()
                        .gap_2()
                        .child(
                            DialogClose::new()
                                .child(Button::new("cancel").outline().label("Cancel")),
                        )
                        .child(
                            DialogAction::new()
                                .child(Button::new("rename").primary().label("Rename")),
                        ),
                )
                .on_ok(move |_, window, cx| {
                    let name = value.read(cx).value().trim().to_owned();
                    if name.is_empty() {
                        return false;
                    }
                    let _ =
                        studio.update(cx, |this, cx| match this.store.rename_voice(&id, &name) {
                            Ok(()) => this.reload_voices(window, cx),
                            Err(error) => notify_error(
                                "Can't rename the voice",
                                format!("{error:#}"),
                                window,
                                cx,
                            ),
                        });
                    true
                })
        });
    }

    fn ask_delete(&mut self, voice: &Voice, window: &mut Window, cx: &mut Context<Self>) {
        let (studio, id, name) = (cx.entity().downgrade(), voice.id.clone(), voice.name.clone());
        window.open_alert_dialog(cx, move |alert, _, _| {
            let (studio, id) = (studio.clone(), id.clone());
            alert
                .title(format!("Delete “{name}”?"))
                .description("The voice and its recording are deleted from this computer. This can't be undone.")
                .confirm()
                .ok_text("Delete")
                .ok_variant(ButtonVariant::Danger)
                .on_ok(move |_, window, cx| {
                    let _ = studio.update(cx, |this, cx| {
                        match this.store.delete_voice(&id) {
                            Ok(()) => this.reload_voices(window, cx),
                            Err(error) => {
                                notify_error("Can't delete the voice", format!("{error:#}"), window, cx)
                            }
                        }
                    });
                    true
                })
        });
    }
}
