use std::time::Duration;

/// One end of a connection, as its transport names it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct PeerId(pub u64);

impl PeerId {
    /// The host, as every joiner's transport names it.
    pub const HOST: Self = Self(0);
}

/// How a message is delivered.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Channel {
    /// Every message arrives, in the order it was sent.
    Reliable,
    /// A message may be lost, repeated or arrive out of order, and is never resent.
    Unreliable,
}

/// Something a [`Transport`] noticed since it was last polled.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TransportEvent {
    /// A connection to `PeerId` is open: a joiner reached the host, or the host accepted this
    /// joiner.
    Connected(PeerId),
    /// The connection to `peer` is gone.
    Disconnected {
        /// The other end.
        peer: PeerId,
        /// Why, in words a player can read.
        reason: String,
    },
    /// `peer` sent `bytes` on `channel`.
    Received {
        /// The sender.
        peer: PeerId,
        /// The channel the message came on.
        channel: Channel,
        /// The message, whole.
        bytes: Vec<u8>,
    },
}

/// Carries a session's messages between machines.
///
/// A session owns one transport. The host's talks to every joiner, each named by the
/// [`PeerId`] the transport gave it; a joiner's talks to [`PeerId::HOST`] alone. The session
/// polls it once a frame and flushes it after each batch of sends, so an implementation needs
/// no thread and no async runtime.
pub trait Transport: Send + Sync + 'static {
    /// Advances the transport by `elapsed` and returns what happened since the last poll, in
    /// order.
    fn poll(&mut self, elapsed: Duration) -> Vec<TransportEvent>;

    /// Queues `bytes` for `peer` on `channel`; nothing leaves before [`flush`](Self::flush).
    fn send(&mut self, peer: PeerId, channel: Channel, bytes: Vec<u8>);

    /// Sends everything queued.
    fn flush(&mut self);

    /// Closes the connection to `peer`, which sees a [`TransportEvent::Disconnected`] with
    /// `reason`.
    fn disconnect(&mut self, peer: PeerId, reason: &str);

    /// Closes every connection and stops accepting new ones.
    fn close(&mut self);

    /// The largest unreliable message, in bytes, that travels in one piece.
    fn unreliable_limit(&self) -> usize;
}
