use std::sync::atomic::{AtomicBool, Ordering};

use concerto_app::{
    edit_time::AtEditTime,
    main_schedule::MainSchedulePlugin,
    schedule_groups::{Extract, LateRender, LateUpdate, Render, Startup, Update},
    App, WorldDescription,
};
use concerto_ecs::{
    resource::{Res, Resource},
    system::schedule::ScheduleLabel,
};

#[derive(ScheduleLabel, Clone, PartialEq, Eq, Hash, Debug)]
struct Zeta;

#[derive(ScheduleLabel, Clone, PartialEq, Eq, Hash, Debug)]
struct Alpha;

#[derive(Resource)]
struct Score;

static STARTED: AtomicBool = AtomicBool::new(false);

fn start() {
    STARTED.store(true, Ordering::SeqCst);
}

fn idle() {}

fn read_score(_: Res<Score>) {}

fn schedule_names(world: &WorldDescription) -> Vec<&str> {
    world
        .schedules
        .iter()
        .map(|schedule| schedule.name.as_str())
        .collect()
}

#[test]
fn describe_schedules_lists_both_worlds_in_frame_order_and_runs_no_startup_system() {
    let mut app = App::for_editing();
    app.register_plugin(MainSchedulePlugin)
        .add_system(Zeta, idle)
        .add_system(LateUpdate, idle)
        .add_system(Alpha, idle)
        .add_system(Update, read_score)
        .add_system(Update, idle.at_edit_time())
        .add_system(Startup, start.at_edit_time());
    app.add_render_system(Zeta, idle)
        .add_render_system(LateRender, idle)
        .add_render_system(Render, idle)
        .add_render_system(Extract, idle)
        .add_render_system(Startup, start);

    let description = app.describe_schedules();

    assert!(!STARTED.load(Ordering::SeqCst));
    let [main, render] = description.worlds.as_slice() else {
        panic!("expected a main and a render world");
    };
    assert_eq!(main.name, "Main");
    assert_eq!(
        schedule_names(main),
        ["Startup", "Main", "Update", "LateUpdate", "Alpha", "Zeta"]
    );
    assert_eq!(render.name, "Render");
    assert_eq!(
        schedule_names(render),
        ["Startup", "Extract", "Render", "LateRender", "Zeta"]
    );

    let update = &main.schedules[2].description;
    let [unmarked, marked] = update.systems.as_slice() else {
        panic!("expected the two systems added to Update");
    };
    assert!(!unmarked.admitted);
    assert_eq!(unmarked.access.reads.len(), 1);
    assert!(unmarked.access.reads[0].ends_with("Score"));
    assert!(marked.admitted);
    assert!(render.schedules[2].description.systems[0].admitted);
}
