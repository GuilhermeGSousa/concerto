from dataclasses import dataclass
from pathlib import Path

import numpy
import onnx
from onnx import TensorProto, helper, numpy_helper

OPSET = 17
BONES = 2
FEATURES = 5
LATENT = 2
STATE = FEATURES + LATENT
POSE = 15 * BONES + 6

TRANSLATIONS = 0
ROTATIONS = 3 * BONES
ROOT_VELOCITY = 15 * BONES
ROOT_ANGULAR_VELOCITY = 15 * BONES + 3

CHILD_TRANSLATION = TRANSLATIONS + 3
ROOT_ROTATION = ROTATIONS
CHILD_ROTATION = ROTATIONS + 6

DECOMPRESSOR_WEIGHTS = {
    (CHILD_TRANSLATION + 0, FEATURES + 0): 1.0,
    (ROOT_VELOCITY + 2, FEATURES + 1): 1.0,
}
DECOMPRESSOR_BIAS = {
    CHILD_TRANSLATION + 1: 1.0,
    ROOT_ROTATION + 0: 1.0,
    ROOT_ROTATION + 4: 1.0,
    CHILD_ROTATION + 1: 1.0,
    CHILD_ROTATION + 3: -1.0,
    ROOT_ANGULAR_VELOCITY + 1: 0.5,
}

STEPPER_RATE = [0.25, -0.5, 1.0, 2.0, -1.0, 0.5, -0.25]
STEPPER_NAN_RATE = [float("nan")] * STATE

PROJECTED_LATENT = [0.5, 2.0]

WRONG_POSE = POSE - 1

NARROW_LATENT = 1
NARROW_STATE = FEATURES + NARROW_LATENT

TRAINED_SEED = 7
DECOMPRESSOR_HIDDEN = [70]
STEPPER_HIDDEN = [8, 12]
PROJECTOR_HIDDEN = [8, 8, 8, 8]
BIAS_DEVIATION = 0.25
SMALLEST_DEVIATION = 1.0e-5
STILL_LANE = STATE - 1


def dense(shape, entries):
    values = numpy.zeros(shape, dtype=numpy.float32)
    for index, value in entries.items():
        values[index] = value
    return values


def write(name, weights, bias):
    outputs, inputs = weights.shape
    graph = helper.make_graph(
        [helper.make_node("Gemm", ["input", "weights", "bias"], ["output"], transB=1)],
        name,
        [helper.make_tensor_value_info("input", TensorProto.FLOAT, ["batch", inputs])],
        [helper.make_tensor_value_info("output", TensorProto.FLOAT, ["batch", outputs])],
        [
            numpy_helper.from_array(weights, "weights"),
            numpy_helper.from_array(bias, "bias"),
        ],
    )
    model = helper.make_model(graph, opset_imports=[helper.make_opsetid("", OPSET)])
    onnx.checker.check_model(model)
    onnx.save(model, Path(__file__).parent / f"{name}.onnx")


@dataclass
class Scaling:
    mean: numpy.ndarray
    deviation: numpy.ndarray


@dataclass
class Layer:
    weights: numpy.ndarray
    bias: numpy.ndarray


def state_scaling(rng):
    mean = rng.uniform(-0.5, 0.5, STATE)
    deviation = rng.uniform(0.5, 2.0, STATE)
    mean[STILL_LANE] *= SMALLEST_DEVIATION
    deviation[STILL_LANE] = SMALLEST_DEVIATION
    return Scaling(mean, deviation)


def rate_scaling(rng):
    mean = rng.uniform(-0.05, 0.05, STATE)
    deviation = rng.uniform(0.15, 0.25, STATE)
    mean[STILL_LANE] *= SMALLEST_DEVIATION
    deviation[STILL_LANE] *= SMALLEST_DEVIATION
    return Scaling(mean, deviation)


def random_layers(rng, widths):
    return [
        Layer(
            rng.normal(0.0, numpy.sqrt(2.0 / inputs), (outputs, inputs)),
            rng.normal(0.0, BIAS_DEVIATION, outputs),
        )
        for inputs, outputs in zip(widths, widths[1:])
    ]


class OnnxChain:
    def __init__(self):
        self.nodes = []
        self.constants = []

    def append(self, operator, *constants, **attributes):
        names = []
        for values in constants:
            names.append(f"constant_{len(self.constants)}")
            array = numpy.asarray(values, dtype=numpy.float32)
            self.constants.append(numpy_helper.from_array(array, names[-1]))
        source = self.nodes[-1].output[0] if self.nodes else "input"
        result = f"value_{len(self.nodes)}"
        self.nodes.append(helper.make_node(operator, [source, *names], [result], **attributes))

    def write(self, name, input_width, output_width):
        self.nodes[-1].output[0] = "output"
        graph = helper.make_graph(
            self.nodes,
            name,
            [helper.make_tensor_value_info("input", TensorProto.FLOAT, ["batch", input_width])],
            [helper.make_tensor_value_info("output", TensorProto.FLOAT, ["batch", output_width])],
            self.constants,
        )
        model = helper.make_model(graph, opset_imports=[helper.make_opsetid("", OPSET)])
        onnx.checker.check_model(model)
        onnx.save(model, Path(__file__).parent / f"{name}.onnx")


def write_chain(name, layers, activation, input_scaling, output_scaling):
    chain = OnnxChain()
    if input_scaling is not None:
        chain.append("Sub", input_scaling.mean)
        chain.append("Div", input_scaling.deviation)
    for layer in layers[:-1]:
        chain.append("Gemm", layer.weights, layer.bias, transB=1)
        chain.append(activation)
    chain.append("Gemm", layers[-1].weights, layers[-1].bias, transB=1)
    if output_scaling is not None:
        chain.append("Mul", output_scaling.deviation)
        chain.append("Add", output_scaling.mean)
    chain.write(name, layers[0].weights.shape[1], layers[-1].weights.shape[0])


def write_trained():
    rng = numpy.random.default_rng(TRAINED_SEED)
    state = state_scaling(rng)
    rates = rate_scaling(rng)
    pose = Scaling(dense(POSE, DECOMPRESSOR_BIAS), rng.uniform(0.05, 0.15, POSE))
    features = Scaling(state.mean[:FEATURES], state.deviation[:FEATURES])
    decompressor = random_layers(rng, [STATE, *DECOMPRESSOR_HIDDEN, POSE])
    stepper = random_layers(rng, [STATE, *STEPPER_HIDDEN, STATE])
    projector = random_layers(rng, [FEATURES, *PROJECTOR_HIDDEN, STATE])
    write_chain("trained_decompressor", decompressor, "Relu", None, pose)
    write_chain("trained_stepper", stepper, "Relu", state, rates)
    write_chain("tanh_stepper", stepper, "Tanh", state, rates)
    write_chain("trained_projector", projector, "Relu", features, state)


def main():
    write(
        "decompressor",
        dense((POSE, STATE), DECOMPRESSOR_WEIGHTS),
        dense(POSE, DECOMPRESSOR_BIAS),
    )
    write(
        "stepper",
        numpy.zeros((STATE, STATE), dtype=numpy.float32),
        numpy.array(STEPPER_RATE, dtype=numpy.float32),
    )
    write(
        "stepper_nan",
        numpy.zeros((STATE, STATE), dtype=numpy.float32),
        numpy.array(STEPPER_NAN_RATE, dtype=numpy.float32),
    )
    write(
        "projector",
        numpy.eye(STATE, FEATURES, dtype=numpy.float32),
        numpy.array([0.0] * FEATURES + PROJECTED_LATENT, dtype=numpy.float32),
    )
    write(
        "projector_nan",
        numpy.zeros((STATE, FEATURES), dtype=numpy.float32),
        numpy.array([float("nan")] * STATE, dtype=numpy.float32),
    )
    write(
        "decompressor_wrong_width",
        numpy.zeros((WRONG_POSE, STATE), dtype=numpy.float32),
        numpy.zeros(WRONG_POSE, dtype=numpy.float32),
    )
    write(
        "narrow_decompressor",
        dense((POSE, NARROW_STATE), {(CHILD_TRANSLATION + 0, FEATURES + 0): 1.0}),
        dense(POSE, DECOMPRESSOR_BIAS),
    )
    write(
        "narrow_stepper",
        numpy.zeros((NARROW_STATE, NARROW_STATE), dtype=numpy.float32),
        numpy.array(STEPPER_RATE[:NARROW_STATE], dtype=numpy.float32),
    )
    write(
        "narrow_projector",
        numpy.eye(NARROW_STATE, FEATURES, dtype=numpy.float32),
        numpy.array(
            [0.0] * FEATURES + PROJECTED_LATENT[:NARROW_LATENT], dtype=numpy.float32
        ),
    )
    write_trained()


if __name__ == "__main__":
    main()
