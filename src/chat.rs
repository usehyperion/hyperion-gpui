use std::collections::HashMap;
use std::sync::Arc;

use anyhow::{Context as _, Result, anyhow, bail};
use gpui_kit::component::message_scroller::MessageScrollerState;
use gpui_kit::*;
use jiff::Timestamp;
use jiff::tz::TimeZone;
use serde::Deserialize;
use serde_json::json;

use crate::badge::{self, Badge, Badges};
use crate::cache::Cache;
use crate::cheermote::Cheermote;
use crate::color;
use crate::emote::Emote;
use crate::gql::Gql;
use crate::http::Http;
use crate::irc::message::{Badge as IrcBadge, PrivmsgMessage};
use crate::irc::{self, ServerMessage};
use crate::message::parse::{self, Fragment, Node, Resolver};

const MAX_MESSAGES: usize = 2000;

/// How many messages past the limit are removed at once, so that a busy chat
/// isn't trimmed on every message.
const TRIM_BATCH: usize = 100;

const RECENT_MESSAGES_URL: &str = "https://recent-messages.robotty.de/api/v2/recent-messages";
const RECENT_MESSAGES_LIMIT: u32 = 250;

pub struct ChatMessage {
    pub id: String,
    /// The local time it was sent, as shown next to it.
    pub time: SharedString,
    pub author: SharedString,
    /// `None` when the author hasn't picked a color.
    pub color: Option<Hsla>,
    pub badges: Vec<IrcBadge>,
    /// From the app rather than a user, such as a command's reply.
    pub notice: bool,
    /// Sent with `/me`, which shows the whole message in the author's color.
    pub action: bool,
    pub nodes: Vec<Node>,
}

impl ChatMessage {
    fn from_privmsg(message: &PrivmsgMessage, resolver: &impl Resolver) -> Self {
        let fragments = [Fragment {
            text: &message.message_text,
            marked: false,
        }];

        Self {
            id: message.message_id.clone(),
            time: local_time(message.server_timestamp),
            author: author_name(&message.sender.name, &message.sender.login).into(),
            color: message.name_color.as_deref().and_then(color::parse_hex),
            badges: message.badges.clone(),
            notice: false,
            action: message.is_action,
            nodes: parse::parse(&fragments, &message.emotes, resolver),
        }
    }
}

impl ChatMessage {
    fn notice(text: &str, resolver: &impl Resolver) -> Self {
        let fragments = [Fragment {
            text,
            marked: false,
        }];

        Self {
            id: format!("notice-{:032x}", fastrand::u128(..)),
            time: local_time(Timestamp::now().as_millisecond() as u64),
            author: SharedString::default(),
            color: None,
            badges: Vec::new(),
            notice: true,
            action: false,
            nodes: parse::parse(&fragments, &[], resolver),
        }
    }
}

/// Shows the login too when the display name is localized, since it can't be
/// typed to mention them.
fn author_name(name: &str, login: &str) -> String {
    if name.eq_ignore_ascii_case(login) {
        name.to_owned()
    } else {
        format!("{name} ({login})")
    }
}

fn local_time(millis: u64) -> SharedString {
    let Ok(timestamp) = Timestamp::from_millisecond(millis as i64) else {
        return SharedString::default();
    };

    timestamp
        .to_zoned(TimeZone::system())
        .strftime("%H:%M")
        .to_string()
        .into()
}

/// A channel's chat messages.
pub struct Chat {
    login: String,
    /// Known once the channel's ROOMSTATE arrives.
    channel_id: Option<String>,
    messages: Vec<ChatMessage>,
    scroller: Entity<MessageScrollerState>,
    badges: Badges,
    emotes: HashMap<String, Arc<Emote>>,
    cheermotes: HashMap<String, Cheermote>,
    /// The display names of the users seen chatting, by login.
    pub chatters: HashMap<String, SharedString>,
    /// The messages sent from this app, oldest first, for the input to recall.
    pub sent: Vec<String>,
    _history: Task<()>,
}

impl Resolver for Chat {
    fn emote(&self, name: &str) -> Option<Arc<Emote>> {
        self.emotes.get(name).cloned()
    }

    fn cheermote(&self, prefix: &str) -> Option<&Cheermote> {
        self.cheermotes.get(prefix)
    }
}

impl Chat {
    pub fn new(login: String, cx: &mut Context<Self>) -> Self {
        let scroller =
            cx.new(|cx| MessageScrollerState::new(0, cx).with_alignment(ListAlignment::Bottom));

        let history = cx.spawn({
            let login = login.clone();

            async move |this, cx| {
                let http = cx.update(|cx| cx.global::<Http>().clone());

                match fetch_recent_messages(&http, &login).await {
                    Ok(messages) => {
                        this.update(cx, |this, cx| this.prepend(&messages, cx)).ok();
                    }
                    Err(err) => {
                        tracing::error!("Failed to load recent messages for {login}: {err:#}");
                    }
                }
            }
        });

        Self {
            login,
            channel_id: None,
            messages: Vec::new(),
            scroller,
            badges: Badges::default(),
            emotes: HashMap::new(),
            cheermotes: HashMap::new(),
            chatters: HashMap::new(),
            sent: Vec::new(),
            _history: history,
        }
    }

    pub fn login(&self) -> &str {
        &self.login
    }

    pub fn messages(&self) -> &[ChatMessage] {
        &self.messages
    }

    pub fn scroller(&self) -> &Entity<MessageScrollerState> {
        &self.scroller
    }

    /// The channel's emotes, from providers such as 7TV.
    pub fn emotes(&self) -> impl Iterator<Item = &Arc<Emote>> {
        self.emotes.values()
    }

    /// The channel's own badges, which take precedence over global ones.
    pub fn badges(&self) -> &Badges {
        &self.badges
    }

    pub fn handle(&mut self, message: &ServerMessage, cx: &mut Context<Self>) {
        if let ServerMessage::RoomState(state) = message
            && self.channel_id.is_none()
        {
            self.channel_id = Some(state.channel_id.clone());
            self.load_badges(false, cx).detach_and_log_err(cx);
        }

        if let ServerMessage::Privmsg(message) = message {
            self.add_chatter(message);

            let message = ChatMessage::from_privmsg(message, self);
            self.push(message, cx);
        }
    }

    fn add_chatter(&mut self, message: &PrivmsgMessage) {
        let sender = &message.sender;

        if !self.chatters.contains_key(&sender.login) {
            self.chatters
                .insert(sender.login.clone(), sender.name.clone().into());
        }
    }

    /// Shows a message from the app, such as a command's reply.
    pub fn notice(&mut self, text: &str, cx: &mut Context<Self>) {
        let message = ChatMessage::notice(text, self);
        self.push(message, cx);
    }

    fn push(&mut self, message: ChatMessage, cx: &mut Context<Self>) {
        self.messages.push(message);
        self.scroller
            .update(cx, |scroller, cx| scroller.append(1, cx));
        self.trim(cx);
        cx.notify();
    }

    /// Puts messages sent before the chat was joined above the ones received
    /// since, skipping any received in both.
    fn prepend(&mut self, recent: &[ServerMessage], cx: &mut Context<Self>) {
        let received_since = self.messages.first().map(|message| message.id.as_str());

        let earlier: Vec<ChatMessage> = recent
            .iter()
            .filter_map(|message| match message {
                ServerMessage::Privmsg(message) => Some(message),
                _ => None,
            })
            .take_while(|message| Some(message.message_id.as_str()) != received_since)
            .collect::<Vec<_>>()
            .into_iter()
            .map(|message| {
                self.add_chatter(message);
                ChatMessage::from_privmsg(message, self)
            })
            .collect();

        let count = earlier.len();

        self.messages.splice(0..0, earlier);
        self.scroller
            .update(cx, |scroller, cx| scroller.prepend(count, cx));
        self.trim(cx);
        cx.notify();
    }

    /// Sends `text` as the logged in user. It shows up in chat once IRC
    /// relays it back.
    pub fn send(&mut self, text: String, cx: &mut Context<Self>) -> Task<Result<()>> {
        let Some(channel_id) = self.channel_id.clone() else {
            return Task::ready(Err(anyhow!("Not connected to the channel yet.")));
        };

        let gql = cx.global::<Gql>().clone();

        cx.background_spawn(async move { send_message(&gql, &channel_id, &text).await })
    }

    /// Loads the channel's badges, from the cache unless `force`d.
    pub fn load_badges(&self, force: bool, cx: &mut Context<Self>) -> Task<Result<()>> {
        let Some(channel_id) = self.channel_id.clone() else {
            return Task::ready(Err(anyhow!("Not connected to the channel yet.")));
        };

        let gql = cx.global::<Gql>().clone();
        let cache = cx.global::<Cache>().clone();

        cx.spawn(async move |this, cx| {
            let key = format!("badges:{channel_id}");

            if force {
                cache.remove(key.clone()).await;
            }

            let fetch = || badge::fetch_channel(&gql, &channel_id);

            cache
                .revalidate(&key, fetch, |badges: Vec<Badge>| {
                    this.update(cx, |this, cx| {
                        this.badges = badges.into_iter().collect();
                        cx.notify();
                    })
                    .ok();
                })
                .await
                .with_context(|| format!("Failed to load the badges of {channel_id}"))
        })
    }

    fn trim(&mut self, cx: &mut Context<Self>) {
        if self.messages.len() <= MAX_MESSAGES {
            return;
        }

        let removed = self.messages.len() - MAX_MESSAGES + TRIM_BATCH;

        self.messages.drain(..removed);
        self.scroller
            .update(cx, |scroller, cx| scroller.splice(0..removed, 0, cx));
    }
}

#[derive(Deserialize)]
struct RecentMessages {
    #[serde(default)]
    messages: Vec<String>,
}

async fn fetch_recent_messages(http: &Http, login: &str) -> anyhow::Result<Vec<ServerMessage>> {
    let url = format!("{RECENT_MESSAGES_URL}/{login}?limit={RECENT_MESSAGES_LIMIT}");
    let response: RecentMessages = http.get_json(url).await?;

    tracing::info!("Fetched {} recent messages", response.messages.len());

    Ok(response
        .messages
        .iter()
        .filter_map(|line| irc::parse_line(line))
        .filter(irc::handled)
        .collect())
}

const SEND_MESSAGE: &str = "mutation SendMessage($input: SendChatMessageInput!) {
    sent: sendChatMessage(input: $input) { dropReason message { id } }
}";

async fn send_message(gql: &Gql, channel_id: &str, text: &str) -> Result<()> {
    #[derive(Deserialize)]
    #[serde(rename_all = "camelCase")]
    struct Sent {
        drop_reason: Option<String>,
    }

    #[derive(Deserialize)]
    struct Data {
        sent: Option<Sent>,
    }

    let variables = json!({
        "input": {
            "channelID": channel_id,
            "message": text,
            "nonce": format!("{:032x}", fastrand::u128(..)),
        }
    });

    let data: Data = gql
        .query(SEND_MESSAGE, variables)
        .await
        .inspect_err(|err| tracing::error!("Failed to send a message in {channel_id}: {err:#}"))
        .context("Your message could not be sent.")?;

    match data.sent.and_then(|sent| sent.drop_reason).as_deref() {
        None => Ok(()),
        Some("AUTOMOD_HELD") => {
            bail!("Your message is being held for review by the moderators and has not been sent.")
        }
        Some(reason) => bail!("Your message was not sent: {reason}"),
    }
}

#[cfg(test)]
mod tests {
    use super::author_name;

    #[test]
    fn shows_the_login_next_to_localized_names() {
        assert_eq!(author_name("アリス", "alice"), "アリス (alice)");
    }

    #[test]
    fn shows_names_that_only_differ_in_case_once() {
        assert_eq!(author_name("Alice", "alice"), "Alice");
    }
}
