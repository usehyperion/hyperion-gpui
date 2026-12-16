mod event_loop;

use std::sync::Arc;

pub(super) use event_loop::{PendingMessage, ReplySender};
use smol::channel::{self, Sender};

use super::config::ClientConfig;
use super::message::ServerMessage;

#[derive(Debug)]
pub enum ConnectionIncomingMessage {
    IncomingMessage(Box<ServerMessage>),
    StateClosed,
}

/// Where a connection reports what it receives. Connections share one channel,
/// so each message carries the id of the connection it came from.
#[derive(Clone)]
pub struct IncomingSender {
    pub id: usize,
    pub tx: Sender<(usize, ConnectionIncomingMessage)>,
}

impl IncomingSender {
    fn send(&self, message: ConnectionIncomingMessage) {
        // Only fails once the client has stopped and nothing listens anymore
        self.tx.try_send((self.id, message)).ok();
    }
}

/// Opens a single IRC connection, returning the sender for messages to send
/// out on it.
pub fn spawn(config: Arc<ClientConfig>, incoming: IncomingSender) -> Sender<PendingMessage> {
    let (connection_loop_tx, connection_loop_rx) = channel::unbounded();

    smol::spawn(event_loop::run(config, incoming, connection_loop_rx)).detach();

    connection_loop_tx
}
