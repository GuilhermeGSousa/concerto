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
