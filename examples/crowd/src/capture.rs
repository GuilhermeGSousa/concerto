use std::{
    path::PathBuf,
    str::FromStr,
    time::{Duration, Instant},
};

use anyhow::Context;
use concerto::{
    app::App,
    foundation::time::Time,
    render::{
        draw_target::{DrawTarget, SharedTexture},
        gpu::Gpu,
        wgpu,
    },
    window::plugin::Window,
};

use concerto_lmm_gpu::GpuSkeletonStatus;

const FRAME: Duration = Duration::from_nanos(16_666_667);

pub struct Size {
    pub width: u32,
    pub height: u32,
}

impl FromStr for Size {
    type Err = anyhow::Error;

    fn from_str(text: &str) -> anyhow::Result<Self> {
        let (width, height) = text
            .split_once('x')
            .context("a size is a width, an x and a height")?;
        Ok(Self {
            width: width.parse()?,
            height: height.parse()?,
        })
    }
}

pub struct Capture {
    pub directory: PathBuf,
    pub frames: u32,
    pub every: Option<u32>,
    pub size: Size,
}

impl Capture {
    pub const FRAMES: u32 = 120;
    pub const SIZE: Size = Size {
        width: 640,
        height: 360,
    };

    pub fn run(&self, game: impl FnOnce(&mut App)) -> anyhow::Result<()> {
        std::fs::create_dir_all(&self.directory)
            .with_context(|| format!("failed to create '{}'", self.directory.display()))?;
        let picture = SharedTexture::new(wgpu::TextureFormat::Rgba8UnormSrgb);
        let mut app = concerto::headless(|app| {
            app.insert_resource(DrawTarget::Texture(picture.clone()))
                .insert_resource(Window::new((self.size.width, self.size.height), 1.0));
            game(app);
        })
        .context("no GPU adapter is available to draw the capture with")?;
        let gpu = app
            .get_resource::<Gpu>()
            .context("a headless app holds its GPU")?
            .clone();
        app.main_mut()
            .world_mut()
            .get_resource_mut::<Time>()
            .context("the engine's plugins register the clock")?
            .set_frame_delta(Some(FRAME));

        let started = Instant::now();
        for frame in 1..=self.frames {
            app.update();
            gpu.device
                .poll(wgpu::PollType::wait_indefinitely())
                .context("the device does not poll")?;
            if self.writes(frame) {
                let drawn = picture.get().context("no frame was drawn")?;
                let file = self.directory.join(format!("frame_{frame:05}.png"));
                gpu.read_texture(drawn.texture())
                    .save(&file)
                    .with_context(|| format!("failed to write '{}'", file.display()))?;
                println!("wrote {}", file.display());
            }
        }
        let seconds = started.elapsed().as_secs_f32() / self.frames.max(1) as f32;
        let world = app.main_mut().world_mut();
        let mut statuses = world.query::<&GpuSkeletonStatus, ()>();
        let characters = statuses.iter(world).count();
        let playing = statuses
            .iter(world)
            .filter(|status| matches!(status, GpuSkeletonStatus::Playing))
            .count();
        println!(
            "{characters} characters, {playing} playing, {seconds:.3} s a frame over {} frames",
            self.frames
        );
        Ok(())
    }

    fn writes(&self, frame: u32) -> bool {
        frame == self.frames || self.every.is_some_and(|every| frame.is_multiple_of(every))
    }
}
