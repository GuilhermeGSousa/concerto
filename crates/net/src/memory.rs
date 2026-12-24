use std::{
    collections::HashMap,
    sync::{Arc, Mutex, MutexGuard},
    time::Duration,
};

use crate::transport::{Channel, PeerId, Transport, TransportEvent};

/// How an in-memory connection mistreats its unreliable messages, to test a session against a
/// poor network. Reliable messages are never touched.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Faults {
    /// Seeds the choice of which messages suffer, so a run can be repeated.
    pub seed: u64,
    /// Loses one unreliable message in this many; 0 loses none.
    pub lose_one_in: u32,
    /// Holds one unreliable message in this many back until the next flush, so it arrives after
    /// newer ones; 0 holds none.
    pub delay_one_in: u32,
}

struct Delayed {
    to: PeerId,
    event: TransportEvent,
}

#[derive(Default)]
struct Hub {
    closed: bool,
    joiners: u64,
    host: Vec<TransportEvent>,
    joiner: HashMap<PeerId, Vec<TransportEvent>>,
    faults: Faults,
    rolls: u64,
    delayed: Vec<Delayed>,
}

impl Hub {
    fn one_in(&mut self, chance: u32) -> bool {
        if chance == 0 {
            return false;
        }
        self.rolls = self
            .rolls
            .wrapping_add(self.faults.seed)
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        (self.rolls >> 33).is_multiple_of(u64::from(chance))
    }

    fn deliver(&mut self, to: PeerId, event: TransportEvent) {
        if to == PeerId::HOST {
            if !self.closed {
                self.host.push(event);
            }
        } else if let Some(inbox) = self.joiner.get_mut(&to) {
            inbox.push(event);
        }
    }

    fn carry(&mut self, to: PeerId, channel: Channel, event: TransportEvent) {
        let late = std::mem::take(&mut self.delayed);
        let unreliable = channel == Channel::Unreliable;
        let lost = unreliable && self.one_in(self.faults.lose_one_in);
        if !lost && unreliable && self.one_in(self.faults.delay_one_in) {
            self.delayed.push(Delayed { to, event });
        } else if !lost {
            self.deliver(to, event);
        }
        for Delayed { to, event } in late {
            self.deliver(to, event);
        }
    }
}

/// A host's transport and the address its joiners connect to, from [`MemoryTransport::listen`].
pub struct MemoryListener {
    /// The host's end.
    pub transport: MemoryTransport,
    /// Where joiners connect.
    pub address: MemoryAddress,
}

/// Where an in-memory host listens.
#[derive(Clone)]
pub struct MemoryAddress {
    hub: Arc<Mutex<Hub>>,
}

impl MemoryAddress {
    /// Makes every connection to this host mistreat its unreliable messages as `faults` says,
    /// in both directions, from now on.
    pub fn set_faults(&self, faults: Faults) {
        lock(&self.hub).faults = faults;
    }

    /// Opens a connection to the host and returns the joiner's end of it.
    ///
    /// The joiner sees [`TransportEvent::Connected`] at its next poll, or
    /// [`TransportEvent::Disconnected`] when the host is gone.
    pub fn connect(&self) -> MemoryTransport {
        let mut hub = lock(&self.hub);
        hub.joiners += 1;
        let peer = PeerId(hub.joiners);
        let greeting = if hub.closed {
            TransportEvent::Disconnected {
                peer: PeerId::HOST,
                reason: "the host is gone".into(),
            }
        } else {
            hub.host.push(TransportEvent::Connected(peer));
            TransportEvent::Connected(PeerId::HOST)
        };
        hub.joiner.insert(peer, vec![greeting]);
        MemoryTransport {
            hub: self.hub.clone(),
            end: End::Joiner(peer),
            queued: Vec::new(),
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum End {
    Host,
    Joiner(PeerId),
    Closed,
}

struct Queued {
    peer: PeerId,
    channel: Channel,
    bytes: Vec<u8>,
}

/// One end of an in-memory connection.
pub struct MemoryTransport {
    hub: Arc<Mutex<Hub>>,
    end: End,
    queued: Vec<Queued>,
}

impl MemoryTransport {
    /// Starts an in-memory host.
    pub fn listen() -> MemoryListener {
        let hub = Arc::new(Mutex::new(Hub::default()));
        MemoryListener {
            transport: MemoryTransport {
                hub: hub.clone(),
                end: End::Host,
                queued: Vec::new(),
            },
            address: MemoryAddress { hub },
        }
    }
}

fn lock(hub: &Mutex<Hub>) -> MutexGuard<'_, Hub> {
    hub.lock().unwrap_or_else(|poisoned| poisoned.into_inner())
}

impl Transport for MemoryTransport {
    fn poll(&mut self, _elapsed: Duration) -> Vec<TransportEvent> {
        let mut hub = lock(&self.hub);
        match self.end {
            End::Host => std::mem::take(&mut hub.host),
            End::Joiner(peer) => hub
                .joiner
                .get_mut(&peer)
                .map(std::mem::take)
                .unwrap_or_default(),
            End::Closed => Vec::new(),
        }
    }

    fn send(&mut self, peer: PeerId, channel: Channel, bytes: Vec<u8>) {
        self.queued.push(Queued {
            peer,
            channel,
            bytes,
        });
    }

    fn flush(&mut self) {
        let mut hub = lock(&self.hub);
        for Queued {
            peer,
            channel,
            bytes,
        } in self.queued.drain(..)
        {
            let (to, from) = match self.end {
                End::Host => (peer, PeerId::HOST),
                End::Joiner(me) if hub.joiner.contains_key(&me) => (PeerId::HOST, me),
                End::Joiner(_) | End::Closed => continue,
            };
            hub.carry(
                to,
                channel,
                TransportEvent::Received {
                    peer: from,
                    channel,
                    bytes,
                },
            );
        }
    }

    fn disconnect(&mut self, peer: PeerId, reason: &str) {
        self.flush();
        if self.end != End::Host {
            return;
        }
        let mut hub = lock(&self.hub);
        if let Some(mut inbox) = hub.joiner.remove(&peer) {
            inbox.push(TransportEvent::Disconnected {
                peer: PeerId::HOST,
                reason: reason.into(),
            });
            hub.joiner.insert(peer, inbox);
            hub.host.push(TransportEvent::Disconnected {
                peer,
                reason: reason.into(),
            });
        }
    }

    fn close(&mut self) {
        self.flush();
        let mut hub = lock(&self.hub);
        match self.end {
            End::Host => {
                hub.closed = true;
                for inbox in hub.joiner.values_mut() {
                    inbox.push(TransportEvent::Disconnected {
                        peer: PeerId::HOST,
                        reason: "the host left".into(),
                    });
                }
            }
            End::Joiner(me) => {
                if hub.joiner.remove(&me).is_some() && !hub.closed {
                    hub.host.push(TransportEvent::Disconnected {
                        peer: me,
                        reason: "the joiner left".into(),
                    });
                }
            }
            End::Closed => {}
        }
        self.end = End::Closed;
    }

    fn unreliable_limit(&self) -> usize {
        1200
    }
}

impl Drop for MemoryTransport {
    fn drop(&mut self) {
        self.close();
    }
}
