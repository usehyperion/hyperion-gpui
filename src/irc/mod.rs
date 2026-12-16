mod client;
mod config;
mod connection;
mod error;
mod message;
mod websocket;

pub use client::IrcClient;
pub use config::ClientConfig;
use error::Error;
pub use message::{Emote, ServerMessage};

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
