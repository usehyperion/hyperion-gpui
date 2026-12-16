use gpui_kit::*;

use crate::auth;
use crate::login::{LoggedIn, LoginView};
use crate::session::Session;
use crate::theme::Theme;
use crate::workspace::Workspace;

enum State {
    Restoring,
    LoggedOut(Entity<LoginView>),
    LoggedIn(Entity<Workspace>),
}

/// The main window's view, which shows the login until there is a session.
pub struct Root {
    state: State,
    _restore: Task<()>,
    _subscriptions: Vec<Subscription>,
}

impl Root {
    pub fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        let restore = cx.spawn_in(window, async move |this, cx| {
            let credentials = cx
                .background_spawn(async { auth::restore() })
                .await
                .unwrap_or_else(|err| {
                    tracing::error!("Failed to restore the login: {err:#}");
                    None
                });

            this.update_in(cx, |this, window, cx| match credentials {
                Some(credentials) => this.start_session(credentials, window, cx),
                None => this.show_login(window, cx),
            })
            .ok();
        });

        Self {
            state: State::Restoring,
            _restore: restore,
            _subscriptions: vec![cx.observe_window_appearance(window, |_, _, cx| cx.notify())],
        }
    }

    fn show_login(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let login = cx.new(|cx| LoginView::new(window, cx));

        self._subscriptions.push(cx.subscribe_in(
            &login,
            window,
            |this, _, LoggedIn(credentials), window, cx| {
                this.start_session(credentials.clone(), window, cx);
            },
        ));

        self.state = State::LoggedOut(login);
        cx.notify();
    }

    fn start_session(
        &mut self,
        credentials: auth::Credentials,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let session = cx.new(|cx| Session::new(credentials, cx));
        let workspace = cx.new(|cx| Workspace::new(session, window, cx));

        self.state = State::LoggedIn(workspace);
        cx.notify();
    }
}

impl Render for Root {
    fn render(&mut self, window: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::for_appearance(window.appearance());
        let base = div().size_full().bg(theme.surface).text_color(theme.fg);

        match &self.state {
            State::Restoring => base,
            State::LoggedOut(login) => base.child(login.clone()),
            State::LoggedIn(workspace) => base.child(workspace.clone()),
        }
    }
}
