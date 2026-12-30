//! Small pieces that several pages share.
use std::ops::Range;

use gpui_kit::{
    component::{
        ActiveTheme as _, Icon, IconName, Sizable as _, h_flex,
        searchable_list::SearchableListItem, v_flex,
    },
    *,
};

/// One line of a dropdown.
#[derive(Clone)]
pub struct Choice {
    pub value: SharedString,
    label: SharedString,
}

impl Choice {
    pub fn new(value: impl AsRef<str>, label: impl AsRef<str>) -> Self {
        Self { value: value.as_ref().to_owned().into(), label: label.as_ref().to_owned().into() }
    }
}

impl SearchableListItem for Choice {
    type Value = SharedString;

    fn title(&self) -> SharedString {
        self.label.clone()
    }

    fn value(&self) -> &SharedString {
        &self.value
    }
}

/// The window buttons of one side of the title bar. The title bar's own ones light up their whole
/// background under the pointer; here only the icon changes.
pub fn window_controls(
    buttons: [Option<WindowButton>; MAX_BUTTONS_PER_SIDE],
    window: &Window,
) -> Option<impl IntoElement + use<>> {
    // Otherwise the window manager draws a title bar with buttons of its own.
    if !matches!(window.window_decorations(), Decorations::Client { .. }) {
        return None;
    }
    let supported = window.window_controls();
    let maximized = window.is_maximized();
    let buttons = buttons.into_iter().flatten().filter_map(move |button| {
        let (label, icon) = match button {
            WindowButton::Minimize if !supported.minimize => return None,
            WindowButton::Maximize if !supported.maximize => return None,
            WindowButton::Minimize => ("Minimize", IconName::WindowMinimize),
            WindowButton::Maximize if maximized => ("Restore", IconName::WindowRestore),
            WindowButton::Maximize => ("Maximize", IconName::WindowMaximize),
            WindowButton::Close => ("Close", IconName::WindowClose),
        };
        let hover = rgb(if button == WindowButton::Close { 0x9b1111 } else { 0x6b6f73 });
        Some(
            h_flex()
                .id(label)
                .test_support()
                .role(Role::Button)
                .aria_label(label)
                .size(px(34.)) // As high as the title bar.
                .justify_center()
                .hover(move |style| style.text_color(hover))
                // A press here is a click, not the start of moving the window.
                .on_mouse_down(MouseButton::Left, |_, window, cx| {
                    window.prevent_default();
                    cx.stop_propagation();
                })
                .on_click(move |_, window, cx| {
                    cx.stop_propagation();
                    match button {
                        WindowButton::Minimize => window.minimize_window(),
                        WindowButton::Maximize => window.zoom_window(),
                        WindowButton::Close => window.remove_window(),
                    }
                })
                .child(Icon::new(icon).small()),
        )
    });
    Some(h_flex().flex_shrink_0().children(buttons))
}

pub fn page_header(title: &'static str, action: Option<AnyElement>) -> impl IntoElement {
    h_flex()
        .h(px(56.))
        .flex_shrink_0()
        .px_6()
        .justify_between()
        .child(div().text_lg().font_weight(FontWeight::SEMIBOLD).child(title))
        .children(action)
}

pub fn section_title(text: impl Into<SharedString>, cx: &App) -> impl IntoElement {
    div()
        .text_xs()
        .font_weight(FontWeight::MEDIUM)
        .text_color(cx.theme().muted_foreground)
        .child(text.into())
}

pub fn empty_state(
    title: &'static str,
    detail: &'static str,
    action: Option<AnyElement>,
    cx: &App,
) -> impl IntoElement {
    v_flex()
        .size_full()
        .items_center()
        .justify_center()
        .gap_1()
        .pb_12()
        .child(div().font_weight(FontWeight::MEDIUM).child(title))
        .child(div().text_sm().text_color(cx.theme().muted_foreground).child(detail))
        .children(action.map(|action| div().pt_4().child(action)))
}

pub fn clock(seconds: f64) -> String {
    let whole = seconds.max(0.0) as u64;
    format!("{}:{:02}", whole / 60, whole % 60)
}

pub fn ago(then: u64) -> String {
    let seconds = voice_me::store::now().saturating_sub(then);
    let plural = |n: u64, unit: &str| format!("{n} {unit}{} ago", if n == 1 { "" } else { "s" });
    match seconds {
        0..60 => "Just now".to_owned(),
        60..3600 => plural(seconds / 60, "minute"),
        3600..86_400 => plural(seconds / 3600, "hour"),
        _ => plural(seconds / 86_400, "day"),
    }
}

/// A waveform of rounded bars. Bars before `progress` are in the accent colour.
pub fn waveform(
    bars: impl Fn(usize) -> Vec<f32> + 'static,
    progress: f32,
    played: Hsla,
    rest: Hsla,
) -> impl IntoElement {
    const STEP: f32 = 4.0;
    const WIDTH: f32 = 2.0;
    canvas(
        move |bounds, _, _| bars((f32::from(bounds.size.width) / STEP) as usize),
        move |bounds, bars, window, _| {
            let height = f32::from(bounds.size.height);
            let count = bars.len().max(1) as f32;
            for (i, level) in bars.into_iter().enumerate() {
                // The square root keeps quiet speech visible.
                let bar = (level.min(1.0).sqrt() * height).max(WIDTH);
                let origin = bounds.origin + point(px(i as f32 * STEP), px((height - bar) / 2.0));
                let color = if (i as f32) < progress * count { played } else { rest };
                window.paint_quad(
                    fill(Bounds::new(origin, size(px(WIDTH), px(bar))), color)
                        .corner_radii(px(WIDTH / 2.0)),
                );
            }
        },
    )
    .size_full()
}

/// The words around the one being spoken, short enough for one line, and where that word is in them.
pub fn caption(text: &str, word: Range<usize>, max: usize) -> Option<(String, Range<usize>)> {
    let spoken = text.get(word.clone())?;
    let line_start = text[..word.start].rfind('\n').map_or(0, |i| i + 1);
    let line_end = text[word.end..].find('\n').map_or(text.len(), |i| word.end + i);
    // Fixed windows, so that the caption changes like a page instead of sliding with every word.
    let mut page = line_start..line_start;
    let mut count = 0;
    for part in text[line_start..line_end].split_inclusive(char::is_whitespace) {
        let n = part.chars().count();
        if count + n > max && !page.is_empty() {
            if page.contains(&word.start) {
                break;
            }
            page = page.end..page.end;
            count = 0;
        }
        page.end += part.len();
        count += n;
    }
    let page = page.start.min(word.start)..page.end.max(word.end);
    let shown = text[page.clone()].trim_end().to_owned();
    let start = word.start - page.start;
    let end = (start + spoken.len()).min(shown.len());
    (start < end).then_some((shown, start..end))
}

#[cfg(test)]
mod tests {
    use super::{ago, caption, clock};

    #[test]
    fn caption_pages_through_the_text() {
        let text = "one two three four\nfive six";
        let word = |w: &str| {
            let at = text.find(w).unwrap();
            caption(text, at..at + w.len(), 10).unwrap()
        };
        assert_eq!(word("two"), ("one two".into(), 4..7));
        assert_eq!(word("three"), ("three four".into(), 0..5));
        assert_eq!(word("four"), ("three four".into(), 6..10));
        assert_eq!(word("six"), ("five six".into(), 5..8));
        assert_eq!(caption("héllo", 0..2, 10), None);
    }

    #[test]
    fn times() {
        assert_eq!(clock(65.9), "1:05");
        assert_eq!(ago(0).split_once(' ').unwrap().1, "days ago");
    }
}
