use std::collections::HashSet;

use smol::channel::Sender;

use crate::irc::connection::PendingMessage;

const MAX_CHANNELS_PER_CONNECTION: usize = 90;

pub(crate) struct PoolConnection {
    pub id: usize,
    pub tx: Sender<PendingMessage>,
    pub wanted_channels: HashSet<String>,
    pub server_channels: HashSet<String>,
}

impl PoolConnection {
    pub fn new(id: usize, tx: Sender<PendingMessage>) -> PoolConnection {
        PoolConnection {
            id,
            tx,
            wanted_channels: HashSet::new(),
            server_channels: HashSet::new(),
        }
    }

    pub fn channels_limit_not_reached(&self) -> bool {
        self.wanted_channels.len() < MAX_CHANNELS_PER_CONNECTION
    }
}
