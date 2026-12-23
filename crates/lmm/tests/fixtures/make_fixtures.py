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


if __name__ == "__main__":
    main()
