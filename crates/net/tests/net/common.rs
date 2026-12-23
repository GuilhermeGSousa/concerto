use concerto_app::{
    App,
    main_schedule::MainSchedulePlugin,
    plugins::{TimePlugin, TransformPlugin},
    schedule_groups::LateUpdate,
};
use concerto_ecs::{
    Component, Entity, ResMut, Resource, World,
    component::scene::SceneEntityRef,
    events::event_reader::EventReader,
    reflect::{ReflectComponent, ReflectSceneComponent},
};
use concerto_foundation::time::Time;
use concerto_net::{
    memory::{MemoryAddress, MemoryTransport},
    plugin::{NetPlugin, ReplicateApp},
    replicated::Peer,
    session::{Session, SessionEnd, SessionEnded, SessionState},
};
use concerto_reflect::{Reflect, ReflectDefault};

#[derive(Component, Reflect, Default, Clone, Debug, PartialEq)]
#[reflect(Component, Default, SceneComponent)]
pub struct Label {
    pub text: String,
}

#[derive(Component, Reflect, Default, Clone, Debug, PartialEq)]
#[reflect(Component, Default, SceneComponent)]
pub struct Health {
    pub points: u32,
    pub guard: SceneEntityRef,
}

#[derive(Component, Reflect, Default, Clone, Debug, PartialEq)]
#[reflect(Component, Default)]
pub struct Armor {
    pub plates: Vec<f32>,
}

#[derive(Component, Reflect, Default, Clone, Debug, PartialEq)]
#[reflect(Component, Default, SceneComponent)]
pub struct Intent {
    pub speed: f32,
}

pub fn app(build: impl FnOnce(&mut App)) -> App {
    let mut app = App::new();
    app.register_plugin(MainSchedulePlugin)
        .register_plugin(TimePlugin)
        .register_plugin(TransformPlugin)
        .register_plugin(NetPlugin);
    app.replicate::<Label>()
        .replicate::<Health>()
        .replicate::<Armor>()
        .replicate_from_owner::<Intent>();
    app.insert_resource(Ended::default())
        .add_system(LateUpdate, record_ended);
    build(&mut app);
    app.finish_plugin_build();
    app.get_resource_mut::<Time>()
        .expect("TimePlugin inserts Time")
        .set_frame_delta(Some(Time::fixed_delta_time()));
    app
}

pub fn host(max_joiners: usize, build: impl FnOnce(&mut App)) -> Hosted {
    let mut app = app(build);
    let listener = MemoryTransport::listen();
    session(&mut app)
        .host(Box::new(listener.transport), max_joiners)
        .expect("no session is running yet");
    Hosted {
        app,
        address: listener.address,
    }
}

pub struct Hosted {
    pub app: App,
    pub address: MemoryAddress,
}

pub fn join(address: &MemoryAddress, build: impl FnOnce(&mut App)) -> App {
    let mut app = app(build);
    session(&mut app)
        .join(Box::new(address.connect()))
        .expect("no session is running yet");
    app
}

pub fn session(app: &mut App) -> &mut Session {
    app.get_resource_mut::<Session>()
        .expect("NetPlugin inserts Session")
}

pub fn state(app: &mut App) -> SessionState {
    session(app).state()
}

pub fn world(app: &mut App) -> &mut World {
    app.main_mut().world_mut()
}

pub fn run(apps: &mut [&mut App], rounds: usize) {
    for _ in 0..rounds {
        for app in apps.iter_mut() {
            app.update();
        }
    }
}

#[derive(Resource, Default)]
struct Ended(Vec<SessionEnd>);

fn record_ended(mut events: EventReader<SessionEnded>, mut ended: ResMut<Ended>) {
    ended
        .0
        .extend(events.read().map(|ended| ended.reason.clone()));
}

pub fn ended(app: &App) -> Vec<SessionEnd> {
    app.get_resource::<Ended>()
        .expect("the fixture inserts it")
        .0
        .clone()
}

pub fn peers(app: &mut App) -> Vec<Entity> {
    let world = world(app);
    world
        .query::<Entity, concerto_ecs::With<Peer>>()
        .iter(world)
        .collect()
}

pub fn labelled(app: &mut App, text: &str) -> Option<Entity> {
    let world = world(app);
    world
        .query::<(Entity, &Label), ()>()
        .iter(world)
        .find(|found| found.1.text == text)
        .map(|found| found.0)
}

pub fn get<T: Component + Clone>(app: &mut App, text: &str) -> Option<T> {
    let entity = labelled(app, text)?;
    world(app).get_component_for_entity::<T>(entity).cloned()
}

pub fn label(text: &str) -> Label {
    Label { text: text.into() }
}
