//! A `concerto-net` transport over UDP, through `renet` and its netcode transport.
//!
//! Add [`RenetPlugin`] beside `NetPlugin`, then trigger [`HostSession`] on the machine that
//! hosts and [`JoinSession`] with its address on the others. Connections are neither encrypted
//! nor authenticated: anyone who can reach the host's port and runs the same build can join.

use std::{
    net::{Ipv4Addr, SocketAddr, UdpSocket},
    time::{Duration, SystemTime},
};

use concerto_app::{App, plugins::Plugin};
use concerto_ecs::{
    ResMut,
    events::{Event, event_writer::EventWriter},
    signal::{On, Signal},
};
use concerto_net::{
    session::{Session, SessionEnd, SessionEnded},
    transport::{Channel, PeerId, Transport, TransportEvent},
};
use log::warn;
use renet::{ConnectionConfig, DefaultChannel, RenetClient, RenetServer, ServerEvent};
use renet_netcode::{
    ClientAuthentication, NetcodeClientTransport, NetcodeServerTransport, ServerAuthentication,
    ServerConfig,
};

const PROTOCOL: u64 = 0x434f_4e43_4552_544f;
const SPARE_SEATS: usize = 4;
const UNRELIABLE_LIMIT: usize = 1100;
const FAREWELL: Duration = Duration::from_millis(500);

/// Starts hosting a session on UDP `port`, on every interface.
///
/// Port 0 lets the system choose one. A [`Hosting`] event reports the address bound; a socket
/// that cannot be bound writes a `SessionEnded` instead. Does nothing but warn while a session
/// is running.
#[derive(Clone, Copy, Debug)]
pub struct HostSession {
    /// The UDP port to listen on, or 0 for any free one.
    pub port: u16,
    /// How many joiners the session takes.
    pub max_joiners: usize,
}

impl Signal for HostSession {}

/// Starts joining the session hosted at `address`.
///
/// A socket that cannot be opened writes a `SessionEnded`. Does nothing but warn while a session
/// is running.
#[derive(Clone, Copy, Debug)]
pub struct JoinSession {
    /// The host's address and UDP port.
    pub address: SocketAddr,
}

impl Signal for JoinSession {}

/// A [`HostSession`] bound its socket and the session is live.
#[derive(Event, Clone, Copy, Debug)]
pub struct Hosting {
    /// The address the host listens on; its port is the one joiners need.
    pub address: SocketAddr,
}

/// Adds the listeners of [`HostSession`] and [`JoinSession`] and the [`Hosting`] event.
///
/// It needs `NetPlugin`.
pub struct RenetPlugin;

impl Plugin for RenetPlugin {
    fn build(&self, app: &mut App) {
        app.register_event::<Hosting>()
            .add_listener(host_session)
            .add_listener(join_session);
    }
}

fn now() -> Duration {
    SystemTime::now()
        .duration_since(SystemTime::UNIX_EPOCH)
        .unwrap_or_default()
}

fn channel_of(channel: Channel) -> DefaultChannel {
    match channel {
        Channel::Reliable => DefaultChannel::ReliableOrdered,
        Channel::Unreliable => DefaultChannel::Unreliable,
    }
}

struct Closing {
    client: u64,
    left: Duration,
}

struct HostTransport {
    server: RenetServer,
    netcode: NetcodeServerTransport,
    closing: Vec<Closing>,
}

impl HostTransport {
    fn bind(port: u16, max_joiners: usize) -> std::io::Result<Self> {
        let socket = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, port))?;
        let config = ServerConfig {
            current_time: now(),
            max_clients: max_joiners + SPARE_SEATS,
            protocol_id: PROTOCOL,
            public_addresses: vec![socket.local_addr()?],
            authentication: ServerAuthentication::Unsecure,
        };
        Ok(Self {
            server: RenetServer::new(ConnectionConfig::default()),
            netcode: NetcodeServerTransport::new(config, socket)?,
            closing: Vec::new(),
        })
    }

    fn address(&self) -> Option<SocketAddr> {
        self.netcode.addresses().first().copied()
    }

    fn close_due(&mut self, elapsed: Duration) {
        for closing in &mut self.closing {
            closing.left = closing.left.saturating_sub(elapsed);
        }
        let due: Vec<u64> = self
            .closing
            .extract_if(.., |closing| closing.left.is_zero())
            .map(|closing| closing.client)
            .collect();
        for client in due {
            self.server.disconnect(client);
        }
    }
}

impl Transport for HostTransport {
    fn poll(&mut self, elapsed: Duration) -> Vec<TransportEvent> {
        self.close_due(elapsed);
        self.server.update(elapsed);
        if let Err(error) = self.netcode.update(elapsed, &mut self.server) {
            warn!("The session's socket failed: {error}");
        }
        let mut events = Vec::new();
        while let Some(event) = self.server.get_event() {
            events.push(match event {
                ServerEvent::ClientConnected { client_id } => {
                    TransportEvent::Connected(PeerId(client_id))
                }
                ServerEvent::ClientDisconnected { client_id, reason } => {
                    self.closing.retain(|closing| closing.client != client_id);
                    TransportEvent::Disconnected {
                        peer: PeerId(client_id),
                        reason: reason.to_string(),
                    }
                }
            });
        }
        for client in self.server.clients_id() {
            for channel in [Channel::Reliable, Channel::Unreliable] {
                while let Some(bytes) = self.server.receive_message(client, channel_of(channel)) {
                    events.push(TransportEvent::Received {
                        peer: PeerId(client),
                        channel,
                        bytes: bytes.to_vec(),
                    });
                }
            }
        }
        events
    }

    fn send(&mut self, peer: PeerId, channel: Channel, bytes: Vec<u8>) {
        self.server.send_message(peer.0, channel_of(channel), bytes);
    }

    fn flush(&mut self) {
        self.netcode.send_packets(&mut self.server);
    }

    fn disconnect(&mut self, peer: PeerId, _reason: &str) {
        self.closing.push(Closing {
            client: peer.0,
            left: FAREWELL,
        });
    }

    fn close(&mut self) {
        self.netcode.disconnect_all(&mut self.server);
    }

    fn unreliable_limit(&self) -> usize {
        UNRELIABLE_LIMIT
    }
}

struct JoinerTransport {
    client: RenetClient,
    netcode: NetcodeClientTransport,
    connected: bool,
    over: bool,
}

impl JoinerTransport {
    fn open(address: SocketAddr) -> Result<Self, String> {
        let socket =
            UdpSocket::bind((Ipv4Addr::UNSPECIFIED, 0)).map_err(|error| error.to_string())?;
        let time = now();
        let authentication = ClientAuthentication::Unsecure {
            protocol_id: PROTOCOL,
            client_id: (time.as_nanos() as u64 ^ u64::from(std::process::id()).rotate_left(40)) | 1,
            server_addr: address,
            user_data: None,
        };
        Ok(Self {
            client: RenetClient::new(ConnectionConfig::default()),
            netcode: NetcodeClientTransport::new(time, authentication, socket)
                .map_err(|error| error.to_string())?,
            connected: false,
            over: false,
        })
    }

    fn lost(&mut self, reason: String) -> Option<TransportEvent> {
        if std::mem::replace(&mut self.over, true) {
            return None;
        }
        Some(TransportEvent::Disconnected {
            peer: PeerId::HOST,
            reason,
        })
    }
}

impl Transport for JoinerTransport {
    fn poll(&mut self, elapsed: Duration) -> Vec<TransportEvent> {
        let mut events = Vec::new();
        self.client.update(elapsed);
        if let Err(error) = self.netcode.update(elapsed, &mut self.client) {
            events.extend(self.lost(error.to_string()));
        }
        if self.client.is_connected() && !self.connected {
            self.connected = true;
            events.push(TransportEvent::Connected(PeerId::HOST));
        }
        for channel in [Channel::Reliable, Channel::Unreliable] {
            while let Some(bytes) = self.client.receive_message(channel_of(channel)) {
                events.push(TransportEvent::Received {
                    peer: PeerId::HOST,
                    channel,
                    bytes: bytes.to_vec(),
                });
            }
        }
        if let Some(reason) = self.client.disconnect_reason() {
            events.extend(self.lost(reason.to_string()));
        }
        events
    }

    fn send(&mut self, _peer: PeerId, channel: Channel, bytes: Vec<u8>) {
        self.client.send_message(channel_of(channel), bytes);
    }

    fn flush(&mut self) {
        if let Err(error) = self.netcode.send_packets(&mut self.client) {
            warn!("The session's socket failed: {error}");
        }
    }

    fn disconnect(&mut self, _peer: PeerId, _reason: &str) {
        self.close();
    }

    fn close(&mut self) {
        self.over = true;
        self.netcode.disconnect();
    }

    fn unreliable_limit(&self) -> usize {
        UNRELIABLE_LIMIT
    }
}

fn host_session(
    on: On<HostSession>,
    mut session: ResMut<Session>,
    mut hosting: EventWriter<Hosting>,
    mut ended: EventWriter<SessionEnded>,
) {
    let HostSession { port, max_joiners } = *on.signal();
    let transport = match HostTransport::bind(port, max_joiners) {
        Ok(transport) => transport,
        Err(error) => {
            ended.write(SessionEnded {
                reason: SessionEnd::Lost(format!("UDP port {port} cannot be opened: {error}")),
            });
            return;
        }
    };
    let address = transport.address();
    match session.host(Box::new(transport), max_joiners) {
        Ok(()) => {
            if let Some(address) = address {
                hosting.write(Hosting { address });
            }
        }
        Err(error) => warn!("HostSession is ignored: {error}"),
    }
}

fn join_session(
    on: On<JoinSession>,
    mut session: ResMut<Session>,
    mut ended: EventWriter<SessionEnded>,
) {
    let address = on.signal().address;
    let transport = match JoinerTransport::open(address) {
        Ok(transport) => transport,
        Err(error) => {
            ended.write(SessionEnded {
                reason: SessionEnd::Lost(format!(
                    "no connection to {address} can be opened: {error}"
                )),
            });
            return;
        }
    };
    if let Err(error) = session.join(Box::new(transport)) {
        warn!("JoinSession is ignored: {error}");
    }
}
