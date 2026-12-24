use std::ops::Range;

use concerto_app::{
    main_schedule::MainSchedulePlugin,
    plugins::{AssetManagerPlugin, TimePlugin, TransformPlugin},
    App,
};
use concerto_foundation::transform::Transform;
use concerto_render::{
    assets::material::StandardMaterial,
    capabilities::RenderCapabilities,
    draw_target::DrawTarget,
    gpu::Gpu,
    material_plugin::MaterialPlugin,
    plugin::RenderPlugin,
    skin_palette::{SkinPaletteLayout, SkinPalettes},
};
use concerto_window::plugin::{Window, WindowPlugin};
use glam::{Mat4, Vec3};

const BONES: u32 = 5;
const MATRIX_BYTES: u64 = size_of::<Mat4>() as u64;
const HAS_PALETTES: &str =
    "an adapter with compute shaders and storage buffers in vertex shaders has skin palettes";

struct Scene {
    app: App,
    gpu: Gpu,
}

impl Scene {
    fn new(gpu: &Gpu, capabilities: Option<RenderCapabilities>) -> Self {
        let mut app = App::new();
        app.insert_resource(gpu.clone())
            .insert_resource(DrawTarget::None)
            .insert_resource(Window::new((64, 48), 1.0));
        app.register_plugin(MainSchedulePlugin)
            .register_plugin(AssetManagerPlugin)
            .register_plugin(TimePlugin)
            .register_plugin(WindowPlugin)
            .register_plugin(TransformPlugin)
            .register_plugin(RenderPlugin)
            .register_plugin(MaterialPlugin::<StandardMaterial>::default());
        app.main_mut().world_mut().register_component::<Transform>();
        if let Some(capabilities) = capabilities {
            app.render_mut().insert_resource(capabilities);
        }
        app.finish_plugin_build();
        Self {
            app,
            gpu: gpu.clone(),
        }
    }

    fn palettes(&self) -> &SkinPalettes {
        self.app
            .render()
            .get_resource::<SkinPalettes>()
            .expect(HAS_PALETTES)
    }

    fn allocate(&mut self, bones: u32) -> Option<Range<u32>> {
        self.app
            .render_mut()
            .get_resource_mut::<SkinPalettes>()
            .expect(HAS_PALETTES)
            .allocate(&self.gpu.device, &self.gpu.queue, bones)
    }

    fn free(&mut self, range: Range<u32>) {
        self.app
            .render_mut()
            .get_resource_mut::<SkinPalettes>()
            .expect(HAS_PALETTES)
            .free(range);
    }

    fn write(&self, range: &Range<u32>, matrices: &[Mat4]) {
        let floats: Vec<[f32; 16]> = matrices.iter().map(Mat4::to_cols_array).collect();
        self.gpu.queue.write_buffer(
            self.palettes().buffer(),
            u64::from(range.start) * MATRIX_BYTES,
            bytemuck::cast_slice(&floats),
        );
    }

    fn read(&self, range: &Range<u32>) -> Vec<Mat4> {
        let size = range.len() as u64 * MATRIX_BYTES;
        let readback = self.gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("Skin Palette Readback Buffer"),
            size,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = self
            .gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor::default());
        encoder.copy_buffer_to_buffer(
            self.palettes().buffer(),
            u64::from(range.start) * MATRIX_BYTES,
            &readback,
            0,
            size,
        );
        self.gpu.queue.submit([encoder.finish()]);

        let slice = readback.slice(..);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |result| {
            let _ = tx.send(result);
        });
        self.gpu
            .device
            .poll(wgpu::PollType::wait_indefinitely())
            .expect("the device polls");
        rx.recv().unwrap().unwrap();
        let matrices = bytemuck::cast_slice::<u8, [f32; 16]>(
            &slice
                .get_mapped_range()
                .expect("the mapped range is readable"),
        )
        .iter()
        .map(Mat4::from_cols_array)
        .collect();
        readback.unmap();
        matrices
    }
}

fn overlap(a: &Range<u32>, b: &Range<u32>) -> bool {
    a.start < b.end && b.start < a.end
}

#[test]
fn skin_palettes_hand_out_ranges_that_survive_a_growth_and_exist_only_with_gpu_skinning() {
    let Some(gpu) = Gpu::request_for_test() else {
        return;
    };
    let mut scene = Scene::new(&gpu, None);

    let first = scene
        .allocate(BONES)
        .expect("a new palette buffer has room");
    let second = scene
        .allocate(BONES)
        .expect("a new palette buffer has room");
    assert_eq!(first.len(), BONES as usize);
    assert_eq!(second.len(), BONES as usize);
    assert!(
        !overlap(&first, &second),
        "two palettes share matrices: {first:?} and {second:?}"
    );

    scene.free(first.clone());
    assert_eq!(
        scene.allocate(BONES),
        Some(first.clone()),
        "a freed range is handed out again for its size"
    );

    let written: Vec<Mat4> = second
        .clone()
        .map(|matrix| Mat4::from_translation(Vec3::new(matrix as f32, 2.0, 3.0)))
        .collect();
    scene.write(&second, &written);
    let capacity = scene.palettes().capacity();
    let larger = scene
        .allocate(capacity)
        .expect("the buffer grows to hold a range as long as it was");
    assert!(
        scene.palettes().capacity() > capacity,
        "a range that did not fit grew the buffer past {capacity} matrices"
    );
    assert!(
        !overlap(&larger, &first) && !overlap(&larger, &second),
        "the range that grew the buffer shares matrices with an earlier one: {larger:?}"
    );
    assert_eq!(
        scene.read(&second),
        written,
        "matrices written before a growth are read from the same range after it"
    );

    let limits = gpu.device.limits();
    let most = limits
        .max_storage_buffer_binding_size
        .min(limits.max_buffer_size)
        / MATRIX_BYTES;
    let capacity = scene.palettes().capacity();
    assert_eq!(
        scene.allocate(u32::try_from(most).expect("the default limits count matrices in a u32")),
        None,
        "a range that does not fit the device's largest buffer beside the others is refused"
    );
    assert_eq!(
        scene.palettes().capacity(),
        capacity,
        "a refused allocation grows nothing"
    );

    let mut narrowed = Scene::new(
        &gpu,
        Some(RenderCapabilities {
            gpu_skinning: false,
            ..RenderCapabilities::from_adapter(&gpu.adapter)
        }),
    );
    let render = narrowed.app.render();
    assert!(
        !render
            .get_resource::<RenderCapabilities>()
            .unwrap()
            .gpu_skinning,
        "the plugin keeps the capabilities its host narrowed"
    );
    assert!(
        render.get_resource::<SkinPalettes>().is_none()
            && render.get_resource::<SkinPaletteLayout>().is_none(),
        "an App without GPU skinning creates no palette resource"
    );
    narrowed.app.update();
}
