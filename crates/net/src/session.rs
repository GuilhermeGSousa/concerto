use concerto_ecs::{Resource, events::Event, signal::Signal};

use crate::transport::Transport;

/// Which end of a session this `App` is.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    /// This `App` simulates, and the others copy it.
    Host,
    /// This `App` copies the host.
    Joiner,
}

/// How far a session has come.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum SessionState {
    /// No session: a single-player game.
    #[default]
    Offline,
    /// A joiner is reaching the host and waiting to be welcomed.
    Connecting,
    /// A joiner was welcomed and is receiving the host's state.
    Syncing,
    /// The session is running. A host is live as soon as it starts.
    Live,
}

/// Why a host turned a joiner away.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// The two programs were built from different versions of the network protocol.
    Protocol,
    /// The two programs replicate different component types, or the same ones laid out
    /// differently.
    Types,
    /// The two programs' content registries differ.
    Content,
    /// The session has all the joiners it takes.
    Full,
}

impl Refusal {
    pub(crate) fn code(self) -> u8 {
        match self {
            Refusal::Protocol => 0,
            Refusal::Types => 1,
            Refusal::Content => 2,
            Refusal::Full => 3,
        }
    }

    pub(crate) fn from_code(code: u8) -> Option<Self> {
        [
            Refusal::Protocol,
            Refusal::Types,
            Refusal::Content,
            Refusal::Full,
        ]
        .into_iter()
        .find(|refusal| refusal.code() == code)
    }
}

impl std::fmt::Display for Refusal {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Refusal::Protocol => "the host runs a different version of the network protocol",
            Refusal::Types => "the host replicates different component types: the builds differ",
            Refusal::Content => "the host's content differs from this game's",
            Refusal::Full => "the session is full",
        })
    }
}

/// Why a session ended.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SessionEnd {
    /// This `App` left, with [`LeaveSession`].
    Left,
    /// The host turned this joiner away.
    Refused(Refusal),
    /// The connection was lost, or the host left; the text says which.
    Lost(String),
    /// A scene the host shares could not be loaded here.
    Content(String),
}

/// A session this `App` was in ended; the `App` is [`SessionState::Offline`] again.
#[derive(Event, Clone, Debug, PartialEq, Eq)]
pub struct SessionEnded {
    /// Why it ended.
    pub reason: SessionEnd,
}

/// Ends the session this `App` is in; does nothing while it is in none.
#[derive(Clone, Copy, Debug)]
pub struct LeaveSession;

impl Signal for LeaveSession {}

/// A transport handed to [`Session::host`] or [`Session::join`] while a session was running.
pub struct SessionRunning(pub Box<dyn Transport>);

impl std::fmt::Debug for SessionRunning {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("SessionRunning")
    }
}

impl std::fmt::Display for SessionRunning {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("a session is already running")
    }
}

impl std::error::Error for SessionRunning {}

/// The session this `App` is in, [`SessionState::Offline`] in a single-player game.
///
/// [`NetPlugin`](crate::plugin::NetPlugin) inserts it. A transport crate starts a session by
/// handing its transport to [`host`](Self::host) or [`join`](Self::join); [`LeaveSession`] ends
/// one.
#[derive(Resource, Default)]
pub struct Session {
    state: SessionState,
    role: Option<Role>,
    pub(crate) transport: Option<Box<dyn Transport>>,
    pub(crate) max_joiners: usize,
    pub(crate) step: u32,
}

impl Session {
    /// How far the session has come.
    pub fn state(&self) -> SessionState {
        self.state
    }

    /// Which end of the session this `App` is, or `None` while it is offline.
    pub fn role(&self) -> Option<Role> {
        self.role
    }

    /// Whether this `App` is hosting.
    pub fn is_host(&self) -> bool {
        self.role == Some(Role::Host)
    }

    /// Whether this `App` joined, or is joining, a host.
    pub fn is_joiner(&self) -> bool {
        self.role == Some(Role::Joiner)
    }

    /// Starts hosting over `transport`, for at most `max_joiners` joiners; the session is live at
    /// once.
    ///
    /// # Errors
    ///
    /// Returns `transport` back when a session is already running.
    pub fn host(
        &mut self,
        transport: Box<dyn Transport>,
        max_joiners: usize,
    ) -> Result<(), SessionRunning> {
        self.start(transport, Role::Host, SessionState::Live)?;
        self.max_joiners = max_joiners;
        Ok(())
    }

    /// Starts joining the host that `transport` reaches.
    ///
    /// # Errors
    ///
    /// Returns `transport` back when a session is already running.
    pub fn join(&mut self, transport: Box<dyn Transport>) -> Result<(), SessionRunning> {
        self.start(transport, Role::Joiner, SessionState::Connecting)
    }

    fn start(
        &mut self,
        transport: Box<dyn Transport>,
        role: Role,
        state: SessionState,
    ) -> Result<(), SessionRunning> {
        if self.state != SessionState::Offline {
            return Err(SessionRunning(transport));
        }
        self.transport = Some(transport);
        self.role = Some(role);
        self.state = state;
        self.step = 0;
        Ok(())
    }

    pub(crate) fn set_state(&mut self, state: SessionState) {
        self.state = state;
    }

    pub(crate) fn stop(&mut self) {
        if let Some(mut transport) = self.transport.take() {
            transport.close();
        }
        self.state = SessionState::Offline;
        self.role = None;
    }
}
