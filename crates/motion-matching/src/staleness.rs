use concerto_foundation::hash::Fnv1a;
use concerto_reflect::{Reflect, ReflectedValue};

use crate::{
    channel::FeatureChannelData,
    database::{BakeError, MotionDatabase},
};

const WEIGHT_FIELD: &str = "weight";

fn fields(hash: &mut Fnv1a, all: &[(String, ReflectedValue)], weights: bool) {
    let chosen = || {
        all.iter()
            .filter(|(name, _)| (name == WEIGHT_FIELD) == weights)
    };
    hash.count(chosen().count());
    for (name, value) in chosen() {
        hash.bytes(name.as_bytes());
        hash.value(value);
    }
}

fn channel(hash: &mut Fnv1a, channel: &FeatureChannelData) {
    hash.bytes(channel.type_name().as_bytes());
    let value = channel.value().expect("a feature channel encodes");
    match value.as_ref() {
        ReflectedValue::Struct(all) => {
            hash.raw(&[1]);
            fields(hash, all, false);
        }
        value => hash.value(value),
    }
}

fn weight(hash: &mut Fnv1a, channel: &FeatureChannelData) {
    let value = channel.value().expect("a feature channel encodes");
    match value.as_ref() {
        ReflectedValue::Struct(all) => fields(hash, all, true),
        _ => hash.count(0),
    }
}

fn stored(value: &dyn Reflect) -> ReflectedValue {
    ReflectedValue::encode(value).expect("a definition's settings encode")
}

impl MotionDatabase {
    fn weightless(&self, skeleton_bytes: &[u8], clip_bytes: &[&[u8]]) -> Fnv1a {
        let mut hash = Fnv1a::new();
        hash.value(&stored(&self.skeleton));
        hash.bytes(skeleton_bytes);
        hash.count(clip_bytes.len());
        for clip in clip_bytes {
            hash.bytes(clip);
        }
        hash.value(&stored(&self.entries));
        hash.value(&stored(&self.rate));
        hash.value(&stored(&self.speed));
        hash.value(&stored(&self.simulation));
        hash.value(&stored(&self.trajectory));
        hash.count(self.channels.len());
        for feature in &self.channels {
            channel(&mut hash, feature);
        }
        if self.entries.iter().any(|entry| entry.mirrored) {
            hash.value(&stored(&self.mirror_axis));
        }
        hash
    }

    /// A hash, stable across builds, of everything a bake reads except each channel's top-level `weight` field.
    pub fn weightless_hash(&self, skeleton_bytes: &[u8], clip_bytes: &[&[u8]]) -> u64 {
        self.weightless(skeleton_bytes, clip_bytes).finish()
    }

    /// A hash, stable across builds, of everything a bake reads and each channel's top-level `weight` field.
    ///
    /// It covers what [`weightless_hash`](Self::weightless_hash) covers and
    /// the weights that hash leaves out, so it changes whenever that one does
    /// and also when a search weight does. A stored and a live channel with
    /// the same value hash the same.
    pub fn trained_hash(&self, skeleton_bytes: &[u8], clip_bytes: &[&[u8]]) -> u64 {
        let mut hash = self.weightless(skeleton_bytes, clip_bytes);
        for feature in &self.channels {
            weight(&mut hash, feature);
        }
        hash.finish()
    }
}

impl MotionDatabase {
    /// The weight of each channel of this database, in order, read from its live channels.
    ///
    /// # Errors
    ///
    /// Returns [`BakeError::UnloadedChannel`] when a channel is not loaded.
    pub fn weights(&self) -> Result<Vec<f32>, BakeError> {
        Ok(self
            .live_channels()?
            .iter()
            .map(|channel| channel.weight())
            .collect())
    }
}
