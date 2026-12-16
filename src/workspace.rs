use std::collections::HashMap;

use gpui_kit::*;

use crate::badge;
use crate::chat::Chat;
use crate::chat_view::ChatView;
use crate::emote;
use crate::irc::ServerMessage;
use crate::session::{Session, SessionEvent};

/// The logged in app: the joined channels and the one being shown.
pub struct Workspace {
    session: Entity<Session>,
    chats: HashMap<String, Entity<Chat>>,
    /// The login of the channel being shown, and its view.
    active: Option<(String, Entity<ChatView>)>,
    _subscriptions: Vec<Subscription>,
}

impl Workspace {
    pub fn new(session: Entity<Session>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        badge::load_global(false, cx).detach_and_log_err(cx);

        let user_id = session.read(cx).credentials().user_id.clone();
        emote::load_own(user_id, cx).detach_and_log_err(cx);

        let mut this = Self {
            _subscriptions: vec![cx.subscribe(&session, Self::on_session_event)],
            session,
            chats: HashMap::new(),
            active: None,
        };

        // TODO: remove once ui is added
        if let Ok(channels) = std::env::var("HYPERION_JOIN") {
            let logins: Vec<String> = channels
                .split(',')
                .map(|login| login.trim().to_lowercase())
                .filter(|login| !login.is_empty())
                .collect();

            for login in &logins {
                this.join(login.clone(), cx);
            }

            if let Some(first) = logins.first() {
                this.show(first, window, cx);
            }
        }

        this
    }

    /// Joins the channel if needed and shows it.
    pub fn open(&mut self, login: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.join(login.to_owned(), cx);
        self.show(login, window, cx);
    }

    /// Leaves the channel, showing another joined one if it was shown.
    pub fn leave(&mut self, login: &str, window: &mut Window, cx: &mut Context<Self>) {
        if self.chats.remove(login).is_none() {
            return;
        }

        self.session.read(cx).leave(login);

        if self
            .active
            .as_ref()
            .is_some_and(|(active, _)| active == login)
        {
            self.active = None;

            if let Some(next) = self.chats.keys().next().cloned() {
                self.show(&next, window, cx);
            }
        }

        cx.notify();
    }

    fn join(&mut self, login: String, cx: &mut Context<Self>) {
        if self.chats.contains_key(&login) {
            return;
        }

        self.session.read(cx).join(&login);

        let chat = cx.new(|cx| Chat::new(login.clone(), cx));
        self.chats.insert(login, chat);
        cx.notify();
    }

    fn show(&mut self, login: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(chat) = self.chats.get(login).cloned() else {
            return;
        };

        if self
            .active
            .as_ref()
            .is_some_and(|(active, _)| active == login)
        {
            return;
        }

        let workspace = cx.weak_entity();
        let view = cx.new(|cx| ChatView::new(chat, workspace, window, cx));

        view.focus_handle(cx).focus(window, cx);
        self.active = Some((login.to_owned(), view));
        cx.notify();
    }

    fn on_session_event(
        &mut self,
        _: Entity<Session>,
        event: &SessionEvent,
        cx: &mut Context<Self>,
    ) {
        tracing::trace!(?event, "Session event");

        let SessionEvent::Irc(message) = event else {
            return;
        };

        let channel = match &**message {
            ServerMessage::Privmsg(message) => &message.channel_login,
            ServerMessage::RoomState(state) => &state.channel_login,
            _ => return,
        };

        if let Some(chat) = self.chats.get(channel) {
            chat.update(cx, |chat, cx| chat.handle(message, cx));
        }
    }
}

impl Render for Workspace {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div()
            .size_full()
            .children(self.active.as_ref().map(|(_, view)| view.clone()))
    }
}
