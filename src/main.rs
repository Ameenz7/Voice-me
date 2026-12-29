mod ui;

use gpui_kit::{
    component::{Theme, ThemeRegistry, TitleBar, input::Paste},
    *,
};
use voice_me::store::{Appearance, Store};

actions!(
    voice_me,
    [
        Quit,
        StopAll,
        TogglePlayback,
        SpaceKey,
        NewScript,
        ShowStudio,
        ShowVoices,
        ShowHistory,
        ShowSettings
    ]
);

const APP_ID: &str = "voice-me";

pub fn apply_appearance(appearance: Appearance, cx: &mut App) {
    let name = match appearance {
        Appearance::Dark => "Hybrid Dark",
        Appearance::Light => "Hybrid Light",
    };
    if let Some(theme) = ThemeRegistry::global(cx).themes().get(name).cloned() {
        Theme::update(cx, |current| {
            current.apply_config(&theme);
            current.mode = theme.mode;
        });
    }
    cx.refresh_windows();
}

fn main() {
    if std::env::args().any(|arg| arg == "--version") {
        println!("voice-me {} (NeuTTS {})", env!("CARGO_PKG_VERSION"), voice_me::neutts::version());
        return;
    }
    #[cfg(target_arch = "x86_64")]
    if !std::is_x86_feature_detected!("avx2") {
        eprintln!("Voice Me needs a processor with AVX2 (Intel from 2013, AMD from 2015).");
        std::process::exit(1);
    }
    let store = match Store::open() {
        Ok(store) => store,
        Err(error) => {
            eprintln!("Voice Me can't start: {error:#}");
            std::process::exit(1);
        }
    };
    gpui_kit::application().with_assets(gpui_kit::assets::AllAssets).run(move |cx| {
        gpui_kit::init(cx);
        ThemeRegistry::global_mut(cx)
            .load_themes_from_str(include_str!("../assets/hybrid.json"))
            .expect("the built-in theme is valid");
        apply_appearance(store.settings().appearance, cx);

        cx.bind_keys([
            KeyBinding::new("ctrl-q", Quit, None),
            KeyBinding::new("escape", StopAll, Some("VoiceMe")),
            KeyBinding::new("space", SpaceKey, Some("VoiceMe")),
            KeyBinding::new("ctrl-p", TogglePlayback, Some("VoiceMe")),
            KeyBinding::new("ctrl-n", NewScript, Some("VoiceMe")),
            // Text fields have their own use for these two.
            KeyBinding::new("ctrl-p", TogglePlayback, Some("VoiceMe > Input")),
            KeyBinding::new("ctrl-n", NewScript, Some("VoiceMe > Input")),
            // Dictation tools such as Hex paste this way, so that it works in terminals too.
            KeyBinding::new("ctrl-shift-v", Paste, Some("Input")),
            KeyBinding::new("ctrl-1", ShowStudio, Some("VoiceMe")),
            KeyBinding::new("ctrl-2", ShowVoices, Some("VoiceMe")),
            KeyBinding::new("ctrl-3", ShowHistory, Some("VoiceMe")),
            KeyBinding::new("ctrl-4", ShowSettings, Some("VoiceMe")),
        ]);
        cx.on_action(|_: &Quit, cx| cx.quit());
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();

        let options = WindowOptions {
            window_bounds: Some(WindowBounds::centered(None, size(px(1120.), px(740.)), cx)),
            window_min_size: Some(size(px(860.), px(560.))),
            window_decorations: Some(WindowDecorations::Client),
            app_id: Some(APP_ID.to_owned()),
            ..TitleBar::window_options()
        };
        gpui_kit::open_window(options, cx, move |window, cx| {
            window.set_window_title("Voice Me");
            cx.new(|cx| ui::Studio::new(store, window, cx))
        })
        .detach_and_log_err(cx);
        cx.activate(true);
    });
}
