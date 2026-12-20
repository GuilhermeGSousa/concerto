//! The editor camera shows the scene's main camera's sky, environment and look, lights a scene that has no light, and draws unlit on request.
use concerto_app::{App, Plugin, edit_time::AtEditTime, schedule_groups::Update};
use concerto_color::Color;
use concerto_director::MainCamera;
use concerto_ecs::{
    Component, Entity, Query, Res, ResMut, Resource, With, Without,
    command::CommandQueue,
    signal::{On, Signal},
};
use concerto_render::{
    AutoExposure, Bloom, Exposure, Msaa, ScreenSpaceAmbientOcclusion, Tonemapping,
    components::{
        Light,
        camera_environment::{CameraEnvironment, UnlitView},
    },
};
use concerto_skybox::Sky;

use crate::tools::camera::{EditorCamera, EditorHelper};

/// The ambient light the viewport gives a scene with no light and no sky, so a lone prop or character shows.
pub const UNLIT_SCENE_AMBIENT: f32 = 1.0;

/// Copies the scene's `MainCamera`'s `Sky`, `CameraEnvironment`, [`Exposure`], [`AutoExposure`], [`Bloom`], [`ScreenSpaceAmbientOcclusion`], [`Tonemapping`] and [`Msaa`] onto the editor camera, so the viewport lights and draws the scene as it will play.
///
/// Its `DepthOfField` is left out, so what the author works on stays sharp.
///
/// A scene with no light and no sky gets a bright ambient light instead, and [`ViewportShading`] draws it unlit.
pub struct ViewportEnvironmentPlugin;

impl Plugin for ViewportEnvironmentPlugin {
    fn build(&self, app: &mut App) {
        app.insert_resource(ViewportShading::default())
            .add_listener(set_viewport_unlit.at_edit_time())
            .add_system(Update, mirror_scene_environment.at_edit_time());
    }
}

/// Whether the viewport draws the scene unlit, by base colour and emission alone.
#[derive(Resource, Default, Clone, Copy, Debug, PartialEq, Eq)]
pub struct ViewportShading {
    /// `true` draws by base colour and emission alone, without lights, shadows, ambient light or
    /// fog.
    pub unlit: bool,
}

/// Draws the viewport unlit, or lit again.
pub struct SetViewportUnlit(pub bool);
impl Signal for SetViewportUnlit {}

fn set_viewport_unlit(on: On<SetViewportUnlit>, mut shading: ResMut<ViewportShading>) {
    let unlit = on.signal().0;
    if shading.unlit != unlit {
        shading.unlit = unlit;
    }
}

fn bright_environment(source: Option<&CameraEnvironment>) -> CameraEnvironment {
    source
        .copied()
        .unwrap_or_default()
        .with_ambient(Color::rgba(
            UNLIT_SCENE_AMBIENT,
            UNLIT_SCENE_AMBIENT,
            UNLIT_SCENE_AMBIENT,
            1.0,
        ))
}

type Look<'a> = (
    Option<&'a Exposure>,
    Option<&'a AutoExposure>,
    Option<&'a Bloom>,
    Option<&'a ScreenSpaceAmbientOcclusion>,
    Option<&'a Tonemapping>,
    Option<&'a Msaa>,
);

pub(crate) fn mirror_scene_environment(
    editor: Query<
        (
            Entity,
            Option<&Sky>,
            Option<&CameraEnvironment>,
            Option<&UnlitView>,
            Look,
        ),
        With<EditorCamera>,
    >,
    main_cameras: Query<
        (Entity, Option<&Sky>, Option<&CameraEnvironment>, Look),
        (With<MainCamera>, Without<EditorHelper>),
    >,
    lights: Query<Entity, (With<Light>, Without<EditorHelper>)>,
    shading: Res<ViewportShading>,
    mut cmd: CommandQueue,
) {
    let source = main_cameras
        .iter()
        .min_by_key(|(entity, ..)| entity.index());
    let sky_source = source.and_then(|(_, sky, ..)| sky);
    let environment_source = source.and_then(|(_, _, environment, _)| environment);
    let (exposure, auto_exposure, bloom, occlusion, tonemapping, msaa) =
        source.map(|(.., look)| look).unwrap_or_default();
    let lit = sky_source.is_some() || lights.iter().next().is_some();
    let environment = if lit {
        environment_source.copied()
    } else {
        Some(bright_environment(environment_source))
    };
    for (camera, sky, current, unlit, look) in editor.iter() {
        let (
            shown_exposure,
            shown_auto_exposure,
            shown_bloom,
            shown_occlusion,
            shown_tonemapping,
            shown_msaa,
        ) = look;
        mirror(&mut cmd, camera, sky, sky_source);
        mirror(&mut cmd, camera, current, environment.as_ref());
        mirror(&mut cmd, camera, shown_exposure, exposure);
        mirror(&mut cmd, camera, shown_auto_exposure, auto_exposure);
        mirror(&mut cmd, camera, shown_bloom, bloom);
        mirror(&mut cmd, camera, shown_occlusion, occlusion);
        mirror(&mut cmd, camera, shown_tonemapping, tonemapping);
        mirror(&mut cmd, camera, shown_msaa, msaa);
        match (shading.unlit, unlit.is_some()) {
            (true, false) => cmd.insert(UnlitView, camera),
            (false, true) => cmd.remove::<UnlitView>(camera),
            _ => {}
        }
    }
}

fn mirror<T: Component + Clone + PartialEq>(
    cmd: &mut CommandQueue,
    camera: Entity,
    current: Option<&T>,
    source: Option<&T>,
) {
    match (source, current) {
        (Some(source), current) if current != Some(source) => cmd.insert(source.clone(), camera),
        (None, Some(_)) => cmd.remove::<T>(camera),
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::tools::{
        camera::{EditorCamera, EditorHelper},
        edits::{ComponentEdit, EditComponent, SetValue},
    };
    use concerto_app::{main_schedule::MainSchedulePlugin, plugins::TimePlugin};
    use concerto_color::Color;
    use concerto_director::MainCamera;
    use concerto_ecs::{Component, Entity};
    use concerto_reflect::PropertyPath;
    use concerto_render::{
        AutoExposure, Bloom, ExclusiveCamera, Exposure, Msaa, ScreenSpaceAmbientOcclusion,
        Tonemapping,
        components::{
            Light,
            camera::Camera,
            camera_environment::{CameraEnvironment, UnlitView},
        },
        depth_of_field::DepthOfField,
    };
    use concerto_skybox::Sky;
    use serde_json::json;
    use std::any::TypeId;

    fn held<T: Component + Clone>(app: &mut App, entity: Entity) -> Option<T> {
        app.main_mut()
            .world_mut()
            .get_component_for_entity::<T>(entity)
            .cloned()
    }

    #[test]
    fn the_viewport_mirrors_the_scene_cameras_look_but_not_its_focus_lights_a_dark_scene_and_goes_unlit()
     {
        let mut app = App::for_editing();
        app.register_plugin(MainSchedulePlugin)
            .register_plugin(TimePlugin);
        crate::tools::build_core(&mut app);
        app.register_type::<Sky>()
            .register_type::<CameraEnvironment>()
            .register_type::<MainCamera>()
            .register_type::<Light>()
            .register_type::<Tonemapping>()
            .register_type::<Msaa>()
            .register_type::<DepthOfField>()
            .register_plugin(ViewportEnvironmentPlugin);
        app.finish_plugin_build();
        let world = app.main_mut().world_mut();
        let editor = world.spawn((Camera::default(), EditorCamera, EditorHelper));
        world.insert_resource(ExclusiveCamera(editor));
        let environment = CameraEnvironment {
            fog: None,
            ambient: Color::rgba(0.2, 0.3, 0.4, 1.0),
        };
        let second_sky = Sky::default().with_night_color(Color::rgba(0.5, 0.0, 0.0, 1.0));
        world.spawn((Camera::default(), second_sky.clone()));
        let exposure = Exposure::new(1.5);
        let auto_exposure = AutoExposure::default().with_speed(0.5);
        let bloom = Bloom {
            intensity: 0.4,
            threshold: 1.0,
        };
        let occlusion = ScreenSpaceAmbientOcclusion {
            radius: 0.25,
            intensity: 0.5,
        };
        let first = world.spawn((
            MainCamera,
            Sky::default(),
            environment,
            exposure,
            auto_exposure,
            bloom,
            occlusion,
            Tonemapping::None,
            Msaa::Off,
            DepthOfField::at(2.0),
        ));
        let second = world.spawn((MainCamera, second_sky.clone()));

        for _ in 0..3 {
            app.update();
        }
        assert_eq!(held::<Sky>(&mut app, editor), Some(Sky::default()));
        assert_eq!(held(&mut app, editor), Some(environment));
        assert_eq!(held(&mut app, editor), Some(exposure));
        assert_eq!(held(&mut app, editor), Some(auto_exposure));
        assert_eq!(held(&mut app, editor), Some(bloom));
        assert_eq!(held(&mut app, editor), Some(occlusion));
        assert_eq!(held(&mut app, editor), Some(Tonemapping::None));
        assert_eq!(held(&mut app, editor), Some(Msaa::Off));
        assert_eq!(
            held::<DepthOfField>(&mut app, editor),
            None,
            "the viewport stays sharp while editing"
        );

        let night = Color::rgba(0.1, 0.2, 0.3, 1.0);
        app.main_mut().world_mut().trigger(SetValue {
            entity: first,
            component: TypeId::of::<Sky>(),
            path: PropertyPath::new(["night_color"]),
            value: json!([0.1, 0.2, 0.3, 1.0]),
        });
        app.update();
        assert_eq!(
            held::<Sky>(&mut app, editor).map(|sky| sky.night_color),
            Some(night)
        );

        let remove = |app: &mut App, entity, component| {
            app.main_mut()
                .world_mut()
                .trigger(EditComponent(ComponentEdit::Remove { entity, component }));
            app.update();
        };
        remove(&mut app, first, TypeId::of::<CameraEnvironment>());
        assert_eq!(held::<CameraEnvironment>(&mut app, editor), None);
        remove(&mut app, first, TypeId::of::<MainCamera>());
        assert_eq!(held(&mut app, editor), Some(second_sky));
        assert_eq!(held::<Exposure>(&mut app, editor), None);
        assert_eq!(held::<AutoExposure>(&mut app, editor), None);
        assert_eq!(held::<Bloom>(&mut app, editor), None);
        assert_eq!(held::<ScreenSpaceAmbientOcclusion>(&mut app, editor), None);
        assert_eq!(held::<Tonemapping>(&mut app, editor), None);
        assert_eq!(held::<Msaa>(&mut app, editor), None);
        remove(&mut app, second, TypeId::of::<MainCamera>());
        assert_eq!(held::<Sky>(&mut app, editor), None);
        assert_eq!(
            held::<CameraEnvironment>(&mut app, editor).map(|environment| environment.ambient),
            Some(Color::rgba(
                UNLIT_SCENE_AMBIENT,
                UNLIT_SCENE_AMBIENT,
                UNLIT_SCENE_AMBIENT,
                1.0
            )),
            "a scene with no light and no sky is lit brightly in the viewport"
        );

        let lamp = app.main_mut().world_mut().spawn(Light::point_light());
        app.update();
        assert_eq!(held::<CameraEnvironment>(&mut app, editor), None);
        app.main_mut().world_mut().despawn(lamp);

        app.main_mut().world_mut().trigger(SetViewportUnlit(true));
        app.update();
        assert!(held::<UnlitView>(&mut app, editor).is_some());
        app.main_mut().world_mut().trigger(SetViewportUnlit(false));
        app.update();
        assert!(held::<UnlitView>(&mut app, editor).is_none());
    }
}
