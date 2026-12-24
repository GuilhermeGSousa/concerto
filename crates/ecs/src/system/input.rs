mod component_reader;
mod input_set;
pub use component_reader::ComponentMetadata;
pub use input_set::{InputSet, InputSetState, Inputs};

use std::{
    borrow::Cow,
    fmt,
    ops::{Deref, DerefMut},
};

use crate::{
    component::{CheckChangeTicks, SystemTicks, Tick},
    system::{access::SystemAccess, meta::SystemMetadata},
    utilities::SyncCell,
    world::{FromWorld, UnsafeWorldCell, World},
};
use derive_more::{Deref, DerefMut};
use typle::typle;

/// An argument passed to a system each time it runs, before its parameters; `()` for ordinary
/// systems.
pub trait SystemArg: Send + Sync {
    /// The argument with its borrow lifetime set to `'i`.
    type Arg<'i>: SystemArg;
}

// TODO: Cleanup and implement on tuple
impl SystemArg for () {
    type Arg<'i> = ();
}

/// Why a system input declined, which skips its system or listener.
#[derive(Debug, Clone)]
pub struct ValidationError {
    /// The type name of the input that declined.
    pub input: &'static str,
    /// Whether the decline is silent or warns.
    pub kind: ValidationKind,
    /// Why the input declined.
    pub message: Cow<'static, str>,
}

/// Whether a decline is expected and silent, or data the system needs is missing and warns.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ValidationKind {
    /// The input chose not to run now; the system is skipped silently.
    Skip,
    /// Data the system needs is missing; the system is skipped with a warning.
    Missing,
}

impl ValidationError {
    /// The input `T` chose not to run now; its system is skipped silently.
    pub fn skip<T: ?Sized>(message: impl Into<Cow<'static, str>>) -> Self {
        Self::new::<T>(ValidationKind::Skip, message)
    }

    /// The input `T` lacks data its system needs; its system is skipped with a warning.
    pub fn missing<T: ?Sized>(message: impl Into<Cow<'static, str>>) -> Self {
        Self::new::<T>(ValidationKind::Missing, message)
    }

    pub(crate) fn missing_resource<T: ?Sized>() -> Self {
        Self::missing::<T>("the resource does not exist")
    }

    fn new<T: ?Sized>(kind: ValidationKind, message: impl Into<Cow<'static, str>>) -> Self {
        Self {
            input: std::any::type_name::<T>(),
            kind,
            message: message.into(),
        }
    }
}

impl fmt::Display for ValidationError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}: {}", self.input, self.message)
    }
}

impl std::error::Error for ValidationError {}

/// A system parameter: what it borrows from the world for one run, and the access that borrow
/// needs.
///
/// Implement it to add a new kind of parameter; [`fill_access`](SystemInput::fill_access) must
/// declare everything [`get_data`](SystemInput::get_data) touches.
pub trait SystemInput {
    /// What the parameter keeps between runs.
    type State: Send + Sync + Sized;
    /// What the system receives for one run.
    type Data<'world, 'state>;

    /// Creates the parameter's state, registering what it needs on `world`.
    fn init_state(world: &mut World) -> Self::State;

    /// Builds the input's data for one run with `ticks`, or declines with why.
    ///
    /// # Errors
    ///
    /// Returns a [`ValidationError`] when the input declines, which skips its system.
    ///
    /// # Safety
    /// `world` may be used only for what [`SystemInput::fill_access`] declared, and no
    /// running system may hold access that conflicts with it.
    unsafe fn get_data<'world, 'state>(
        state: &'state mut Self::State,
        world: UnsafeWorldCell<'world>,
        ticks: SystemTicks,
    ) -> Result<Self::Data<'world, 'state>, ValidationError>;

    /// Runs after the system's body ran with this input's data; a skipped run never calls it.
    fn ran(_state: &mut Self::State) {}

    /// Applies changes the parameter deferred during the run, such as queued commands, with
    /// exclusive access.
    fn apply(_state: &mut Self::State, _world: &mut World) {}

    /// Declares what the parameter reads and writes.
    fn fill_access(_meta: &mut SystemMetadata, access: &mut SystemAccess);

    /// The access of an initialized input, which may depend on its state; the default is [`SystemInput::fill_access`].
    fn fill_state_access(
        _state: &Self::State,
        meta: &mut SystemMetadata,
        access: &mut SystemAccess,
    ) {
        Self::fill_access(meta, access);
    }
}

/// A [`SystemInput`] that never writes, so it can be fetched through a shared world.
pub trait ReadOnlySystemInput: SystemInput {}

#[typle(Tuple for 0..=12)]
impl<T> ReadOnlySystemInput for T
where
    T: Tuple,
    T<_>: ReadOnlySystemInput + 'static,
{
}

/// A read-only input fetched outside any system, as often as needed, like a system's own input.
pub struct InputState<P: SystemInput> {
    state: P::State,
}

impl<P: ReadOnlySystemInput + 'static> InputState<P> {
    /// Creates the input's state on `world`.
    pub fn new(world: &mut World) -> Self {
        Self {
            state: P::init_state(world),
        }
    }

    /// The input's data for `world` now.
    ///
    /// # Errors
    ///
    /// Returns the [`ValidationError`] the input declined with, as its system would be skipped.
    pub fn get<'w, 's>(&'s mut self, world: &'w World) -> Result<P::Data<'w, 's>, ValidationError> {
        let ticks = SystemTicks {
            last_run: Tick::default(),
            this_run: world.increment_change_tick(),
        };
        // SAFETY: `P` only reads, and `world` stays borrowed for as long as the data lives.
        unsafe { P::get_data(&mut self.state, world.as_unsafe_world_cell(), ticks) }
    }
}

#[allow(unused_variables, unused_mut)]
#[typle(Tuple for 0..=12)]
impl<T> SystemInput for T
where
    T: Tuple,
    T<_>: SystemInput + 'static,
{
    type State = typle_for!(i in .. => T<{i}>::State);
    type Data<'world, 'state> = typle_for!(i in .. => T<{i}>::Data<'world, 'state>);

    fn init_state(world: &mut World) -> Self::State {
        typle_for!(i in .. => <T<{i}>>::init_state(world))
    }

    unsafe fn get_data<'world, 'state>(
        state: &'state mut Self::State,
        world: UnsafeWorldCell<'world>,
        ticks: SystemTicks,
    ) -> Result<Self::Data<'world, 'state>, ValidationError> {
        // SAFETY: the tuple's access is the union of its parts', which the caller upholds.
        Ok(typle_for!(i in .. => unsafe { <T<{i}>>::get_data(&mut state[[i]], world, ticks) }?))
    }

    fn ran(state: &mut Self::State) {
        typle_for!(i in .. => <T<{i}>>::ran(&mut state[[i]]));
    }

    fn apply(state: &mut Self::State, world: &mut World) {
        typle_for!(i in .. => <T<{i}>>::apply(&mut state[[i]], world));
    }

    fn fill_access(meta: &mut SystemMetadata, access: &mut SystemAccess) {
        for typle_index!(i) in 0..T::LEN {
            let mut parameter = SystemAccess::default();
            <T<{ i }>>::fill_access(meta, &mut parameter);
            access.add_parameter(parameter);
        }
    }

    fn fill_state_access(
        state: &Self::State,
        meta: &mut SystemMetadata,
        access: &mut SystemAccess,
    ) {
        for typle_index!(i) in 0..T::LEN {
            let mut parameter = SystemAccess::default();
            <T<{ i }>>::fill_state_access(&state[[i]], meta, &mut parameter);
            access.add_parameter(parameter);
        }
    }
}

/// The data a parameter `P` gives a system for one run.
pub type SystemInputData<'w, 's, P> = <P as SystemInput>::Data<'w, 's>;

/// The argument of type `A` with its borrow lifetime set to `'i`.
pub type SystemArgData<'i, A> = <A as SystemArg>::Arg<'i>;

/// A parameter that wraps the data of `P`, so a generic parameter type can be named where a
/// concrete one is expected.
pub struct StaticSystemInput<'w, 's, P: SystemInput>(SystemInputData<'w, 's, P>);

impl<'w, 's, P: SystemInput> Deref for StaticSystemInput<'w, 's, P> {
    type Target = SystemInputData<'w, 's, P>;

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl<'w, 's, P: SystemInput> DerefMut for StaticSystemInput<'w, 's, P> {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.0
    }
}

impl<'w, 's, P: SystemInput> StaticSystemInput<'w, 's, P> {
    /// Returns the wrapped data.
    pub fn into_inner(self) -> SystemInputData<'w, 's, P> {
        self.0
    }
}

impl<'w, 's, P: SystemInput + 'static> SystemInput for StaticSystemInput<'w, 's, P> {
    type State = P::State;
    type Data<'world, 'state> = StaticSystemInput<'world, 'state, P>;

    fn init_state(world: &mut World) -> Self::State {
        P::init_state(world)
    }

    unsafe fn get_data<'world, 'state>(
        state: &'state mut Self::State,
        world: UnsafeWorldCell<'world>,
        ticks: SystemTicks,
    ) -> Result<Self::Data<'world, 'state>, ValidationError> {
        // SAFETY: this input declares exactly `P`'s access.
        unsafe { P::get_data(state, world, ticks) }.map(StaticSystemInput)
    }

    fn ran(state: &mut Self::State) {
        P::ran(state);
    }

    fn fill_access(meta: &mut SystemMetadata, access: &mut SystemAccess) {
        P::fill_access(meta, access);
    }

    fn fill_state_access(
        state: &Self::State,
        meta: &mut SystemMetadata,
        access: &mut SystemAccess,
    ) {
        P::fill_state_access(state, meta, access);
    }
}

/// The change tick of the system's current run.
///
/// A system keeps [`this_run`](Self::this_run) to compare a component's
/// [`Ref::last_changed`](crate::query::change_detection::Ref::last_changed) with later, which
/// tells whether the component was written since that run and not only since the last one. A
/// tick kept in a component's or a resource's data is not clamped by the world: clamp it in a
/// [`CheckChangeTicks`] listener with [`Tick::check_tick`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct SystemChangeTick {
    ticks: SystemTicks,
}

impl SystemChangeTick {
    /// Returns the tick taken from the world's counter when this run started.
    pub fn this_run(&self) -> Tick {
        self.ticks.this_run
    }
}

impl SystemInput for SystemChangeTick {
    type State = ();

    type Data<'world, 'state> = SystemChangeTick;

    fn init_state(_world: &mut World) -> Self::State {}

    unsafe fn get_data<'world, 'state>(
        _state: &'state mut Self::State,
        _world: UnsafeWorldCell<'world>,
        ticks: SystemTicks,
    ) -> Result<Self::Data<'world, 'state>, ValidationError> {
        Ok(SystemChangeTick { ticks })
    }

    fn fill_access(_meta: &mut SystemMetadata, _access: &mut SystemAccess) {}
}

impl ReadOnlySystemInput for SystemChangeTick {}

/// An input's `last_run` in another world's tick space, advanced only once its system's body ran.
#[derive(Debug, Default)]
pub struct ForeignTicks {
    last_run: Option<Tick>,
    pending: Option<Tick>,
}

impl ForeignTicks {
    /// Takes this run's ticks from `world`'s counter and holds `this_run` until [`commit`](Self::commit).
    pub fn begin(&mut self, world: &World) -> SystemTicks {
        let this_run = world.increment_change_tick();
        let last_run = match &mut self.last_run {
            Some(last_run) => {
                last_run.check_tick(CheckChangeTicks(this_run));
                *last_run
            }
            None => this_run.relative_to(Tick::MAX),
        };
        self.pending = Some(this_run);
        SystemTicks { last_run, this_run }
    }

    /// Makes the last [`begin`](Self::begin)'s `this_run` the next `last_run`, from [`SystemInput::ran`].
    pub fn commit(&mut self) {
        if let Some(this_run) = self.pending.take() {
            self.last_run = Some(this_run);
        }
    }
}

/// A value owned by one system and kept between its runs, created with [`FromWorld`] when the
/// system is initialized.
#[derive(Debug, Deref, DerefMut)]
pub struct SystemLocal<'s, T: FromWorld + Send + 'static>(pub(crate) &'s mut T);

impl<'s, T: FromWorld + Send + 'static> SystemInput for SystemLocal<'s, T> {
    type State = SyncCell<T>;

    type Data<'world, 'state> = SystemLocal<'state, T>;

    fn init_state(world: &mut World) -> Self::State {
        SyncCell::new(T::from_world(world))
    }

    unsafe fn get_data<'world, 'state>(
        state: &'state mut Self::State,
        _world: UnsafeWorldCell<'world>,
        _ticks: SystemTicks,
    ) -> Result<Self::Data<'world, 'state>, ValidationError> {
        Ok(SystemLocal(state.get()))
    }

    fn fill_access(_meta: &mut SystemMetadata, _access: &mut SystemAccess) {}
}
