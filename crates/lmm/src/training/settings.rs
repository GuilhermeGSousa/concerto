use std::{
    fs,
    path::{Component, Path},
};

use anyhow::{ensure, Context};
use serde::Deserialize;

const CONTENT: &str = "content/";
const EXTENSION: &str = ".gasset";

/// What a training is run with, read from its settings file.
///
/// The file is TOML, kept beside the game and outside its content, so it never ships:
///
/// ```toml
/// model = "content/hero/learned.gasset"
/// database = "content/hero/locomotion.gasset"
/// latent_dims = 32
/// iterations = 500000
/// seed = 0
/// ```
///
/// `model` and `database` are required, and the others default to the values above.
#[derive(Clone, Debug, PartialEq, Eq, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct TrainingSettings {
    /// The address the trained model is written to, with its networks beside it.
    pub model: String,
    /// The address of the motion database the model is trained from.
    pub database: String,
    /// The length of the latent vector the networks carry beside the features.
    #[serde(default = "TrainingSettings::default_latent_dims")]
    pub latent_dims: usize,
    /// The optimiser steps of each of the three trainings.
    #[serde(default = "TrainingSettings::default_iterations")]
    pub iterations: usize,
    /// The seed of the training's random numbers.
    #[serde(default)]
    pub seed: u64,
}

impl TrainingSettings {
    fn default_latent_dims() -> usize {
        32
    }

    fn default_iterations() -> usize {
        500_000
    }

    /// Reads the settings file at `path`.
    ///
    /// # Errors
    ///
    /// Returns an error naming the file when it cannot be read, is not TOML, lacks `model` or
    /// `database`, has a key that is not a setting, sets `latent_dims` or `iterations` to 0, or
    /// names a `model` that is not the address of a `.gasset` file under `content/`.
    pub fn read(path: &Path) -> anyhow::Result<Self> {
        Self::parse(&Self::text(path)?).with_context(|| Self::of_file(path))
    }

    pub(crate) fn of_file(path: &Path) -> String {
        format!("the training settings '{}'", path.display())
    }

    pub(crate) fn text(path: &Path) -> anyhow::Result<String> {
        fs::read_to_string(path).with_context(|| Self::of_file(path))
    }

    pub(crate) fn parse(text: &str) -> anyhow::Result<Self> {
        let settings: Self = toml::from_str(text)?;
        ensure!(settings.latent_dims > 0, "latent_dims is 0");
        ensure!(settings.iterations > 0, "iterations is 0");
        let plain = Path::new(&settings.model)
            .components()
            .all(|component| matches!(component, Component::Normal(_)));
        ensure!(
            plain && settings.model.starts_with(CONTENT) && settings.model.ends_with(EXTENSION),
            "model = \"{}\" is not the address of a {EXTENSION} file under {CONTENT}",
            settings.model
        );
        Ok(settings)
    }

    pub(crate) fn network_address(&self, network: &str) -> String {
        let stem = self.model.strip_suffix(EXTENSION).unwrap_or(&self.model);
        format!("{stem}.{network}{EXTENSION}")
    }
}
