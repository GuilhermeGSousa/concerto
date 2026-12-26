use std::{
    f32::consts::{PI, TAU},
    ops::Range,
};

use concerto::{
    animation::{
        clip::{AnimationChanelOutput, AnimationChannel, AnimationClip},
        ik::TwoBoneChain,
    },
    foundation::math::{Spring, spring_damper::halflife_to_damping},
};
use glam::{Quat, Vec3};

use crate::{
    crowd::{TURN, WALK},
    mannequin::{
        ANKLE_HEIGHT, CHEST, HEEL, HIP, HIPS, HIPS_HEIGHT, LEFT_ARM, LEFT_LEG, Mannequin, NECK,
        RIGHT_ARM, RIGHT_LEG, SHIN, SPINE, THIGH, TOE,
    },
};

pub const KEYS_PER_SECOND: f32 = 30.0;

const RUN: f32 = 3.4;

const SUBSTEPS: usize = 4;
const STEP: f32 = 1.0 / (KEYS_PER_SECOND * SUBSTEPS as f32);
const MARGIN: usize = 240;
const HALFLIFE: f32 = 0.27;
const GRAVITY: f32 = 9.81;

const PLANT_AHEAD: f32 = 0.4;
const TRACK_WALK: f32 = 0.085;
const TRACK_RUN: f32 = 0.05;
const STRIKE: f32 = 0.25;
const PUSH_WALK: f32 = 0.8;
const PUSH_RUN: f32 = 1.0;
const FLAT_FROM: f32 = 0.15;
const ROLL_FROM: f32 = 0.5;
const LIFT_WALK: f32 = 0.07;
const LIFT_RUN: f32 = 0.22;

const REACH: f32 = 0.995 * (THIGH + SHIN);
const LEAST_REACH: f32 = 0.5;
const SMOOTHED: usize = 2;
const SWAY: f32 = 0.02;
const IDLE_SWAY: f32 = 0.01;
const IDLE_BREATH: f32 = 0.012;
const TWIST_WALK: f32 = 0.1;
const TWIST_RUN: f32 = 0.16;
const RUN_BOUNCE: f32 = 0.035;
const MOST_THRUST: f32 = 3.0;
const PELVIS_SHARE: f32 = 0.3;

fn mix(from: f32, to: f32, amount: f32) -> f32 {
    from + (to - from) * amount
}

fn smoothstep(from: f32, to: f32, value: f32) -> f32 {
    let through = ((value - from) / (to - from)).clamp(0.0, 1.0);
    through * through * (3.0 - 2.0 * through)
}

#[derive(Clone, Copy)]
enum Side {
    Left,
    Right,
}

impl Side {
    const BOTH: [Side; 2] = [Side::Left, Side::Right];

    fn sign(self) -> f32 {
        match self {
            Side::Left => 1.0,
            Side::Right => -1.0,
        }
    }

    fn upper_arm(self) -> usize {
        match self {
            Side::Left => LEFT_ARM,
            Side::Right => RIGHT_ARM,
        }
    }

    fn lower_arm(self) -> usize {
        self.upper_arm() + 1
    }

    fn upper_leg(self) -> usize {
        match self {
            Side::Left => LEFT_LEG,
            Side::Right => RIGHT_LEG,
        }
    }

    fn lower_leg(self) -> usize {
        self.upper_leg() + 1
    }

    fn foot(self) -> usize {
        self.upper_leg() + 2
    }

    fn toe(self) -> usize {
        self.upper_leg() + 3
    }
}

#[derive(Clone, Copy)]
struct Order {
    seconds: f32,
    speed: f32,
    turn: f32,
}

impl Order {
    const fn stand(seconds: f32) -> Self {
        Self::turning(seconds, 0.0, 0.0)
    }

    const fn ahead(seconds: f32, speed: f32) -> Self {
        Self::turning(seconds, speed, 0.0)
    }

    const fn turning(seconds: f32, speed: f32, turn: f32) -> Self {
        Self {
            seconds,
            speed,
            turn,
        }
    }
}

pub struct Routine {
    pub name: &'static str,
    orders: Vec<Order>,
}

impl Routine {
    fn new(name: &'static str, orders: impl IntoIterator<Item = Order>) -> Self {
        Self {
            name,
            orders: orders.into_iter().collect(),
        }
    }

    pub fn all() -> Vec<Routine> {
        let quarter = PI / 2.0 / TURN;
        let sweep = (1..=10).chain((0..10).rev());
        vec![
            Self::new("idle", [Order::stand(6.0)]),
            Self::new(
                "walks",
                [0.9, WALK, 1.8].map(|speed| Order::ahead(4.0, speed)),
            ),
            Self::new(
                "runs",
                [3.0, 3.6, 4.0].map(|speed| Order::ahead(4.0, speed)),
            ),
            Self::new(
                "sweep",
                sweep.map(|step| Order::ahead(1.2, 0.4 * step as f32)),
            ),
            Self::new("walk-circles", Self::circles(WALK)),
            Self::new("run-circles", Self::circles(RUN)),
            Self::new(
                "starts",
                [
                    Order::stand(1.5),
                    Order::ahead(3.5, WALK),
                    Order::stand(2.5),
                    Order::ahead(3.5, RUN),
                    Order::stand(3.0),
                    Order::ahead(3.0, WALK),
                    Order::ahead(2.0, RUN),
                    Order::ahead(2.0, WALK),
                    Order::stand(2.5),
                ],
            ),
            Self::new("walk-turns", Self::turns(WALK, quarter)),
            Self::new("run-turns", Self::turns(RUN, quarter)),
            Self::new(
                "turning-starts",
                [
                    Order::stand(1.5),
                    Order::turning(3.0, WALK, TURN),
                    Order::ahead(1.5, WALK),
                    Order::stand(2.0),
                    Order::turning(3.0, WALK, -TURN),
                    Order::ahead(1.5, WALK),
                    Order::stand(2.0),
                ],
            ),
        ]
    }

    fn circles(speed: f32) -> [Order; 5] {
        [
            Order::ahead(1.0, speed),
            Order::turning(5.5, speed, TURN),
            Order::ahead(1.5, speed),
            Order::turning(5.5, speed, -TURN),
            Order::ahead(1.0, speed),
        ]
    }

    fn turns(speed: f32, quarter: f32) -> [Order; 9] {
        [
            Order::ahead(2.0, speed),
            Order::turning(quarter, speed, TURN),
            Order::ahead(2.0, speed),
            Order::turning(quarter, speed, -TURN),
            Order::ahead(2.0, speed),
            Order::turning(quarter, speed, -TURN),
            Order::ahead(2.0, speed),
            Order::turning(quarter, speed, TURN),
            Order::ahead(1.5, speed),
        ]
    }

    pub fn seconds(&self) -> f32 {
        self.keys() as f32 / KEYS_PER_SECOND
    }

    pub fn clip(&self) -> AnimationClip {
        let gait = Gait::of(self);
        let keys = self.keys();
        let times: Vec<f32> = (0..=keys).map(|key| key as f32 / KEYS_PER_SECOND).collect();
        let poses: Vec<Pose> = (0..=keys)
            .map(|key| gait.pose(MARGIN + key * SUBSTEPS))
            .collect();
        let mut clip = AnimationClip::default();
        clip.add_channel(
            Mannequin::bone_id(HIPS),
            AnimationChannel::new(
                times.clone(),
                AnimationChanelOutput::Translation(poses.iter().map(|pose| pose.hips).collect()),
            ),
        );
        for bone in 0..Mannequin::BONES {
            let mut turns: Vec<Quat> = poses.iter().map(|pose| pose.turns[bone]).collect();
            for key in 1..turns.len() {
                if turns[key].dot(turns[key - 1]) < 0.0 {
                    turns[key] = -turns[key];
                }
            }
            clip.add_channel(
                Mannequin::bone_id(bone),
                AnimationChannel::new(times.clone(), AnimationChanelOutput::Rotation(turns)),
            );
        }
        clip
    }

    fn keys(&self) -> usize {
        let seconds: f32 = self.orders.iter().map(|order| order.seconds).sum();
        (seconds * KEYS_PER_SECOND).round() as usize
    }

    fn order_at(&self, seconds: f32) -> Order {
        let mut end = 0.0;
        for order in &self.orders {
            end += order.seconds;
            if seconds < end {
                return *order;
            }
        }
        self.orders[self.orders.len() - 1]
    }
}

struct Stride {
    moving: f32,
    running: f32,
    cadence: f32,
    duty: f32,
}

impl Stride {
    fn at(speed: f32) -> Self {
        let moving = smoothstep(0.05, 0.6, speed);
        let running = smoothstep(1.7, 2.4, speed);
        Self {
            moving,
            running,
            cadence: mix(0.55 + 0.38 * speed, 1.25 + 0.09 * speed, running),
            duty: mix(0.62, 0.34, running),
        }
    }

    fn walking(&self) -> f32 {
        self.moving * (1.0 - self.running)
    }
}

struct Moment {
    place: Vec3,
    yaw: f32,
    speed: f32,
    phase: f32,
}

struct Path {
    moments: Vec<Moment>,
}

impl Path {
    fn of(routine: &Routine) -> Self {
        let steps = 2 * MARGIN + routine.keys() * SUBSTEPS + 1;
        let frequency = halflife_to_damping(HALFLIFE) / 2.0;
        let first = routine.order_at(0.0);
        let mut velocity = Spring::critically_damped(Vec3::Z * first.speed, frequency);
        let mut facing = Spring::critically_damped(Quat::IDENTITY, frequency);
        let mut heading = 0.0;
        let mut moment = Moment {
            place: Vec3::ZERO,
            yaw: 0.0,
            speed: first.speed,
            phase: 0.0,
        };
        let mut moments = Vec::with_capacity(steps);
        for step in 0..steps {
            let order = routine.order_at((step as f32 - MARGIN as f32) * STEP);
            heading += order.turn * STEP;
            let wanted = Quat::from_rotation_y(heading);
            let target = wanted * Vec3::Z * order.speed;
            let travelled = velocity.integral(target, STEP);
            velocity.update(target, STEP);
            let forward = facing.update(wanted, STEP) * Vec3::Z;
            let turned = forward.x.atan2(forward.z) - moment.yaw;
            let next = Moment {
                place: moment.place + travelled,
                yaw: moment.yaw + (turned + PI).rem_euclid(TAU) - PI,
                speed: velocity.value.length(),
                phase: moment.phase + Stride::at(moment.speed).cadence * STEP,
            };
            moments.push(std::mem::replace(&mut moment, next));
        }
        Self { moments }
    }

    fn rate(&self, step: usize, of: impl Fn(&Moment) -> f32) -> f32 {
        let before = step.saturating_sub(1);
        let after = (step + 1).min(self.moments.len() - 1);
        (of(&self.moments[after]) - of(&self.moments[before])) / ((after - before) as f32 * STEP)
    }
}

struct Print {
    place: Vec3,
    yaw: f32,
}

impl Print {
    fn ankle(&self, pitch: f32) -> Vec3 {
        let flat = Vec3::new(0.0, ANKLE_HEIGHT, 0.0);
        let pivot = if pitch < 0.0 {
            Vec3::new(0.0, 0.0, -HEEL)
        } else {
            flat + TOE
        };
        let turned = pivot + Quat::from_rotation_x(pitch) * (flat - pivot);
        self.place + Quat::from_rotation_y(self.yaw) * turned
    }
}

struct Stance {
    steps: Range<usize>,
    print: Print,
    strike: f32,
    push: f32,
    lift: f32,
}

impl Stance {
    fn of(path: &Path, side: Side, steps: Range<usize>) -> Self {
        let length = steps.end - steps.start;
        let beside = &path.moments[steps.start + (length as f32 * PLANT_AHEAD) as usize];
        let stride = Stride::at(beside.speed);
        let track = side.sign() * mix(TRACK_WALK, TRACK_RUN, stride.running);
        let travel = path.moments[steps.end]
            .place
            .distance(path.moments[steps.start].place);
        let gain = smoothstep(0.1, 0.5, travel);
        Self {
            steps,
            print: Print {
                place: beside.place + Quat::from_rotation_y(beside.yaw) * Vec3::X * track,
                yaw: beside.yaw,
            },
            strike: STRIKE * gain * (1.0 - stride.running),
            push: mix(PUSH_WALK, PUSH_RUN, stride.running) * gain,
            lift: mix(LIFT_WALK, LIFT_RUN, stride.running),
        }
    }

    fn pitch(&self, step: usize) -> f32 {
        let length = (self.steps.end - self.steps.start).max(1);
        let through = (step.min(self.steps.end) - self.steps.start) as f32 / length as f32;
        if through < FLAT_FROM {
            -self.strike * (1.0 - through / FLAT_FROM)
        } else if through < ROLL_FROM {
            0.0
        } else {
            let rolled = (through - ROLL_FROM) / (1.0 - ROLL_FROM);
            self.push * rolled * rolled
        }
    }

    fn footing(&self, step: usize) -> Footing {
        let pitch = self.pitch(step);
        Footing {
            ankle: self.print.ankle(pitch),
            yaw: self.print.yaw,
            pitch,
        }
    }

    fn swing_to(&self, landing: &Stance, step: usize) -> Footing {
        let length = (landing.steps.start - self.steps.end).max(1);
        let through = (step - self.steps.end) as f32 / length as f32;
        let eased = smoothstep(0.0, 1.0, through);
        let lifted = self.print.ankle(self.push);
        let landed = landing.print.ankle(-landing.strike);
        let lift = landing.lift * smoothstep(0.0, 0.4, lifted.distance(landed));
        Footing {
            ankle: lifted.lerp(landed, eased) + Vec3::Y * lift * (PI * through).sin(),
            yaw: mix(self.print.yaw, landing.print.yaw, eased),
            pitch: mix(self.push, -landing.strike, eased),
        }
    }
}

struct Footing {
    ankle: Vec3,
    yaw: f32,
    pitch: f32,
}

struct Foot {
    stances: Vec<Stance>,
}

impl Foot {
    fn of(path: &Path, side: Side) -> Self {
        let offset = match side {
            Side::Left => 0.0,
            Side::Right => 0.5,
        };
        let last = path.moments.len() - 1;
        let mut spans: Vec<Range<usize>> = Vec::new();
        let mut planted_at = None;
        let mut cycle = f32::NEG_INFINITY;
        for (step, moment) in path.moments.iter().enumerate() {
            let turned = moment.phase + offset;
            let planted = turned.fract() < Stride::at(moment.speed).duty;
            match planted_at {
                None if planted && turned.floor() > cycle => {
                    planted_at = Some(step);
                    cycle = turned.floor();
                }
                Some(from) if !planted => {
                    spans.push(from..step);
                    planted_at = None;
                }
                _ => {}
            }
        }
        spans.push(planted_at.unwrap_or(last)..last);
        Self {
            stances: spans
                .into_iter()
                .filter(|steps| !steps.is_empty())
                .map(|steps| Stance::of(path, side, steps))
                .collect(),
        }
    }

    fn at(&self, step: usize) -> Footing {
        let started = self
            .stances
            .partition_point(|stance| stance.steps.start <= step);
        let Some(stance) = started.checked_sub(1).map(|index| &self.stances[index]) else {
            return self.stances[0].footing(self.stances[0].steps.start);
        };
        match self.stances.get(started) {
            Some(landing) if step >= stance.steps.end => stance.swing_to(landing, step),
            _ => stance.footing(step),
        }
    }
}

struct Carriage {
    stride: Stride,
    ground: Vec3,
    yaw: f32,
    turn: Quat,
    seconds: f32,
    beat: f32,
    twist: f32,
    lean: f32,
    roll: f32,
}

struct Pose {
    hips: Vec3,
    turns: [Quat; Mannequin::BONES],
}

struct Gait {
    path: Path,
    left: Foot,
    right: Foot,
    heights: Vec<f32>,
}

impl Gait {
    fn of(routine: &Routine) -> Self {
        let path = Path::of(routine);
        let mut gait = Self {
            left: Foot::of(&path, Side::Left),
            right: Foot::of(&path, Side::Right),
            heights: Vec::new(),
            path,
        };
        let steps = gait.path.moments.len();
        let reached: Vec<f32> = (0..steps).map(|step| gait.reached_height(step)).collect();
        gait.heights = (0..steps)
            .map(|step| {
                let around =
                    &reached[step.saturating_sub(SMOOTHED)..(step + SMOOTHED + 1).min(steps)];
                around.iter().sum::<f32>() / around.len() as f32
            })
            .collect();
        gait
    }

    fn foot(&self, side: Side) -> &Foot {
        match side {
            Side::Left => &self.left,
            Side::Right => &self.right,
        }
    }

    fn carriage(&self, step: usize) -> Carriage {
        let moment = &self.path.moments[step];
        let stride = Stride::at(moment.speed);
        let seconds = (step as f32 - MARGIN as f32) * STEP;
        let beat = (TAU * moment.phase).cos();
        let sway = SWAY * stride.walking() * (TAU * (moment.phase - 0.5 * stride.duty)).cos()
            + IDLE_SWAY * (1.0 - stride.moving) * (TAU * 0.15 * seconds).sin();
        let twist = -mix(TWIST_WALK, TWIST_RUN, stride.running) * stride.moving * beat;
        let thrust = self
            .path
            .rate(step, |moment| moment.speed)
            .clamp(-MOST_THRUST, MOST_THRUST);
        let lean = 0.02 + 0.03 * stride.moving + 0.08 * stride.running + 0.02 * thrust;
        let turning = self.path.rate(step, |moment| moment.yaw);
        let roll = -0.6 * (turning * moment.speed / GRAVITY).atan();
        let heading = Quat::from_rotation_y(moment.yaw);
        Carriage {
            ground: moment.place + heading * Vec3::X * sway,
            yaw: moment.yaw,
            turn: heading
                * Quat::from_rotation_y(twist)
                * Quat::from_rotation_x(PELVIS_SHARE * lean)
                * Quat::from_rotation_z(0.5 * roll),
            stride,
            seconds,
            beat,
            twist,
            lean,
            roll,
        }
    }

    fn reached_height(&self, step: usize) -> f32 {
        let carriage = self.carriage(step);
        let stride = &carriage.stride;
        let phase = self.path.moments[step].phase;
        let bounce = (2.0 * TAU * (phase - 0.5 * stride.duty)).cos();
        let wanted = HIPS_HEIGHT
            - (0.008 + 0.012 * stride.moving + 0.05 * stride.running)
            - RUN_BOUNCE * stride.running * bounce;
        Side::BOTH.iter().fold(wanted, |height, side| {
            let hip = carriage.ground + carriage.turn * Vec3::X * (side.sign() * HIP.x);
            let ankle = self.foot(*side).at(step).ankle;
            let across = (ankle - hip).with_y(0.0).length();
            let reach = (REACH * REACH - across * across)
                .max(LEAST_REACH * LEAST_REACH)
                .sqrt();
            height.min(ankle.y + reach - HIP.y)
        })
    }

    fn pose(&self, step: usize) -> Pose {
        let carriage = self.carriage(step);
        let mut pose = Pose {
            hips: carriage.ground.with_y(self.heights[step]),
            turns: [Quat::IDENTITY; Mannequin::BONES],
        };
        pose.turns[HIPS] = carriage.turn;
        self.pose_trunk(&carriage, &mut pose);
        for side in Side::BOTH {
            self.pose_leg(side, step, &carriage, &mut pose);
            self.pose_arm(side, &carriage, &mut pose);
        }
        pose
    }

    fn pose_trunk(&self, carriage: &Carriage, pose: &mut Pose) {
        let upper = (1.0 - PELVIS_SHARE) * carriage.lean;
        let breath =
            IDLE_BREATH * (1.0 - carriage.stride.moving) * (TAU * 0.25 * carriage.seconds).sin();
        pose.turns[SPINE] = Quat::from_rotation_y(-0.7 * carriage.twist)
            * Quat::from_rotation_x(0.4 * upper)
            * Quat::from_rotation_z(0.5 * carriage.roll);
        pose.turns[CHEST] = Quat::from_rotation_y(-0.8 * carriage.twist)
            * Quat::from_rotation_x(0.6 * upper + breath);
        pose.turns[NECK] = Quat::from_rotation_x(-0.7 * carriage.lean);
    }

    fn pose_leg(&self, side: Side, step: usize, carriage: &Carriage, pose: &mut Pose) {
        let footing = self.foot(side).at(step);
        let hip = pose.hips + carriage.turn * Vec3::new(side.sign() * HIP.x, HIP.y, 0.0);
        let knee = hip - Vec3::Y * THIGH;
        let straight = Quat::from_rotation_y(0.5 * (carriage.yaw + footing.yaw));
        let solved = TwoBoneChain {
            root: hip,
            mid: knee,
            tip: knee - Vec3::Y * SHIN,
            hinge: None,
        }
        .solve(footing.ankle, Some(knee + straight * Vec3::Z), 0.0);
        let thigh = solved.root * straight;
        let shin = solved.mid * straight;
        let foot = Quat::from_rotation_y(footing.yaw) * Quat::from_rotation_x(footing.pitch);
        pose.turns[side.upper_leg()] = carriage.turn.inverse() * thigh;
        pose.turns[side.lower_leg()] = thigh.inverse() * shin;
        pose.turns[side.foot()] = shin.inverse() * foot;
        pose.turns[side.toe()] = Quat::from_rotation_x(-footing.pitch.max(0.0));
    }

    fn pose_arm(&self, side: Side, carriage: &Carriage, pose: &mut Pose) {
        let stride = &carriage.stride;
        let swing = side.sign() * (0.3 * stride.moving + 0.3 * stride.running) * carriage.beat;
        let bend = 0.15 + 0.2 * stride.moving + 1.1 * stride.running;
        pose.turns[side.upper_arm()] =
            Quat::from_rotation_z(side.sign() * 0.08) * Quat::from_rotation_x(swing);
        pose.turns[side.lower_arm()] = Quat::from_rotation_x(-bend);
    }
}
