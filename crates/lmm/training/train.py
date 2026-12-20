import json
import random
import sys
from dataclasses import dataclass, fields
from pathlib import Path

MISSING_PACKAGE = 3
FAILED = 1

try:
    import numpy
    import onnx
    import torch
    from onnx import TensorProto, helper, numpy_helper
except ImportError as error:
    print(
        f"train.py needs the Python package '{error.name}', which is not installed; "
        "run: pip install -r requirements.txt",
        file=sys.stderr,
    )
    sys.exit(MISSING_PACKAGE)

TRAINING_VERSION = 1
OPSET = 17

HIDDEN_WIDTH = 512
COMPRESSOR_HIDDEN_LAYERS = 4
DECOMPRESSOR_HIDDEN_LAYERS = 1
STEPPER_HIDDEN_LAYERS = 2
PROJECTOR_HIDDEN_LAYERS = 4

BATCH = 32
LEARNING_RATE = 0.001
LEARNING_RATE_DECAY = 0.99
DECAY_EVERY = 1000
REPORT_EVERY = 1000
LATENT_BATCH = 4096

AUTOENCODER_WINDOW = 2
STEPPER_WINDOW = 20

SMALLEST_DEVIATION = 1.0e-5
SMALLEST_LENGTH = 1.0e-8

LOCAL_WEIGHTS = {
    "translations": 75.0,
    "columns": 10.0,
    "linear_velocities": 10.0,
    "angular_velocities": 1.25,
    "root_velocity": 2.0,
    "root_angular_velocity": 2.0,
}
CHARACTER_WEIGHTS = {
    "positions": 15.0,
    "columns": 2.0,
    "linear_velocities": 2.0,
    "angular_velocities": 0.75,
}
LOCAL_RATE_WEIGHTS = {"translations": 10.0, "columns": 1.75}
CHARACTER_RATE_WEIGHTS = {"positions": 2.0, "columns": 0.75}
LATENT_SQUARED_WEIGHT = 0.1
LATENT_ABSOLUTE_WEIGHT = 0.1
LATENT_RATE_WEIGHT = 0.01

STEPPER_FEATURE_WEIGHT = 2.0
STEPPER_LATENT_WEIGHT = 7.5
STEPPER_FEATURE_RATE_WEIGHT = 0.2
STEPPER_LATENT_RATE_WEIGHT = 0.5

PROJECTOR_FEATURE_WEIGHT = 1.0
PROJECTOR_LATENT_WEIGHT = 5.0
PROJECTOR_DISTANCE_WEIGHT = 0.3

ACTIVATIONS = {"Relu": torch.relu, "Elu": torch.nn.functional.elu}


class TrainingFailed(Exception):
    pass


def unit(vectors):
    return vectors / vectors.norm(dim=-1, keepdim=True).clamp_min(SMALLEST_LENGTH)


def turned(rotations, vectors):
    return (rotations @ vectors.unsqueeze(-1)).squeeze(-1)


def matrices_from_quaternions(quaternions):
    x, y, z, w = unit(quaternions).unbind(dim=-1)
    rows = [
        1.0 - 2.0 * (y * y + z * z),
        2.0 * (x * y - z * w),
        2.0 * (x * z + y * w),
        2.0 * (x * y + z * w),
        1.0 - 2.0 * (x * x + z * z),
        2.0 * (y * z - x * w),
        2.0 * (x * z - y * w),
        2.0 * (y * z + x * w),
        1.0 - 2.0 * (x * x + y * y),
    ]
    return torch.stack(rows, dim=-1).unflatten(-1, (3, 3))


def first_two_columns(matrices):
    return torch.cat([matrices[..., 0], matrices[..., 1]], dim=-1)


def matrices_from_columns(columns):
    first = unit(columns[..., 0:3])
    third = unit(torch.linalg.cross(first, columns[..., 3:6], dim=-1))
    second = torch.linalg.cross(third, first, dim=-1)
    return torch.stack([first, second, third], dim=-1)


def window_rate(values, seconds_per_frame):
    return (values[:, 1:] - values[:, :-1]) / seconds_per_frame


def weighted_error(truth, predicted, weights):
    return sum(
        weight * (getattr(truth, part) - getattr(predicted, part)).abs().mean()
        for part, weight in weights.items()
    )


def weighted_rate_error(truth, predicted, weights, seconds_per_frame):
    return sum(
        weight
        * window_rate(getattr(truth, part) - getattr(predicted, part), seconds_per_frame)
        .abs()
        .mean()
        for part, weight in weights.items()
    )


class Parts:
    def at(self, frames):
        return type(self)(*(getattr(self, field.name)[frames] for field in fields(self)))


@dataclass
class CharacterPose(Parts):
    positions: torch.Tensor
    columns: torch.Tensor
    linear_velocities: torch.Tensor
    angular_velocities: torch.Tensor

    def flat_parts(self):
        return [getattr(self, field.name).flatten(start_dim=-2) for field in fields(self)]


@dataclass
class Pose(Parts):
    translations: torch.Tensor
    columns: torch.Tensor
    linear_velocities: torch.Tensor
    angular_velocities: torch.Tensor
    root_velocity: torch.Tensor
    root_angular_velocity: torch.Tensor

    @classmethod
    def from_arrays(cls, arrays, bones):
        def per_bone(name):
            return arrays[name].unflatten(-1, (bones, -1))

        return cls(
            per_bone("translations"),
            first_two_columns(matrices_from_quaternions(per_bone("rotations"))),
            per_bone("linear_velocities"),
            per_bone("angular_velocities"),
            arrays["root_velocity"],
            arrays["root_angular_velocity"],
        )

    @classmethod
    def from_vector(cls, vector, bones):
        def per_bone(first, width):
            values = vector[..., first * bones : (first + width) * bones]
            return values.unflatten(-1, (bones, width))

        root = 15 * bones
        return cls(
            per_bone(0, 3),
            per_bone(3, 6),
            per_bone(9, 3),
            per_bone(12, 3),
            vector[..., root : root + 3],
            vector[..., root + 3 : root + 6],
        )

    def flat_parts(self):
        return [
            self.translations.flatten(start_dim=-2),
            self.columns.flatten(start_dim=-2),
            self.linear_velocities.flatten(start_dim=-2),
            self.angular_velocities.flatten(start_dim=-2),
            self.root_velocity,
            self.root_angular_velocity,
        ]

    def vector(self):
        return torch.cat(self.flat_parts(), dim=-1)

    def in_character_space(self, parents):
        local_rotations = matrices_from_columns(self.columns)
        positions, rotations, linear, angular = [], [], [], []
        for bone, parent in enumerate(parents):
            translation = self.translations[..., bone, :]
            rotation = local_rotations[..., bone, :, :]
            linear_velocity = self.linear_velocities[..., bone, :]
            angular_velocity = self.angular_velocities[..., bone, :]
            if parent >= 0:
                offset = turned(rotations[parent], translation)
                translation = positions[parent] + offset
                rotation = rotations[parent] @ rotation
                linear_velocity = (
                    linear[parent]
                    + turned(rotations[parent], linear_velocity)
                    + torch.linalg.cross(angular[parent], offset, dim=-1)
                )
                angular_velocity = angular[parent] + turned(rotations[parent], angular_velocity)
            positions.append(translation)
            rotations.append(rotation)
            linear.append(linear_velocity)
            angular.append(angular_velocity)
        return CharacterPose(
            torch.stack(positions, dim=-2),
            first_two_columns(torch.stack(rotations, dim=-3)),
            torch.stack(linear, dim=-2),
            torch.stack(angular, dim=-2),
        )


def deviation_or_one(deviation):
    return torch.where(deviation > SMALLEST_DEVIATION, deviation, torch.ones_like(deviation))


@dataclass
class Scaling:
    mean: torch.Tensor
    deviation: torch.Tensor

    @classmethod
    def per_dimension(cls, rows):
        mean = rows.mean(dim=0)
        return cls(mean, deviation_or_one((rows - mean).square().mean(dim=0).sqrt()))

    @classmethod
    def pooled(cls, parts):
        means = [part.mean(dim=0) for part in parts]
        deviations = [
            deviation_or_one((part - mean).square().mean().sqrt()).expand_as(mean)
            for part, mean in zip(parts, means)
        ]
        return cls(torch.cat(means), torch.cat(deviations))


class OnnxChain:
    def __init__(self):
        self.nodes = []
        self.constants = []

    def append(self, operator, *constants, **attributes):
        names = []
        for values in constants:
            names.append(f"constant_{len(self.constants)}")
            array = values.detach().cpu().numpy().astype(numpy.float32)
            self.constants.append(numpy_helper.from_array(array, names[-1]))
        source = self.nodes[-1].output[0] if self.nodes else "input"
        result = f"value_{len(self.nodes)}"
        self.nodes.append(helper.make_node(operator, [source, *names], [result], **attributes))

    def write(self, path, input_width, output_width):
        self.nodes[-1].output[0] = "output"
        graph = helper.make_graph(
            self.nodes,
            path.stem,
            [helper.make_tensor_value_info("input", TensorProto.FLOAT, ["batch", input_width])],
            [helper.make_tensor_value_info("output", TensorProto.FLOAT, ["batch", output_width])],
            self.constants,
        )
        model = helper.make_model(graph, opset_imports=[helper.make_opsetid("", OPSET)])
        onnx.checker.check_model(model)
        onnx.save(model, path)


class Network(torch.nn.Module):
    def __init__(
        self,
        inputs,
        hidden_layers,
        outputs,
        activation,
        input_scaling=None,
        output_scaling=None,
    ):
        super().__init__()
        widths = [inputs] + [HIDDEN_WIDTH] * hidden_layers + [outputs]
        self.layers = torch.nn.ModuleList(
            torch.nn.Linear(width, next_width) for width, next_width in zip(widths, widths[1:])
        )
        self.activation = activation
        self.input_scaling = input_scaling
        self.output_scaling = output_scaling

    def forward(self, values):
        if self.input_scaling is not None:
            values = (values - self.input_scaling.mean) / self.input_scaling.deviation
        for layer in self.layers[:-1]:
            values = ACTIVATIONS[self.activation](layer(values))
        values = self.layers[-1](values)
        if self.output_scaling is not None:
            values = values * self.output_scaling.deviation + self.output_scaling.mean
        return values

    def write_onnx(self, path):
        chain = OnnxChain()
        if self.input_scaling is not None:
            chain.append("Sub", self.input_scaling.mean)
            chain.append("Div", self.input_scaling.deviation)
        for layer in self.layers[:-1]:
            chain.append("Gemm", layer.weight, layer.bias, transB=1)
            chain.append(self.activation)
        chain.append("Gemm", self.layers[-1].weight, self.layers[-1].bias, transB=1)
        if self.output_scaling is not None:
            chain.append("Mul", self.output_scaling.deviation)
            chain.append("Add", self.output_scaling.mean)
        chain.write(path, self.layers[0].in_features, self.layers[-1].out_features)


class Dataset:
    def __init__(self, directory, manifest, device):
        self.device = device
        self.frames = manifest["frames"]
        self.bones = manifest["bones"]
        self.parents = manifest["parents"]
        self.spans = manifest["spans"]
        self.seconds_per_frame = 1.0 / manifest["rate"]
        arrays = self.read_arrays(directory / "dataset.bin", manifest["arrays"])
        self.features = arrays["features"]
        self.pose = Pose.from_arrays(arrays, self.bones)
        self.character = self.pose.in_character_space(self.parents)

    def read_arrays(self, path, shapes):
        values = numpy.fromfile(path, dtype="<f4").astype(numpy.float32)
        expected = self.frames * sum(shape["width"] for shape in shapes)
        if values.size != expected:
            raise TrainingFailed(
                f"'{path}' holds {values.size} values where its manifest lists {expected}"
            )
        arrays = {}
        first = 0
        for shape in shapes:
            size = self.frames * shape["width"]
            rows = values[first : first + size].reshape(self.frames, shape["width"])
            arrays[shape["name"]] = torch.from_numpy(rows).to(self.device)
            first += size
        return arrays


class Windows:
    def __init__(self, dataset, length, training):
        fitting = [span for span in dataset.spans if span["end"] - span["start"] >= length]
        skipped = len(dataset.spans) - len(fitting)
        if skipped:
            print(
                f"{training}: {skipped} of {len(dataset.spans)} spans are shorter than "
                f"a window of {length} frames and are left out",
                flush=True,
            )
        if not fitting:
            raise TrainingFailed(
                f"no span holds the {length} consecutive frames the {training} trains on"
            )
        self.starts = torch.cat(
            [
                torch.arange(span["start"], span["end"] - length + 1, device=dataset.device)
                for span in fitting
            ]
        )
        self.offsets = torch.arange(length, device=dataset.device)

    def sample(self):
        chosen = torch.randint(len(self.starts), (BATCH,), device=self.starts.device)
        return self.starts[chosen, None] + self.offsets


class Autoencoder:
    def __init__(self, dataset, latent_dims):
        self.dataset = dataset
        local, character = dataset.pose, dataset.character
        self.poses = torch.cat(local.flat_parts() + character.flat_parts(), dim=-1)
        self.compressor = Network(
            self.poses.shape[-1],
            COMPRESSOR_HIDDEN_LAYERS,
            latent_dims,
            "Elu",
            input_scaling=Scaling.pooled(local.flat_parts() + character.flat_parts()),
        ).to(dataset.device)
        pose_vectors = local.vector()
        self.decompressor = Network(
            dataset.features.shape[-1] + latent_dims,
            DECOMPRESSOR_HIDDEN_LAYERS,
            pose_vectors.shape[-1],
            "Relu",
            output_scaling=Scaling.per_dimension(pose_vectors),
        ).to(dataset.device)
        self.windows = Windows(dataset, AUTOENCODER_WINDOW, "decompressor")

    def losses(self):
        dataset = self.dataset
        seconds_per_frame = dataset.seconds_per_frame
        frames = self.windows.sample()
        latent = self.compressor(self.poses[frames])
        state = torch.cat([dataset.features[frames], latent], dim=-1)
        predicted = Pose.from_vector(self.decompressor(state), dataset.bones)
        predicted_character = predicted.in_character_space(dataset.parents)
        truth = dataset.pose.at(frames)
        truth_character = dataset.character.at(frames)
        return {
            "local": weighted_error(truth, predicted, LOCAL_WEIGHTS),
            "character": weighted_error(truth_character, predicted_character, CHARACTER_WEIGHTS),
            "local rate": weighted_rate_error(
                truth, predicted, LOCAL_RATE_WEIGHTS, seconds_per_frame
            ),
            "character rate": weighted_rate_error(
                truth_character, predicted_character, CHARACTER_RATE_WEIGHTS, seconds_per_frame
            ),
            "latent": LATENT_SQUARED_WEIGHT * latent.square().mean()
            + LATENT_ABSOLUTE_WEIGHT * latent.abs().mean()
            + LATENT_RATE_WEIGHT * window_rate(latent, seconds_per_frame).abs().mean(),
        }

    def latent(self):
        with torch.no_grad():
            return torch.cat([self.compressor(rows) for rows in self.poses.split(LATENT_BATCH)])


class Stepper:
    def __init__(self, dataset, states):
        self.states = states
        self.features = dataset.features.shape[-1]
        self.seconds_per_frame = dataset.seconds_per_frame
        self.windows = Windows(dataset, STEPPER_WINDOW, "stepper")
        consecutive = Windows(dataset, 2, "stepper's rates").starts
        rates = (states[consecutive + 1] - states[consecutive]) / self.seconds_per_frame
        self.network = Network(
            states.shape[-1],
            STEPPER_HIDDEN_LAYERS,
            states.shape[-1],
            "Relu",
            input_scaling=Scaling.per_dimension(states),
            output_scaling=Scaling.per_dimension(rates),
        ).to(dataset.device)

    def rollout(self, start):
        states = [start]
        for _ in range(1, STEPPER_WINDOW):
            states.append(states[-1] + self.seconds_per_frame * self.network(states[-1]))
        return torch.stack(states, dim=1)

    def losses(self):
        truth = self.states[self.windows.sample()]
        error = truth - self.rollout(truth[:, 0])
        rate_error = window_rate(error, self.seconds_per_frame)
        features = self.features
        return {
            "features": STEPPER_FEATURE_WEIGHT * error[..., :features].abs().mean(),
            "latent": STEPPER_LATENT_WEIGHT * error[..., features:].abs().mean(),
            "features rate": STEPPER_FEATURE_RATE_WEIGHT
            * rate_error[..., :features].abs().mean(),
            "latent rate": STEPPER_LATENT_RATE_WEIGHT * rate_error[..., features:].abs().mean(),
        }


class Projector:
    def __init__(self, dataset, states):
        self.states = states
        self.features = dataset.features
        self.network = Network(
            self.features.shape[-1],
            PROJECTOR_HIDDEN_LAYERS,
            states.shape[-1],
            "Relu",
            input_scaling=Scaling.per_dimension(self.features),
            output_scaling=Scaling.per_dimension(states),
        ).to(dataset.device)

    def noisy_queries(self):
        device = self.features.device
        frames = torch.randint(len(self.features), (BATCH,), device=device)
        strength = torch.rand((BATCH, 1), device=device)
        noise = torch.randn((BATCH, self.features.shape[-1]), device=device)
        return self.features[frames] + strength * noise

    def losses(self):
        width = self.features.shape[-1]
        queries = self.noisy_queries()
        nearest = self.states[torch.cdist(queries, self.features).argmin(dim=1)]
        predicted = self.network(queries)
        nearest_distance = (queries - nearest[:, :width]).norm(dim=-1)
        predicted_distance = (queries - predicted[:, :width]).norm(dim=-1)
        error = (nearest - predicted).abs()
        return {
            "features": PROJECTOR_FEATURE_WEIGHT * error[:, :width].mean(),
            "latent": PROJECTOR_LATENT_WEIGHT * error[:, width:].mean(),
            "distance": PROJECTOR_DISTANCE_WEIGHT
            * (nearest_distance - predicted_distance).abs().mean(),
        }


class LossAverage:
    def __init__(self):
        self.sums = {}
        self.count = 0

    def add(self, terms):
        for term, value in terms.items():
            self.sums[term] = self.sums.get(term, 0.0) + value.detach()
        self.count += 1

    def take_line(self):
        means = {term: float(total) / self.count for term, total in self.sums.items()}
        self.sums, self.count = {}, 0
        terms = ", ".join(f"{term} {mean:.5f}" for term, mean in means.items())
        return f"loss {sum(means.values()):.5f} ({terms})"


def optimise(training, networks, iterations, losses):
    parameters = [parameter for network in networks for parameter in network.parameters()]
    optimiser = torch.optim.RAdam(parameters, lr=LEARNING_RATE)
    decay = torch.optim.lr_scheduler.ExponentialLR(optimiser, gamma=LEARNING_RATE_DECAY)
    average = LossAverage()
    for iteration in range(1, iterations + 1):
        terms = losses()
        loss = sum(terms.values())
        if not torch.isfinite(loss):
            raise TrainingFailed(f"the {training}'s loss is not finite at iteration {iteration}")
        optimiser.zero_grad()
        loss.backward()
        optimiser.step()
        average.add(terms)
        if iteration % DECAY_EVERY == 0:
            decay.step()
        if iteration == iterations:
            print(f"{training} final {average.take_line()}", flush=True)
        elif iteration % REPORT_EVERY == 0:
            print(f"{training} {iteration}/{iterations} {average.take_line()}", flush=True)


def seed_everything(seed):
    random.seed(seed)
    numpy.random.seed(seed % 2**32)
    torch.manual_seed(seed)


def read_manifest(directory):
    manifest = json.loads((directory / "manifest.json").read_text(encoding="utf-8"))
    if manifest["version"] != TRAINING_VERSION:
        raise TrainingFailed(
            f"'{directory}' was exported as training version {manifest['version']} "
            f"where this script trains version {TRAINING_VERSION}"
        )
    return manifest


def train(directory):
    manifest = read_manifest(directory)
    settings = manifest["settings"]
    iterations = settings["iterations"]
    seed_everything(settings["seed"])
    device = torch.device("cuda" if torch.cuda.is_available() else "cpu")
    dataset = Dataset(directory, manifest, device)
    print(
        f"training {directory.name} on {device}: {dataset.frames} frames, {dataset.bones} bones, "
        f"{dataset.features.shape[-1]} features, {settings['latent_dims']} latent dimensions, "
        f"{iterations} iterations for each of 3 trainings",
        flush=True,
    )

    autoencoder = Autoencoder(dataset, settings["latent_dims"])
    optimise(
        "decompressor",
        [autoencoder.compressor, autoencoder.decompressor],
        iterations,
        autoencoder.losses,
    )
    latent = autoencoder.latent()
    autoencoder.decompressor.write_onnx(directory / "decompressor.onnx")
    latent.cpu().numpy().astype("<f4").tofile(directory / "latent.bin")
    states = torch.cat([dataset.features, latent], dim=-1)

    stepper = Stepper(dataset, states)
    optimise("stepper", [stepper.network], iterations, stepper.losses)
    stepper.network.write_onnx(directory / "stepper.onnx")

    projector = Projector(dataset, states)
    optimise("projector", [projector.network], iterations, projector.losses)
    projector.network.write_onnx(directory / "projector.onnx")
    print(
        f"wrote decompressor.onnx, stepper.onnx, projector.onnx and latent.bin to '{directory}'",
        flush=True,
    )


def main(arguments):
    if len(arguments) != 1:
        print("usage: train.py <model directory>", file=sys.stderr)
        return FAILED
    try:
        train(Path(arguments[0]))
    except TrainingFailed as failure:
        print(f"train.py failed: {failure}", file=sys.stderr)
        return FAILED
    return 0


if __name__ == "__main__":
    sys.exit(main(sys.argv[1:]))
