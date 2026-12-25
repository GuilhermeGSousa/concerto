//! A crowd of GPU skeletons wandering a plain, on a mannequin, a gait and a learned model that
//! are all made in code.
#![allow(missing_docs, reason = "example binary, not public API")]

#[cfg(not(target_arch = "wasm32"))]
mod capture;
mod crowd;
mod gait;
mod mannequin;
mod trained;
#[cfg(not(target_arch = "wasm32"))]
mod training;

use std::{process::ExitCode, str::FromStr};

use anyhow::{Context, bail};
use concerto::{
    DefaultPlugins,
    app::{App, plugins::ContentSettings},
};
use concerto_lmm::LearnedMotionMatchingPlugin;
use concerto_lmm_gpu::GpuSkeletonPlugin;
use concerto_neural::NeuralPlugin;

use crate::{crowd::Crowd, trained::TrainedFiles};

const CHARACTERS: u32 = 1_000;
const FLAGS: [&str; 8] = [
    "--characters",
    "--capture",
    "--frames",
    "--every",
    "--size",
    "--train",
    "--iterations",
    "--python",
];

struct Arguments {
    given: Vec<String>,
}

impl Arguments {
    fn from_command_line() -> anyhow::Result<Self> {
        let given: Vec<String> = std::env::args().skip(1).collect();
        for flag in given.iter().step_by(2) {
            if !FLAGS.contains(&flag.as_str()) {
                bail!("'{flag}' is not one of {}", FLAGS.join(", "));
            }
        }
        if given.len() % 2 == 1 {
            bail!("{} needs a value", given[given.len() - 1]);
        }
        Ok(Self { given })
    }

    fn text(&self, flag: &str) -> Option<&str> {
        let at = self
            .given
            .iter()
            .step_by(2)
            .position(|given| given == flag)?;
        Some(&self.given[2 * at + 1])
    }

    fn value<T: FromStr>(&self, flag: &str) -> anyhow::Result<Option<T>> {
        self.text(flag)
            .map(|text| {
                text.parse()
                    .ok()
                    .with_context(|| format!("{flag} does not take '{text}'"))
            })
            .transpose()
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn training(&self) -> anyhow::Result<Option<training::Training>> {
        let Some(work) = self.text("--train") else {
            return Ok(None);
        };
        Ok(Some(training::Training {
            work: work.into(),
            iterations: self
                .value("--iterations")?
                .unwrap_or(training::Training::ITERATIONS),
            python: self
                .text("--python")
                .unwrap_or(training::Training::PYTHON)
                .to_owned(),
        }))
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn capture(&self) -> anyhow::Result<Option<capture::Capture>> {
        let Some(directory) = self.text("--capture") else {
            return Ok(None);
        };
        let size = match self.text("--size") {
            Some(text) => {
                let (width, height) = text
                    .split_once('x')
                    .and_then(|(width, height)| Some((width.parse().ok()?, height.parse().ok()?)))
                    .with_context(|| {
                        format!("--size takes a width, an x and a height, not '{text}'")
                    })?;
                capture::Size { width, height }
            }
            None => capture::Capture::SIZE,
        };
        Ok(Some(capture::Capture {
            directory: directory.into(),
            frames: self.value("--frames")?.unwrap_or(capture::Capture::FRAMES),
            every: self.value("--every")?,
            size,
        }))
    }
}

fn engine(app: &mut App) {
    app.register_plugin(DefaultPlugins);
    if !app.is_plugin_added::<NeuralPlugin>() {
        app.register_plugin(NeuralPlugin);
    }
    if !app.is_plugin_added::<LearnedMotionMatchingPlugin>() {
        app.register_plugin(LearnedMotionMatchingPlugin);
    }
    if !app.is_plugin_added::<GpuSkeletonPlugin>() {
        app.register_plugin(GpuSkeletonPlugin);
    }
}

fn run() -> anyhow::Result<()> {
    let arguments = Arguments::from_command_line()?;
    #[cfg(not(target_arch = "wasm32"))]
    if let Some(training) = arguments.training()? {
        return training.run();
    }
    let characters = arguments.value("--characters")?.unwrap_or(CHARACTERS);
    let trained = TrainedFiles::embedded()
        .with_context(|| {
            format!(
                "'{}' holds no trained model; make one with `cargo run -p crowd --release -- --train <work dir>`",
                TrainedFiles::DIRECTORY
            )
        })?
        .decoded()?;
    let game = move |app: &mut App| {
        engine(app);
        Crowd::build(app, characters, trained);
    };
    #[cfg(not(target_arch = "wasm32"))]
    if let Some(capture) = arguments.capture()? {
        return capture.run(game);
    }
    concerto::run(
        game,
        ContentSettings {
            registry: "",
            project_root: None,
        },
    );
    Ok(())
}

fn main() -> ExitCode {
    env_logger::init();
    match run() {
        Ok(()) => ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("error: {error:#}");
            ExitCode::FAILURE
        }
    }
}
