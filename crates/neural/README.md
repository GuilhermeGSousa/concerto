# concerto-neural

Neural networks as assets. A `Network` is loaded from a `.gasset` and run on
the CPU, natively and on the web, on one input vector at a time.

```rust
let network = Network::from_onnx(std::fs::read("policy.onnx")?)?;
let mut output = vec![0.0; network.output_width()];
network.run(&input, &mut output)?;
```

- **The file.** The payload is the bytes of an ONNX file with one input and
  one output, both `[batch, width]` values of `f32`. The batch axis may be
  symbolic; the widths must be known.
- **A `Network` can always run.** Decoding one builds it, and bytes that hold
  no network fail to decode, so there is no unloaded state to check for. A
  native load decodes on the task pool. On the web it blocks a frame.
- **`run`** takes `input_width()` values and fills `output_width()`. It keeps
  nothing between calls, so many callers may run one network at once.
- **`NeuralPlugin`** registers the asset.

The networks learned motion matching trains are all this has to run today:
fully connected layers with their normalisation in the file. The runtime is
`tract`, which stays private to this crate so that it can be replaced here
alone. It keeps the ONNX bytes in memory beside the built network, so that a
`Network` can be saved.

A game reaches the crate as `concerto::neural`, under the root crate's
`learned-motion-matching` feature.

## Dense layers

A network whose file is a chain of fully connected layers also gives them as
plain arrays, for code that runs the network itself, such as a compute shader.

```rust
match network.dense() {
    Ok(dense) => dense.run(&input, &mut output)?,
    Err(reason) => warn!("the network is not a chain of dense layers: {reason}"),
}
```

- **What a `DenseNetwork` computes.** `(input - input_offset) * input_scale`,
  then each `DenseLayer` of `layers` on what the one before it gives:
  `activation(weights · input + bias)`. `weights` is row-major, a row of
  `inputs` values for each of the `outputs`, and the activation is `Relu` or
  `Identity`. `Relu` gives 0 for a sum below 0 and keeps any other, so a value
  that is not a number reaches the output. `DenseNetwork::run` computes it on
  the CPU. It agrees with `Network::run` to rounding, not bit for bit.
- **What `dense()` accepts.** The chain learned motion matching's `train.py`
  writes and nothing else, in this order:
  - an optional input scaling, `Sub` then `Div`, each by a constant of the
    input's width;
  - `Gemm` then `Relu` for each hidden layer, and a last `Gemm`;
  - an optional output scaling, `Mul` then `Add`, each by a constant of the
    output's width.

  Each operator reads the one before it. Each `Gemm` takes its weights, a row
  for each output, and its bias as constants, with `alpha` and `beta` of 1,
  `transA` of 0 and `transB` of 1. A `Gemm` that leaves `transB` out is
  refused, since ONNX then reads it as 0.
- **Any other file still runs as a `Network`.** `dense()` gives a `NotDense`
  for it, whose text names the operator or the attribute that does not fit:
  "the operator Tanh where Relu, Mul or the end of the chain is expected".
- **Scaling.** `input_scale` is the reciprocal of what the file divides by. A
  file that scales no input gives offsets of 0 and scales of 1. The input
  scaling stays apart from the first layer because the training divides by
  deviations as small as `1e-5`, and folding that into the weights loses
  precision in `f32`. The output scaling is folded into the last layer.
- **Nothing more is stored.** The layers are read from the ONNX bytes each
  time a `Network` is built, so a `.gasset` holds what it held before.
