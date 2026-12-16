use gpui_kit::*;
use tracing_subscriber::EnvFilter;

use crate::assets::Assets;
use crate::root::Root;

mod assets;
mod auth;
mod cheermote;
mod emote;
mod irc;
mod login;
mod message;
mod pubsub;
mod root;
mod session;
mod theme;
mod ui;
mod ws;

fn init_tracing() {
    let filter = EnvFilter::try_from_default_env()
        .unwrap_or_else(|_| EnvFilter::new("warn,hyperion_gpui=debug"));

    tracing_subscriber::fmt().with_env_filter(filter).init();
}

fn main() {
    init_tracing();

    rustls::crypto::aws_lc_rs::default_provider()
        .install_default()
        .expect("Failed to install rustls crypto provider");

    application().with_assets(Assets).run(|cx| {
        gpui_kit::init(cx);

        let options = WindowOptions {
            titlebar: Some(TitlebarOptions {
                title: Some("Hyperion".into()),
                ..Default::default()
            }),
            ..Default::default()
        };

        gpui_kit::open_window(options, cx, |window, cx| cx.new(|cx| Root::new(window, cx)))
            .detach_and_log_err(cx);
    })
}
