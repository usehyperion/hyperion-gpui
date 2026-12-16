mod client;
mod config;
mod connection;
mod error;
pub mod message;
mod websocket;

pub use client::IrcClient;
pub use config::ClientConfig;
use error::Error;
pub use message::{Emote, ServerMessage};

/// Parses a raw IRC line, such as one from the recent messages service.
pub fn parse_line(line: &str) -> Option<ServerMessage> {
    let message = message::IrcMessage::parse(line)
        .inspect_err(|err| tracing::warn!(%err, "Failed to parse IRC message"))
        .ok()?;

    ServerMessage::parse(message)
        .inspect_err(|err| tracing::warn!(%err, "Failed to parse IRC message"))
        .ok()
        .flatten()
}

/// Whether the app handles `message`, so the rest are dropped before they
/// reach it.
pub fn handled(message: &ServerMessage) -> bool {
    matches!(
        message,
        ServerMessage::ClearChat(_)
            | ServerMessage::ClearMsg(_)
            | ServerMessage::Join(_)
            | ServerMessage::Notice(_)
            | ServerMessage::Part(_)
            | ServerMessage::Privmsg(_)
            | ServerMessage::RoomState(_)
            | ServerMessage::UserNotice(_)
    )
}
