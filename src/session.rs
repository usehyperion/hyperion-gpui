use std::sync::Arc;

use gpui_kit::*;
use smol::future::FutureExt as _;

use crate::auth::Credentials;
use crate::irc::{self, ClientConfig, IrcClient, ServerMessage};
use crate::pubsub::{PubSubClient, PubSubMessage};

#[derive(Debug)]
pub enum SessionEvent {
    Irc(Box<ServerMessage>),
    PubSub(PubSubMessage),
}

/// The logged in user's connections to Twitch chat.
pub struct Session {
    credentials: Credentials,
    irc: IrcClient,
    pubsub: Arc<PubSubClient>,
    _pubsub_run: smol::Task<()>,
    _forward: Task<()>,
}

impl EventEmitter<SessionEvent> for Session {}

impl Session {
    pub fn new(credentials: Credentials, cx: &mut Context<Self>) -> Self {
        let config = ClientConfig::new(credentials.login.clone(), credentials.access_token.clone());

        let (irc_events, irc) = IrcClient::new(config);
        let (pubsub, pubsub_events, pubsub_run) = PubSubClient::start(&credentials);

        let forward = cx.spawn(async move |this, cx| {
            loop {
                let event = async {
                    irc_events
                        .recv()
                        .await
                        .map(|m| SessionEvent::Irc(Box::new(m)))
                }
                .or(async { pubsub_events.recv().await.map(SessionEvent::PubSub) })
                .await;

                let Ok(event) = event else { break };

                if let SessionEvent::Irc(message) = &event
                    && !irc::handled(message)
                {
                    continue;
                }

                let updated = this.update(cx, |this, cx| {
                    this.on_event(&event);
                    cx.emit(event);
                });

                if updated.is_err() {
                    break;
                }
            }
        });

        Self {
            credentials,
            irc,
            pubsub,
            _pubsub_run: pubsub_run,
            _forward: forward,
        }
    }

    pub fn credentials(&self) -> &Credentials {
        &self.credentials
    }

    pub fn join(&self, login: &str) {
        tracing::info!("Joining {login}");
        self.irc.join(login.to_owned());
    }

    pub fn leave(&self, login: &str) {
        tracing::info!("Leaving {login}");
        self.pubsub.unlisten(login);
        self.irc.part(login.to_owned());
    }

    fn on_event(&self, event: &SessionEvent) {
        // ROOMSTATE carries the channel id the PubSub topics need. Moderator
        // topics need the user's role in the channel, which nothing tracks yet.
        if let SessionEvent::Irc(message) = event
            && let ServerMessage::RoomState(state) = &**message
        {
            self.pubsub
                .listen(&state.channel_login, &state.channel_id, false);
        }
    }
}
