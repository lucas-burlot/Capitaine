use capitaine::{icons, theme, workspace};
use gpui_kit::component::TitleBar;
use gpui_kit::*;

fn main() {
    env_logger::Builder::from_env(env_logger::Env::default().default_filter_or("warn,capitaine=info")).init();
    gpui_kit::application().with_assets(icons::Assets).run(|cx| {
        capitaine::init(cx);
        // Closing the window quits: the shells can't outlive it anyway.
        cx.on_window_closed(|cx, _| cx.quit()).detach();

        let bounds = Bounds::centered(None, size(px(1400.), px(900.)), cx);
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(bounds)),
            window_min_size: Some(size(px(720.), px(480.))),
            app_id: Some("capitaine-native".into()),
            ..TitleBar::window_options()
        };
        gpui_kit::open_window(options, cx, |window, cx| {
            theme::install(window, cx);
            cx.new(|cx| workspace::Workspace::new(window, cx))
        })
        .expect("ouverture de la fenêtre");
        cx.activate(true);
    });
}
