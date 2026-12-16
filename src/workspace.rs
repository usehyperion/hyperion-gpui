use std::collections::HashMap;

use gpui_kit::*;

use crate::badge::{self, Badge, GlobalBadges};
use crate::cache::Cache;
use crate::chat::Chat;
use crate::chat_view::ChatView;
use crate::gql::Gql;
use crate::irc::ServerMessage;
use crate::session::{Session, SessionEvent};

/// The logged in app: the joined channels and the one being shown.
pub struct Workspace {
    session: Entity<Session>,
    chats: HashMap<String, Entity<Chat>>,
    active: Option<Entity<ChatView>>,
    _subscriptions: Vec<Subscription>,
    _global_badges: Task<()>,
}

impl Workspace {
    pub fn new(session: Entity<Session>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        let gql = cx.global::<Gql>().clone();
        let cache = cx.global::<Cache>().clone();

        let global_badges = cx.spawn(async move |_, cx| {
            let fetch = || badge::fetch_global(&gql);

            let loaded = cache.revalidate("badges:global", fetch, |badges: Vec<Badge>| {
                cx.update(|cx| cx.set_global(GlobalBadges(badges.into_iter().collect())));
            });

            if let Err(err) = loaded.await {
                tracing::error!("Failed to load the global badges: {err:#}");
            }
        });

        let mut this = Self {
            _subscriptions: vec![cx.subscribe(&session, Self::on_session_event)],
            _global_badges: global_badges,
            session,
            chats: HashMap::new(),
            active: None,
        };

        // TODO: remove once ui is added
        if let Ok(channels) = std::env::var("HYPERION_JOIN") {
            for login in channels.split(',').map(str::trim).filter(|l| !l.is_empty()) {
                this.join(login.to_lowercase(), window, cx);
            }
        }

        this
    }

    fn join(&mut self, login: String, window: &mut Window, cx: &mut Context<Self>) {
        if self.chats.contains_key(&login) {
            return;
        }

        self.session.read(cx).join(&login);

        let chat = cx.new(|cx| Chat::new(login.clone(), cx));

        if self.active.is_none() {
            let chat = chat.clone();
            let view = cx.new(|cx| ChatView::new(chat, window, cx));

            view.focus_handle(cx).focus(window, cx);
            self.active = Some(view);
        }

        self.chats.insert(login, chat);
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
        div().size_full().children(self.active.clone())
    }
}
