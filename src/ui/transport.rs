//! The player along the bottom of the window: waveform, spoken words, playback controls.
use gpui_kit::component::{
    Disableable as _, Sizable as _,
    button::{Button, ButtonVariants as _},
    slider::Slider,
};

use super::{
    widgets::{caption, clock, waveform},
    *,
};

impl Studio {
    pub(super) fn render_transport(
        &self,
        _: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let now = self.now.as_ref().expect("drawn only when there is something to play");
        let theme = cx.theme();
        let (track, active) = (now.track.clone(), self.player.is_active());
        let paused = self.player.is_paused();
        let duration = track.duration();
        let time =
            if active { self.player.position() as f64 / track.sample_rate as f64 } else { 0.0 };
        let progress = if duration > 0.0 { (time / duration) as f32 } else { 0.0 };
        let growing = !track.is_complete();

        let words = track.word_at(time).filter(|_| active).and_then(|w| caption(&now.text, w, 90));
        let line = match words {
            Some((shown, word)) => StyledText::new(shown)
                .with_highlights([(
                    word,
                    HighlightStyle { color: Some(theme.link), ..Default::default() },
                )])
                .into_any_element(),
            None => div()
                .truncate()
                .text_color(theme.muted_foreground)
                .child(now.text.lines().next().unwrap_or_default().to_owned())
                .into_any_element(),
        };

        let bars = track.clone();
        let (played, rest) = (theme.primary, theme.muted_foreground.opacity(0.45));
        let exported = track.clone();
        let file_name = format!("{}.wav", now.title);
        let (muted, border, background) = (theme.muted_foreground, theme.border, theme.sidebar);

        v_flex()
            .flex_shrink_0()
            .gap_2()
            .px_4()
            .pt_3()
            .pb_3()
            .border_t_1()
            .border_color(border)
            .bg(background)
            .child(
                h_flex()
                    .gap_3()
                    .text_sm()
                    .child(
                        div()
                            .flex_shrink_0()
                            .font_weight(FontWeight::MEDIUM)
                            .child(now.title.clone()),
                    )
                    .child(
                        div().flex_1().min_w_0().overflow_hidden().whitespace_nowrap().child(line),
                    ),
            )
            .child(
                h_flex()
                    .gap_3()
                    .child(
                        Button::new("play")
                            .primary()
                            .icon(if active && !paused { IconName::Pause } else { IconName::Play })
                            .accessibility_label(if active && !paused { "Pause" } else { "Play" })
                            .tooltip(if active && !paused {
                                "Pause (Space or Ctrl+P)"
                            } else {
                                "Play (Space or Ctrl+P)"
                            })
                            .disabled(track.is_empty() && !growing)
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.leave_text(window, cx);
                                this.toggle_playback(cx)
                            })),
                    )
                    .child(
                        Button::new("stop")
                            .ghost()
                            .icon(IconName::Square)
                            .accessibility_label("Stop")
                            .tooltip("Stop (Esc)")
                            .disabled(!active && self.generation.is_none())
                            .on_click(cx.listener(|this, _, _, cx| this.stop(cx))),
                    )
                    .child(
                        div()
                            .id("waveform")
                            .relative()
                            .flex_1()
                            .h(px(40.))
                            .child(waveform(move |n| bars.waveform(n), progress, played, rest))
                            .child(self.seek_area(cx)),
                    )
                    .child(
                        div()
                            .flex_shrink_0()
                            .min_w(px(78.))
                            .text_sm()
                            .text_color(muted)
                            .child(format!("{} / {}", clock(time), clock(duration))),
                    )
                    .child(Icon::new(IconName::Volume2).small().text_color(muted))
                    .child(
                        div()
                            .w(px(80.))
                            .child(Slider::new(&self.volume).accessibility_label("Volume")),
                    )
                    .child(
                        Button::new("export")
                            .ghost()
                            .icon(IconName::Download)
                            .label("Export")
                            .tooltip("Save as a WAV file")
                            .disabled(growing || track.is_empty())
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.export(exported.clone(), file_name.clone(), window, cx)
                            })),
                    ),
            )
    }

    /// Lies over the waveform and turns a click into a position.
    fn seek_area(&self, cx: &mut Context<Self>) -> impl IntoElement {
        let studio = cx.entity().downgrade();
        canvas(
            |bounds, window, _| window.insert_hitbox(bounds, HitboxBehavior::Normal),
            move |bounds, hitbox, window, _| {
                window.on_mouse_event(move |event: &MouseDownEvent, phase, window, cx| {
                    if phase != DispatchPhase::Bubble
                        || event.button != MouseButton::Left
                        || !hitbox.is_hovered(window)
                    {
                        return;
                    }
                    let fraction = (event.position.x - bounds.origin.x) / bounds.size.width;
                    let _ = studio.update(cx, |this, cx| {
                        this.leave_text(window, cx);
                        this.seek(fraction, cx)
                    });
                });
            },
        )
        .absolute()
        .top_0()
        .left_0()
        .size_full()
    }
}
