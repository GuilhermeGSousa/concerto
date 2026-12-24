use std::collections::{HashMap, VecDeque};

use concerto_ecs::{CommandQueue, Component, Entity, Query, Res, ResMut, Resource, With};
use concerto_foundation::{blend::Blendable, mirror::Mirror, time::Time};
use concerto_reflect::{Reflect, compact};
use log::warn;

use crate::{
    codec::{Codec, Decoding},
    session::Session,
    state::{Ids, Incoming, JoinerState, Op},
    types::Types,
};

const DELAY: f32 = 2.0;
const FURTHEST: f32 = 4.0;
const KEPT: usize = 8;

#[derive(Resource, Default)]
pub(crate) struct Playback {
    position: Option<f32>,
}

impl Playback {
    fn advance(&mut self, newest: u32, steps: f32) -> f32 {
        let newest = newest as f32;
        let target = newest - DELAY;
        let moved = self.position.map_or(target, |position| position + steps);
        let position = if newest - moved > FURTHEST {
            target
        } else {
            moved.min(newest)
        };
        self.position = Some(position);
        position
    }
}

pub(crate) fn advance_playback(
    session: Res<Session>,
    joiner: Res<JoinerState>,
    time: Res<Time>,
    mut playback: ResMut<Playback>,
) {
    match joiner.link.heard.step() {
        Some(newest) if session.is_joiner() => {
            let steps = time.delta().as_secs_f32() / Time::fixed_delta_time().as_secs_f32();
            playback.advance(newest, steps);
        }
        _ => playback.position = None,
    }
}

struct Sample<T> {
    step: u32,
    value: T,
}

#[derive(Component)]
pub(crate) struct History<T: Send + Sync + 'static> {
    samples: VecDeque<Sample<T>>,
    settled: bool,
}

impl<T: Blendable + Clone + Send + Sync + 'static> History<T> {
    fn new(step: u32, value: T) -> Self {
        Self {
            samples: VecDeque::from([Sample { step, value }]),
            settled: true,
        }
    }

    fn push(&mut self, step: u32, value: T) {
        let Some(last) = self.samples.back() else {
            return;
        };
        if step <= last.step {
            return;
        }
        if step - last.step > 1 {
            let held = last.value.clone();
            self.samples.push_back(Sample {
                step: step - 1,
                value: held,
            });
        }
        self.samples.push_back(Sample { step, value });
        while self.samples.len() > KEPT {
            self.samples.pop_front();
        }
        self.settled = false;
    }

    fn at(&mut self, position: f32) -> Option<T> {
        if self.settled {
            return None;
        }
        let after = self
            .samples
            .iter()
            .position(|sample| sample.step as f32 >= position);
        let value = match after {
            None => {
                self.settled = true;
                self.samples.back()?.value.clone()
            }
            Some(0) => self.samples.front()?.value.clone(),
            Some(after) => {
                let from = self.samples.get(after - 1)?;
                let to = self.samples.get(after)?;
                let span = (to.step - from.step) as f32;
                T::interpolate(
                    from.value.clone(),
                    to.value.clone(),
                    (position - from.step as f32) / span,
                )
            }
        };
        Some(value)
    }
}

pub(crate) fn apply_interpolated<T>(
    mut incoming: ResMut<Incoming>,
    types: Res<Types>,
    ids: Res<Ids>,
    mut codec: ResMut<Codec>,
    mut values: Query<(&mut T, Option<&mut History<T>>)>,
    mut cmd: CommandQueue,
) where
    T: Component + Reflect + Default + Blendable + Clone,
{
    let Some(kind) = types.id_of::<T>() else {
        return;
    };
    let mut removed: HashMap<Entity, bool> = HashMap::new();
    for item in incoming.take(kind) {
        let Op::Set { bytes, step } = item.op else {
            removed.insert(item.entity, true);
            continue;
        };
        removed.insert(item.entity, false);
        let mut hook = Decoding {
            ids: &ids.by_id,
            live: codec.live.as_mut(),
        };
        let mut rest = bytes.as_slice();
        let Some((mut value, history)) = values.get_entity_mut(item.entity) else {
            let mut value = T::default();
            match compact::decode(&mut value, &mut hook, &mut rest) {
                Ok(()) => cmd.insert(value, item.entity),
                Err(error) => refuse::<T>(&error),
            }
            continue;
        };
        let mut received = (**value).clone();
        if let Err(error) = compact::decode(&mut received, &mut hook, &mut rest) {
            refuse::<T>(&error);
            continue;
        }
        match (step, history) {
            (Some(step), Some(mut history)) => history.push(step, received),
            (Some(step), None) => {
                cmd.insert(History::new(step, received.clone()), item.entity);
                **value = received;
            }
            (None, history) => {
                if history.is_some() {
                    cmd.remove::<History<T>>(item.entity);
                }
                **value = received;
            }
        }
    }
    for (entity, removed) in removed {
        if removed {
            cmd.remove::<T>(entity);
            cmd.remove::<History<T>>(entity);
        }
    }
}

fn refuse<T>(error: &compact::DecodeError) {
    warn!(
        "A received {} was refused: {error}",
        std::any::type_name::<T>()
    );
}

pub(crate) fn interpolate<T>(
    playback: Res<Playback>,
    mut values: Query<(&mut T, &mut History<T>), With<Mirror>>,
) where
    T: Component + Blendable + Clone,
{
    let Some(position) = playback.position else {
        return;
    };
    for (mut value, mut history) in values.iter_mut() {
        if let Some(blended) = history.at(position) {
            **value = blended;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Clone, Copy, Debug, PartialEq)]
    struct Height(f32);

    impl Blendable for Height {
        fn interpolate(from: Self, to: Self, t: f32) -> Self {
            Height(from.0 + (to.0 - from.0) * t)
        }
    }

    struct Frame {
        what: &'static str,
        newest: u32,
        steps: f32,
        position: f32,
    }

    #[test]
    fn playback_trails_the_newest_step_and_a_history_blends_between_samples() {
        let frames = [
            Frame {
                what: "the first frame starts two steps behind",
                newest: 10,
                steps: 0.5,
                position: 8.0,
            },
            Frame {
                what: "frame time moves it on",
                newest: 10,
                steps: 0.5,
                position: 8.5,
            },
            Frame {
                what: "it never passes the newest step",
                newest: 10,
                steps: 3.0,
                position: 10.0,
            },
            Frame {
                what: "four steps behind is still followed",
                newest: 14,
                steps: 0.0,
                position: 10.0,
            },
            Frame {
                what: "further behind, it jumps to two steps behind",
                newest: 15,
                steps: 0.5,
                position: 13.0,
            },
        ];
        let mut playback = Playback::default();
        for frame in frames {
            assert_eq!(
                playback.advance(frame.newest, frame.steps),
                frame.position,
                "{}",
                frame.what
            );
        }

        let mut history = History::new(4, Height(0.0));
        history.push(5, Height(1.0));
        history.push(9, Height(3.0));
        history.push(9, Height(7.0));
        assert_eq!(history.at(3.0), Some(Height(0.0)));
        assert_eq!(history.at(4.25), Some(Height(0.25)));
        assert_eq!(history.at(7.0), Some(Height(1.0)));
        assert_eq!(history.at(8.5), Some(Height(2.0)));
        assert_eq!(history.at(12.0), Some(Height(3.0)));
        assert_eq!(history.at(12.5), None);
        history.push(10, Height(9.0));
        assert_eq!(history.at(9.5), Some(Height(6.0)));
    }
}
