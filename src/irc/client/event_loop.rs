use std::collections::VecDeque;
use std::sync::Arc;

use either::Either;
use smol::channel::{self, Receiver, Sender};
use smol::future::FutureExt as _;

use super::pool_connection::PoolConnection;
use crate::irc;
use crate::irc::ClientConfig;
use crate::irc::connection::{self, ConnectionIncomingMessage, IncomingSender, ReplySender};
use crate::irc::message::{JoinMessage, PartMessage, ServerMessage};

#[derive(Debug)]
pub(crate) enum ClientLoopCommand {
    Join {
        channel_login: String,
    },
    Part {
        channel_login: String,
    },
    Privmsg {
        channel_login: String,
        message: String,
        return_sender: ReplySender,
    },
}

pub(crate) struct ClientLoopWorker {
    config: Arc<ClientConfig>,
    next_connection_id: usize,
    client_loop_rx: Receiver<ClientLoopCommand>,
    connections: VecDeque<PoolConnection>,
    connection_incoming_tx: Sender<(usize, ConnectionIncomingMessage)>,
    connection_incoming_rx: Receiver<(usize, ConnectionIncomingMessage)>,
    client_incoming_messages_tx: Sender<ServerMessage>,
}

impl ClientLoopWorker {
    pub fn spawn(
        config: Arc<ClientConfig>,
        client_loop_rx: Receiver<ClientLoopCommand>,
        client_incoming_messages_tx: Sender<ServerMessage>,
    ) {
        let (connection_incoming_tx, connection_incoming_rx) = channel::unbounded();

        let worker = ClientLoopWorker {
            config,
            next_connection_id: 0,
            client_loop_rx,
            connections: VecDeque::new(),
            connection_incoming_tx,
            connection_incoming_rx,
            client_incoming_messages_tx,
        };

        smol::spawn(worker.run()).detach();
    }

    async fn run(mut self) {
        let first_connection = self.make_new_connection();
        self.connections.push_back(first_connection);

        loop {
            let next = async { Either::Left(self.client_loop_rx.recv().await) }
                .or(async { Either::Right(self.connection_incoming_rx.recv().await) })
                .await;

            match next {
                Either::Left(Ok(command)) => self.process_command(command),
                Either::Right(Ok((source_connection_id, message))) => {
                    self.on_incoming_message(source_connection_id, message);
                }
                Either::Left(Err(_)) | Either::Right(Err(_)) => break,
            }
        }
    }

    fn process_command(&mut self, command: ClientLoopCommand) {
        match command {
            ClientLoopCommand::Join { channel_login } => self.join(channel_login),
            ClientLoopCommand::Part { channel_login } => self.part(channel_login),
            ClientLoopCommand::Privmsg {
                channel_login,
                message,
                return_sender,
            } => self.privmsg(channel_login, message, return_sender),
        }
    }

    #[must_use]
    fn make_new_connection(&mut self) -> PoolConnection {
        let connection_id = self.next_connection_id;
        self.next_connection_id = self.next_connection_id.wrapping_add(1);

        let incoming = IncomingSender {
            id: connection_id,
            tx: self.connection_incoming_tx.clone(),
        };

        let tx = connection::spawn(Arc::clone(&self.config), incoming);

        PoolConnection::new(connection_id, tx)
    }

    fn join(&mut self, channel_login: String) {
        let channel_already_confirmed_joined = self.connections.iter().any(|c| {
            c.wanted_channels.contains(&channel_login) && c.server_channels.contains(&channel_login)
        });

        if channel_already_confirmed_joined {
            return;
        }

        let mut pool_connection = self
            .connections
            .iter()
            .position(|c| c.wanted_channels.contains(&channel_login))
            .or_else(|| {
                self.connections
                    .iter()
                    .position(|c| c.channels_limit_not_reached())
            })
            .map(|pos| self.connections.remove(pos).unwrap())
            .unwrap_or_else(|| self.make_new_connection());

        pool_connection
            .tx
            .try_send((irc!["JOIN", format!("#{}", channel_login)], None))
            .unwrap();

        pool_connection.wanted_channels.insert(channel_login);

        self.connections.push_back(pool_connection);
    }

    fn part(&mut self, channel_login: String) {
        if self
            .connections
            .iter()
            .all(|c| !c.wanted_channels.contains(&channel_login))
        {
            return;
        }

        let mut pool_connection = self
            .connections
            .iter()
            .position(|c| c.wanted_channels.contains(&channel_login))
            .and_then(|pos| self.connections.remove(pos))
            .unwrap();

        pool_connection
            .tx
            .try_send((irc!["PART", format!("#{}", channel_login)], None))
            .unwrap();

        pool_connection.wanted_channels.remove(&channel_login);

        self.connections.push_back(pool_connection);
    }

    fn privmsg(&mut self, channel_login: String, message: String, return_sender: ReplySender) {
        // Prefer the connection that joined the channel so the server has room
        // state for it, otherwise fall back to any open connection.
        let pool_connection = self
            .connections
            .iter()
            .position(|c| c.wanted_channels.contains(&channel_login))
            .or_else(|| (!self.connections.is_empty()).then_some(0))
            .map(|pos| self.connections.remove(pos).unwrap())
            .unwrap_or_else(|| self.make_new_connection());

        pool_connection
            .tx
            .try_send((
                irc!["PRIVMSG", format!("#{}", channel_login), message],
                Some(return_sender),
            ))
            .unwrap();

        self.connections.push_back(pool_connection);
    }

    fn on_incoming_message(
        &mut self,
        source_connection_id: usize,
        message: ConnectionIncomingMessage,
    ) {
        match message {
            ConnectionIncomingMessage::IncomingMessage(message) => {
                match &*message {
                    ServerMessage::Join(JoinMessage { channel_login, .. }) => {
                        let conn = self
                            .connections
                            .iter_mut()
                            .find(|c| c.id == source_connection_id)
                            .unwrap();

                        conn.server_channels.insert(channel_login.clone());
                    }
                    ServerMessage::Part(PartMessage { channel_login, .. }) => {
                        let conn = self
                            .connections
                            .iter_mut()
                            .find(|c| c.id == source_connection_id)
                            .unwrap();

                        conn.server_channels.remove(channel_login);
                    }
                    _ => {}
                }

                self.client_incoming_messages_tx.try_send(*message).ok();
            }
            ConnectionIncomingMessage::StateClosed => {
                let mut pool_connection = self
                    .connections
                    .iter()
                    .position(|c| c.id == source_connection_id)
                    .and_then(|pos| self.connections.remove(pos))
                    .unwrap();

                for channel in pool_connection.wanted_channels.drain() {
                    self.join(channel);
                }

                if self.connections.is_empty() {
                    let new_connection = self.make_new_connection();
                    self.connections.push_back(new_connection);
                }
            }
        }
    }
}
