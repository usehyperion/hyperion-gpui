mod sidebar;

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use gpui_kit::base::{Dialog, DialogPopup};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use crate::badge;
use crate::cache::Cache;
use crate::channel::{self, Channel};
use crate::chat::Chat;
use crate::chat_view::ChatView;
use crate::emote;
use crate::gql::Gql;
use crate::irc::ServerMessage;
use crate::join_dialog::{JoinDialog, JoinEvent};
use crate::session::{Session, SessionEvent};
use crate::theme::Theme;

/// How often whether the listed channels are live is checked.
const REFRESH_INTERVAL: Duration = Duration::from_mins(5);

const CONTEXT: &str = "Workspace";

actions!(workspace, [ToggleSidebar, SearchChannels]);

pub fn init(cx: &mut App) {
    let macos = cfg!(target_os = "macos");

    cx.bind_keys([
        KeyBinding::new(
            if macos { "cmd-b" } else { "ctrl-b" },
            ToggleSidebar,
            Some(CONTEXT),
        ),
        KeyBinding::new(
            if macos { "cmd-k" } else { "ctrl-k" },
            SearchChannels,
            Some(CONTEXT),
        ),
    ]);
}

/// The logged in app: the joined channels and the one being shown.
pub struct Workspace {
    session: Entity<Session>,
    /// The logged in user's login.
    login: String,
    chats: HashMap<String, Entity<Chat>>,
    /// The login of the channel being shown, and its view.
    active: Option<(String, Entity<ChatView>)>,
    /// What's known about the listed channels, by login.
    channels: HashMap<String, Channel>,
    /// The logins of the channels the user follows.
    followed: HashSet<String>,
    show_sidebar: bool,
    join_dialog: Option<(Entity<JoinDialog>, Subscription)>,
    focus: FocusHandle,
    /// The dialog element is rebuilt on each render, so its focus is kept here.
    dialog_focus: FocusHandle,
    _refresh: Task<()>,
    _subscriptions: Vec<Subscription>,
}

impl Workspace {
    pub fn new(session: Entity<Session>, window: &mut Window, cx: &mut Context<Self>) -> Self {
        badge::load_global(false, cx).detach_and_log_err(cx);

        let credentials = session.read(cx).credentials().clone();
        emote::load_own(credentials.user_id.clone(), cx).detach_and_log_err(cx);

        let focus = cx.focus_handle();
        focus.focus(window, cx);

        let gql = cx.global::<Gql>().clone();
        let cache = cx.global::<Cache>().clone();
        let user_id = credentials.user_id;

        Self {
            _refresh: cx.spawn(async move |this, cx| {
                keep_channels_fresh(this, gql, cache, user_id, cx).await;
            }),
            _subscriptions: vec![cx.subscribe(&session, Self::on_session_event)],
            session,
            login: credentials.login,
            chats: HashMap::new(),
            active: None,
            channels: HashMap::new(),
            followed: HashSet::new(),
            show_sidebar: true,
            join_dialog: None,
            focus,
            dialog_focus: cx.focus_handle(),
        }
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

        if !self.channels.contains_key(&login) {
            let gql = cx.global::<Gql>().clone();
            let logins = vec![login.clone()];

            cx.spawn(async move |this, cx| {
                let channels = channel::fetch(&gql, &logins).await?;
                this.update(cx, |this, cx| this.add_channels(channels, cx))
            })
            .detach_and_log_err(cx);
        }

        let chat = cx.new(|cx| Chat::new(login.clone(), cx));
        self.chats.insert(login, chat);
        cx.notify();
    }

    /// The logins of the channels the sidebar lists.
    fn listed_logins(&self) -> Vec<String> {
        let mut logins: HashSet<&String> = self.followed.iter().chain(self.chats.keys()).collect();
        logins.insert(&self.login);
        logins.into_iter().cloned().collect()
    }

    fn set_following(&mut self, channels: Vec<Channel>, cx: &mut Context<Self>) {
        self.followed = channels
            .iter()
            .map(|channel| channel.login.clone())
            .collect();
        self.add_channels(channels, cx);
    }

    fn add_channels(&mut self, channels: Vec<Channel>, cx: &mut Context<Self>) {
        for channel in channels {
            self.channels.insert(channel.login.clone(), channel);
        }

        cx.notify();
    }

    fn open_join_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.join_dialog.is_some() {
            return;
        }

        let dialog = cx.new(|cx| JoinDialog::new(window, cx));

        let subscription = cx.subscribe_in(&dialog, window, |this, _, event, window, cx| {
            this.close_join_dialog(window, cx);

            if let JoinEvent::Join(login) = event {
                this.open(login, window, cx);
            }
        });

        self.join_dialog = Some((dialog, subscription));
        cx.notify();
    }

    fn close_join_dialog(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.join_dialog = None;

        match &self.active {
            Some((_, view)) => view.focus_handle(cx).focus(window, cx),
            None => self.focus.focus(window, cx),
        }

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

/// Loads the followed channels, then keeps checking which listed channels are live.
async fn keep_channels_fresh(
    this: WeakEntity<Workspace>,
    gql: Gql,
    cache: Cache,
    user_id: String,
    cx: &mut AsyncApp,
) {
    let following = cache
        .revalidate(
            &format!("following:{user_id}"),
            || channel::fetch_following(&gql, &user_id),
            |channels: Vec<Channel>| {
                this.update(cx, |this, cx| this.set_following(channels, cx))
                    .ok();
            },
        )
        .await;

    if let Err(err) = following {
        tracing::error!("Failed to load the followed channels: {err:#}");
    }

    loop {
        let Ok(logins) = this.read_with(cx, |this, _| this.listed_logins()) else {
            return;
        };

        match channel::fetch(&gql, &logins).await {
            Ok(channels) => {
                if this
                    .update(cx, |this, cx| this.add_channels(channels, cx))
                    .is_err()
                {
                    return;
                }
            }
            Err(err) => tracing::error!("Failed to refresh the channels: {err:#}"),
        }

        cx.background_executor().timer(REFRESH_INTERVAL).await;
    }
}

impl Render for Workspace {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let theme = Theme::for_appearance(window.appearance());

        let dialog = self.join_dialog.as_ref().map(|(dialog, _)| {
            let workspace = cx.weak_entity();

            Dialog::new(cx)
                .focus_handle(self.dialog_focus.clone())
                // Anchored near the top, so the dialog doesn't move as results come and go
                .items_start()
                .pt(px(96.))
                .on_close(move |_, window, cx| {
                    workspace
                        .update(cx, |this, cx| this.close_join_dialog(window, cx))
                        .ok();
                })
                .backdrop(div().size_full().bg(black().opacity(0.5)))
                .popup(DialogPopup::new().child(dialog.clone()))
        });

        div()
            .key_context(CONTEXT)
            .track_focus(&self.focus)
            .on_action(cx.listener(|this, _: &ToggleSidebar, _, cx| {
                this.show_sidebar = !this.show_sidebar;
                cx.notify();
            }))
            .on_action(cx.listener(|this, _: &SearchChannels, window, cx| {
                this.open_join_dialog(window, cx);
            }))
            .size_full()
            .flex()
            .when(self.show_sidebar, |this| {
                this.child(self.render_sidebar(&theme, cx))
            })
            .child(div().flex_1().min_w_0().h_full().map(|this| {
                match &self.active {
                    Some((_, view)) => this.child(view.clone()),
                    None => this
                        .flex()
                        .items_center()
                        .justify_center()
                        .text_sm()
                        .text_color(theme.fg_muted)
                        .child("Open a channel from the sidebar, or search for one."),
                }
            }))
            .children(dialog)
    }
}
