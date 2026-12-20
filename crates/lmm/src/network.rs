use std::io::Cursor;
use std::sync::Arc;

use anyhow::{ensure, Context};
use tract_onnx::prelude::*;

/// One ONNX network, built to run on a single input vector at a time.
///
/// The network takes one `[1, input_width]` tensor of `f32` and gives one `[1, output_width]`
/// tensor of `f32`. It keeps nothing between runs, so any number of callers may run one
/// `Network` at once.
pub struct Network {
    plan: Arc<TypedSimplePlan>,
    input_width: usize,
    output_width: usize,
}

impl Network {
    /// Builds a network from the bytes of an ONNX file, for inputs of `input_width` values.
    ///
    /// The file's batch axis may be symbolic; it is fixed to one. The output width is read from
    /// the model once that has resolved its shapes.
    ///
    /// # Errors
    ///
    /// Returns an error when `bytes` is not an ONNX model that `tract` can load and optimise,
    /// when the model does not have exactly one input and one output, when its input does not
    /// take `[1, input_width]` values of `f32`, or when its output is not `[1, width]` values of
    /// `f32` for a known `width`.
    pub fn from_onnx(bytes: &[u8], input_width: usize) -> anyhow::Result<Self> {
        let model = tract_onnx::onnx().model_for_read(&mut Cursor::new(bytes))?;
        let inputs = model.input_outlets()?.len();
        ensure!(
            inputs == 1,
            "the network has {inputs} inputs where one is expected"
        );
        let plan = model
            .with_input_fact(0, f32::fact([1, input_width]).into())?
            .into_optimized()?
            .into_runnable()?;
        let outputs = plan.model().output_outlets()?.len();
        ensure!(
            outputs == 1,
            "the network has {outputs} outputs where one is expected"
        );
        let fact = plan.model().output_fact(0)?;
        ensure!(
            fact.datum_type == f32::datum_type(),
            "the network's output is {:?} where f32 is expected",
            fact.datum_type
        );
        let output_width = match fact.shape.as_concrete() {
            Some(&[1, width]) => width,
            _ => anyhow::bail!(
                "the network's output shape is {:?} where [1, width] is expected",
                fact.shape
            ),
        };
        Ok(Self {
            plan,
            input_width,
            output_width,
        })
    }

    /// Returns the number of values [`run`](Self::run) takes.
    pub fn input_width(&self) -> usize {
        self.input_width
    }

    /// Returns the number of values [`run`](Self::run) gives.
    pub fn output_width(&self) -> usize {
        self.output_width
    }

    /// Runs the network on `input` and writes its result into `output`.
    ///
    /// # Errors
    ///
    /// Returns an error when `input` is not [`input_width`](Self::input_width) values long, when
    /// `output` is not [`output_width`](Self::output_width) values long, or when `tract` fails to
    /// run the network. `output` is left as it was in each case.
    pub fn run(&self, input: &[f32], output: &mut [f32]) -> anyhow::Result<()> {
        ensure!(
            input.len() == self.input_width,
            "the network takes {} values and was given {}",
            self.input_width,
            input.len()
        );
        ensure!(
            output.len() == self.output_width,
            "the network gives {} values and was given room for {}",
            self.output_width,
            output.len()
        );
        let tensor = tract_ndarray::Array2::from_shape_vec((1, self.input_width), input.to_vec())?
            .into_tensor();
        let results = self.plan.run(tvec!(tensor.into()))?;
        let result = results.first().context("the network gave no output")?;
        let values = result.to_plain_array_view::<f32>()?;
        ensure!(
            values.len() == output.len(),
            "the network gave {} values where {} are expected",
            values.len(),
            output.len()
        );
        for (slot, value) in output.iter_mut().zip(values.iter()) {
            *slot = *value;
        }
        Ok(())
    }
}
