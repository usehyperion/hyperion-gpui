use std::f32::consts::SQRT_2;

use gpui_kit::*;

use crate::auth::{self, Credentials};
use crate::theme::Theme;
use crate::ui::button::{Button, ButtonSize};

const LOGO_COLOR: u32 = 0xff6900;

const SIGN_IN_ERROR: &str = "Could not complete sign in. Please try again.";

pub struct LoggedIn(pub Credentials);

pub struct LoginView {
    error: Option<SharedString>,
    login: Option<Task<()>>,
    _appearance: Subscription,
}

impl EventEmitter<LoggedIn> for LoginView {}

impl LoginView {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        Self {
            error: None,
            login: None,
            _appearance: cx.observe_window_appearance(window, |_, _, cx| cx.notify()),
        }
    }

    fn log_in(&mut self, _: &ClickEvent, window: &mut Window, cx: &mut Context<Self>) {
        if self.login.is_some() {
            auth::focus_login_window(cx);
            return;
        }

        self.error = None;

        let host = window.window_handle();

        self.login = Some(cx.spawn(async move |this, cx| {
            let result = auth::log_in(host, cx).await;

            if let Err(err) = &result {
                tracing::error!("Failed to log in: {err:#}");
            }

            this.update(cx, |this, cx| {
                this.login = None;

                match result {
                    Ok(Some(credentials)) => cx.emit(LoggedIn(credentials)),
                    Ok(None) => {}
                    Err(_) => this.error = Some(SIGN_IN_ERROR.into()),
                }

                cx.notify();
            })
            .ok();
        }));

        cx.notify();
    }
}

impl Render for LoginView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::for_appearance(window.appearance());

        let log_in = Button::new("log-in")
            .size(ButtonSize::Lg)
            .icon("icons/twitch.svg")
            .label("Log in with Twitch")
            .on_click(cx.listener(Self::log_in));

        div()
            .relative()
            .flex()
            .size_full()
            .px_10()
            .bg(theme.surface)
            .text_color(theme.fg)
            .text_size(px(14.))
            .line_height(px(20.))
            .child(rails(theme.line))
            .child(
                div()
                    .flex()
                    .flex_1()
                    .items_center()
                    .justify_center()
                    .overflow_hidden()
                    .border_x_1()
                    .border_color(theme.line)
                    .bg(theme.surface)
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .items_center()
                            .gap_8()
                            .px_6()
                            .text_center()
                            .child(svg().path("logo.svg").size_16().text_color(rgb(LOGO_COLOR)))
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .items_center()
                                    .gap_2()
                                    .child(
                                        div()
                                            .text_size(px(36.))
                                            .line_height(px(40.))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child("Hyperion"),
                                    )
                                    .child(
                                        div().max_w(px(384.)).text_color(theme.fg_muted).child(
                                            "Connect your Twitch account to start chatting.",
                                        ),
                                    ),
                            )
                            .child(log_in)
                            .children(
                                self.error
                                    .clone()
                                    .map(|error| div().text_color(theme.danger).child(error)),
                            ),
                    ),
            )
    }
}

fn rails(color: Hsla) -> impl IntoElement {
    canvas(
        |_, _, _| {},
        move |bounds, _, window, _| {
            let step = px(8. * SQRT_2);
            let height = bounds.size.height;

            let mut path = PathBuilder::stroke(px(1.));
            let mut x = bounds.left() - height;

            while x < bounds.right() {
                path.move_to(point(x, bounds.bottom()));
                path.line_to(point(x + height, bounds.top()));
                x += step;
            }

            match path.build() {
                Ok(path) => window.paint_path(path, color),
                Err(err) => tracing::error!(%err, "Failed to build the rails path"),
            }
        },
    )
    .absolute()
    .size_full()
}
