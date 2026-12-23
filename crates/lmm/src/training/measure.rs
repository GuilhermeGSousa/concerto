use anyhow::{ensure, Context};
use concerto_mesh::{JointName, JointPose, Skeleton};
use concerto_neural::Network;
use glam::Vec3;

use super::files::{Dataset, Latent, Manifest};
use crate::{
    decompressed::DecompressedPose,
    definition::{ErrorStats, TrainingReport},
    model::Networks,
};

const SAMPLE_EVERY: usize = 10;
const DRIFT_SECONDS: f32 = 0.2;

fn distance(a: &[f32], b: &[f32]) -> f32 {
    a.iter()
        .zip(b)
        .map(|(a, b)| (a - b) * (a - b))
        .sum::<f32>()
        .sqrt()
}

impl ErrorStats {
    fn of(samples: &[f32]) -> Self {
        let mut sorted = samples.to_vec();
        sorted.sort_by(f32::total_cmp);
        let Some(max) = sorted.last().copied() else {
            return Self {
                mean: 0.0,
                p99: 0.0,
                max: 0.0,
            };
        };
        let count = sorted.len();
        let rank = (0.99 * count as f64).ceil() as usize;
        let sum: f64 = sorted.iter().copied().map(f64::from).sum();
        Self {
            mean: (sum / count as f64) as f32,
            p99: sorted[rank.clamp(1, count) - 1],
            max,
        }
    }
}

struct Measured<'a> {
    name: &'static str,
    network: &'a Network,
}

impl Measured<'_> {
    fn run_finite(&self, frame: usize, input: &[f32], output: &mut [f32]) -> anyhow::Result<()> {
        let name = self.name;
        self.network
            .run(input, output)
            .with_context(|| format!("the {name} failed on frame {frame}"))?;
        ensure!(
            output.iter().all(|value| value.is_finite()),
            "the {name} gives a value that is not finite for frame {frame}"
        );
        Ok(())
    }
}

struct WorstBone {
    bone: usize,
    error: f32,
}

struct PoseErrors {
    samples: Vec<f32>,
    worst: WorstBone,
}

impl PoseErrors {
    fn add(&mut self, bone: usize, error: f32) {
        self.samples.push(error);
        if error > self.worst.error {
            self.worst = WorstBone { bone, error };
        }
    }
}

pub(crate) struct Measurement<'a> {
    pub(crate) networks: Networks<'a>,
    pub(crate) manifest: &'a Manifest,
    pub(crate) dataset: &'a Dataset,
    pub(crate) latent: &'a Latent,
    pub(crate) skeleton: &'a Skeleton,
}

impl Measurement<'_> {
    pub(crate) fn report(&self) -> anyhow::Result<TrainingReport> {
        let pose = self.pose_errors()?;
        Ok(TrainingReport {
            frames: self.manifest.frames,
            pose_error: ErrorStats::of(&pose.samples),
            worst_bone: JointName(self.skeleton.names[pose.worst.bone]),
            step_drift: self.step_drift()?,
            projection_error: self.projection_error()?,
        })
    }

    fn state(&self, frame: usize) -> Vec<f32> {
        [self.dataset.features(frame), self.latent.row(frame)].concat()
    }

    fn positions(&self, joints: &[JointPose]) -> anyhow::Result<Vec<Vec3>> {
        Ok(self
            .skeleton
            .forward_kinematics(joints)?
            .iter()
            .map(|matrix| matrix.w_axis.truncate())
            .collect())
    }

    fn pose_errors(&self) -> anyhow::Result<PoseErrors> {
        let rest = &self.skeleton.rest_pose;
        let decompressor = Measured {
            name: "decompressor",
            network: self.networks.decompressor,
        };
        let mut values = vec![0.0; decompressor.network.output_width()];
        let mut errors = PoseErrors {
            samples: Vec::with_capacity(self.manifest.frames * rest.len()),
            worst: WorstBone {
                bone: 0,
                error: 0.0,
            },
        };
        for frame in 0..self.manifest.frames {
            decompressor.run_finite(frame, &self.state(frame), &mut values)?;
            let decompressed = DecompressedPose::read(&values, rest)
                .context("the decompressed pose is not the skeleton's length")?;
            let predicted = self.positions(decompressed.pose.joints())?;
            let expected = self.positions(&self.dataset.joints(frame, rest))?;
            for (bone, (predicted, expected)) in predicted.iter().zip(&expected).enumerate() {
                errors.add(bone, predicted.distance(*expected));
            }
        }
        Ok(errors)
    }

    fn stepped(&self, frame: usize, steps: usize) -> anyhow::Result<Vec<f32>> {
        let dt = 1.0 / self.manifest.rate;
        let mut state = self.state(frame);
        let mut rate = vec![0.0; state.len()];
        let stepper = Measured {
            name: "stepper",
            network: self.networks.stepper,
        };
        for _ in 0..steps {
            stepper.run_finite(frame, &state, &mut rate)?;
            for (value, rate) in state.iter_mut().zip(&rate) {
                *value += rate * dt;
            }
        }
        Ok(state)
    }

    fn step_drift(&self) -> anyhow::Result<ErrorStats> {
        let features = self.manifest.features;
        let steps = ((DRIFT_SECONDS * self.manifest.rate).round() as usize).max(1);
        let mut samples = Vec::new();
        for span in &self.manifest.spans {
            for frame in span.start..span.end {
                let sampled = frame % SAMPLE_EVERY == 0 && frame + steps < span.end;
                let state = self.stepped(frame, if sampled { steps } else { 1 })?;
                if !sampled {
                    continue;
                }
                let drift = distance(&state[..features], self.dataset.features(frame + steps));
                ensure!(
                    drift.is_finite(),
                    "the stepper's features are not finite {DRIFT_SECONDS} s after frame {frame}"
                );
                samples.push(drift);
            }
        }
        Ok(ErrorStats::of(&samples))
    }

    fn projection_error(&self) -> anyhow::Result<ErrorStats> {
        let features = self.manifest.features;
        let projector = Measured {
            name: "projector",
            network: self.networks.projector,
        };
        let mut projected = vec![0.0; projector.network.output_width()];
        let mut samples = Vec::new();
        for frame in 0..self.manifest.frames {
            let query = self.dataset.features(frame);
            projector.run_finite(frame, query, &mut projected)?;
            if frame % SAMPLE_EVERY == 0 {
                samples.push(distance(query, &projected[..features]));
            }
        }
        Ok(ErrorStats::of(&samples))
    }
}
