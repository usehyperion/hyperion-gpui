use gpui_kit::*;
use tracing_subscriber::EnvFilter;

use crate::assets::Assets;
use crate::login::LoginView;

mod assets;
mod auth;
mod login;
mod theme;
mod ui;

fn init_tracing() {
    let filter = EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| EnvFilter::new("warn,hyperion_gpui=debug"));

    tracing_subscriber::fmt().with_env_filter(filter).init();
}

fn main() {
    init_tracing();

    application().with_assets(Assets).run(|cx| {
        gpui_kit::init(cx);

        let options = WindowOptions {
            titlebar: Some(TitlebarOptions {
                title: Some("Hyperion".into()),
                ..Default::default()
            }),
            ..Default::default()
        };

        gpui_kit::open_window(options, cx, |window, cx| {
            cx.new(|cx| LoginView::new(window, cx))
        })
        .detach_and_log_err(cx);
    })
}
