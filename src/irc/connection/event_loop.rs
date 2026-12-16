use std::collections::VecDeque;
use std::pin::pin;
use std::sync::Arc;
use std::time::{Duration, Instant};

use either::Either;
use futures::channel::oneshot;
use futures::{SinkExt, StreamExt};
use smol::Timer;
use smol::channel::Receiver;
use smol::future::FutureExt as _;

use super::{ConnectionIncomingMessage, IncomingSender};
use crate::irc::message::{IrcMessage, IrcParseError, ServerMessage};
use crate::irc::websocket::{self, Incoming, Outgoing};
use crate::irc::{ClientConfig, Error};
use crate::{irc, ws};

const CONNECT_TIMEOUT: Duration = Duration::from_secs(20);

const PING_EVERY: Duration = Duration::from_secs(30);
const PONG_TIMEOUT: Duration = Duration::from_secs(5);

/// How long a connection holds the client's rate limiter after connecting.
const NEW_CONNECTION_EVERY: Duration = Duration::from_secs(2);

pub(crate) type ReplySender = oneshot::Sender<Result<(), Error>>;
pub(crate) type PendingMessage = (IrcMessage, Option<ReplySender>);

/// What woke up a connected connection's loop.
enum Event {
    PongMissed,
    PingDue,
    Command(Option<PendingMessage>),
    Incoming(
        Option<Result<IrcMessage, Either<async_tungstenite::tungstenite::Error, IrcParseError>>>,
    ),
}

async fn close_with_error(
    err: Error,
    pending: VecDeque<PendingMessage>,
    connection_loop_rx: Receiver<PendingMessage>,
    incoming: &IncomingSender,
) {
    for (_msg, reply) in pending {
        if let Some(reply) = reply {
            reply.send(Err(err.clone())).ok();
        }
    }

    incoming.send(ConnectionIncomingMessage::StateClosed);

    // Keep accepting commands until all senders are dropped so callers that
    // race a transport error with `send(...).unwrap()` don't panic. Reply with
    // the close error when a reply channel was provided; otherwise drop.
    while let Ok((_, reply)) = connection_loop_rx.recv().await {
        if let Some(reply) = reply {
            reply.send(Err(err.clone())).ok();
        }
    }
}

async fn establish_transport(config: Arc<ClientConfig>) -> Result<(Incoming, Outgoing), Error> {
    let mut backoff = Arc::clone(&config.connection_rate_limiter).lock_arc().await;

    let transport = async {
        websocket::connect()
            .await
            .map_err(|err| Error::Connect(Arc::new(err)))
    }
    .or(async {
        Timer::after(CONNECT_TIMEOUT).await;
        Err(Error::ConnectTimeout)
    })
    .await;

    let hold = match &transport {
        Ok(_) => {
            backoff.reset();
            NEW_CONNECTION_EVERY
        }
        Err(err) => {
            let retry_in = backoff.next_delay().max(NEW_CONNECTION_EVERY);
            tracing::error!(%err, ?retry_in, "Failed to connect to IRC");

            retry_in
        }
    };

    smol::spawn(async move {
        Timer::after(hold).await;
        drop(backoff);
    })
    .detach();

    transport
}

pub(crate) async fn run(
    config: Arc<ClientConfig>,
    incoming: IncomingSender,
    connection_loop_rx: Receiver<PendingMessage>,
) {
    // Connect while buffering any commands from callers
    let mut pending: VecDeque<PendingMessage> = VecDeque::new();

    let mut init = pin!(establish_transport(Arc::clone(&config)));

    let init_result = loop {
        let next = async { Either::Left(init.as_mut().await) }
            .or(async { Either::Right(connection_loop_rx.recv().await) })
            .await;

        match next {
            Either::Left(result) => break result,
            Either::Right(Ok(message)) => pending.push_back(message),
            // Parent dropped before connect finished. Bail without emitting a
            // state-closed (no consumer cares).
            Either::Right(Err(_)) => return,
        }
    };

    let (mut transport_incoming, mut transport_outgoing) = match init_result {
        Ok(transport) => transport,
        Err(err) => {
            close_with_error(err, pending, connection_loop_rx, &incoming).await;
            return;
        }
    };

    macro_rules! send_or_close {
        ($msg:expr, $reply:expr) => {{
            let res = transport_outgoing.send($msg).await.map_err(Arc::new);
            let reply: Option<ReplySender> = $reply;

            match res {
                Ok(()) => {
                    if let Some(reply) = reply {
                        reply.send(Ok(())).ok();
                    }

                    Ok(())
                }
                Err(err) => {
                    let outgoing_err = Error::Outgoing(Arc::clone(&err));

                    if let Some(reply) = reply {
                        reply.send(Err(outgoing_err.clone())).ok();
                    }

                    Err(outgoing_err)
                }
            }
        }};
    }

    let handshake = [
        irc!["CAP", "REQ", "twitch.tv/tags twitch.tv/commands"],
        irc!["PASS", format!("oauth:{}", config.token)],
        irc!["NICK", config.login.as_str()],
    ];

    for msg in handshake {
        if let Err(err) = send_or_close!(msg, None) {
            close_with_error(err, pending, connection_loop_rx, &incoming).await;
            return;
        }
    }

    while let Some((msg, reply)) = pending.pop_front() {
        if let Err(err) = send_or_close!(msg, reply) {
            close_with_error(err, pending, connection_loop_rx, &incoming).await;
            return;
        }
    }

    let mut next_ping = Instant::now() + PING_EVERY;
    let mut pong_deadline = None;

    let close_reason: Error = loop {
        // Checked in this order, so a missed pong wins over anything else
        let event = async {
            ws::deadline_elapsed(pong_deadline).await;
            Event::PongMissed
        }
        .or(async {
            Timer::at(next_ping).await;
            Event::PingDue
        })
        .or(async { Event::Command(connection_loop_rx.recv().await.ok()) })
        .or(async { Event::Incoming(transport_incoming.next().await) })
        .await;

        match event {
            Event::PongMissed => break Error::PingTimeout,
            Event::PingDue => {
                next_ping = Instant::now() + PING_EVERY;
                pong_deadline = Some(Instant::now() + PONG_TIMEOUT);

                if let Err(err) = send_or_close!(irc!["PING", "tmi.twitch.tv"], None) {
                    break err;
                }
            }
            Event::Command(Some((msg, reply))) => {
                if let Err(err) = send_or_close!(msg, reply) {
                    break err;
                }
            }
            // Parent dropped; quit cleanly without emitting a state-closed
            // (consumer is gone)
            Event::Command(None) => return,
            Event::Incoming(None) => break Error::RemoteUnexpectedlyClosedConnection,
            Event::Incoming(Some(Err(e))) => {
                break match e {
                    Either::Left(e) => Error::Incoming(Arc::new(e)),
                    Either::Right(e) => Error::IrcParse(e),
                };
            }
            Event::Incoming(Some(Ok(irc_message))) => {
                tracing::trace!(
                    tags = ?irc_message.tags,
                    "Received {} message",
                    irc_message.command
                );

                match ServerMessage::parse(irc_message) {
                    Ok(None) => {}
                    Ok(Some(server_message)) => {
                        match &server_message {
                            ServerMessage::Ping => {
                                if let Err(err) =
                                    send_or_close!(irc!["PONG", "tmi.twitch.tv"], None)
                                {
                                    break err;
                                }
                            }
                            ServerMessage::Pong => pong_deadline = None,
                            _ => {}
                        }

                        let should_close = matches!(server_message, ServerMessage::Reconnect);

                        incoming.send(ConnectionIncomingMessage::IncomingMessage(Box::new(
                            server_message,
                        )));

                        if should_close {
                            break Error::ReconnectCmd;
                        }
                    }
                    Err(err) => {
                        tracing::warn!(%err, "Failed to parse IRC message");
                    }
                }
            }
        }
    };

    close_with_error(close_reason, VecDeque::new(), connection_loop_rx, &incoming).await;
}
