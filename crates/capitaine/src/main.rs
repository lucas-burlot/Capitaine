use capitaine::workspace;
use gpui_kit::component::TitleBar;
use gpui_kit::*;
use store::ui_state::UiState;
use ui::{icons, theme};

fn main() {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("warn,capitaine=info")).init();
    gpui_kit::application().with_assets(icons::Assets).run(|cx| {
        capitaine::init(cx);
        // Closing the window quits: the shells can't outlive it anyway.
        cx.on_window_closed(|cx, _| cx.quit()).detach();

        // Where the window was last time, at least its minimum size.
        let window_bounds = match UiState::load().window.filter(|w| w.width >= 720. && w.height >= 480.) {
            Some(place) => {
                let bounds = Bounds::new(point(px(place.x), px(place.y)), size(px(place.width), px(place.height)));
                if place.maximized { WindowBounds::Maximized(bounds) } else { WindowBounds::Windowed(bounds) }
            }
            None => WindowBounds::Windowed(Bounds::centered(None, size(px(1400.), px(900.)), cx)),
        };
        let options = WindowOptions {
            window_bounds: Some(window_bounds),
            window_min_size: Some(size(px(720.), px(480.))),
            app_id: Some("capitaine".into()),
            ..TitleBar::window_options()
        };
        theme::select(&UiState::load().theme);
        gpui_kit::open_window(options, cx, |window, cx| {
            theme::install(window, cx);
            cx.new(|cx| workspace::Workspace::new(window, cx))
        })
        .expect("ouverture de la fenêtre");
        cx.activate(true);
    });
}
