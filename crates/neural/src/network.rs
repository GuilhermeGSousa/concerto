use std::io::Cursor;
use std::sync::Arc;

use anyhow::{ensure, Context};
use concerto_foundation::assets::{Asset, LoadableAsset};
use serde::{de::Error, Deserialize, Deserializer, Serialize, Serializer};
use tract_onnx::{prelude::*, tract_hir::infer::Factoid};

use crate::dense::{DenseNetwork, NotDense};

/// A neural network that runs on one input vector at a time.
///
/// It is an asset, stored as the bytes of an ONNX file. Decoding one builds it, so every
/// `Network` can run, and bytes that hold no network do not decode.
///
/// The network takes one `[1, input_width]` tensor of `f32` and gives one `[1, output_width]`
/// tensor of `f32`. It keeps nothing between runs, so any number of callers may run one
/// `Network` at once.
pub struct Network {
    onnx: Vec<u8>,
    plan: Arc<TypedSimplePlan>,
    input_width: usize,
    output_width: usize,
    dense: Result<DenseNetwork, NotDense>,
}

impl Network {
    /// Builds a network from the bytes of an ONNX file.
    ///
    /// The file's batch axis may be symbolic; it is fixed to one. The input width is the one the
    /// file declares, and the output width is read from the model once that has resolved its
    /// shapes. The file is also read as a chain of [dense layers](Self::dense); a file that is
    /// not one still builds.
    ///
    /// # Errors
    ///
    /// Returns an error when `bytes` is not an ONNX model the runtime can load and optimise, when
    /// the model does not have exactly one input and one output, or when either is not
    /// `[batch, width]` values of `f32` for a known `width`.
    pub fn from_onnx(bytes: Vec<u8>) -> anyhow::Result<Self> {
        let reader = tract_onnx::onnx();
        let file = reader
            .proto_model_for_read(&mut Cursor::new(&bytes))
            .context("the bytes are not an ONNX file")?;
        let graph = file
            .graph
            .as_ref()
            .context("the ONNX file holds no graph")?;
        let model = reader
            .model_for_proto_model(&file)
            .context("the runtime cannot load the ONNX file")?;
        let inputs = model.input_outlets()?.len();
        ensure!(
            inputs == 1,
            "the network has {inputs} inputs where one is expected"
        );
        let input_width = Self::declared_width(model.input_fact(0)?)?;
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
        let dense = DenseNetwork::from_graph(graph, input_width);
        Ok(Self {
            onnx: bytes,
            plan,
            input_width,
            output_width,
            dense,
        })
    }

    fn declared_width(input: &InferenceFact) -> anyhow::Result<usize> {
        let datum_type = input.datum_type.concretize();
        ensure!(
            datum_type.is_none_or(|datum_type| datum_type == f32::datum_type()),
            "the network's input is {datum_type:?} where f32 is expected"
        );
        let width = (input.shape.rank().concretize() == Some(2))
            .then(|| usize::try_from(input.shape.dim(1)?.concretize()?.to_i64().ok()?).ok())
            .flatten();
        width.with_context(|| {
            format!(
                "the network's input shape is {:?} where [batch, width] with a known width is expected",
                input.shape
            )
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

    /// Returns the network as a chain of dense layers, read from its file when it was built.
    ///
    /// The chain is the one learned motion matching's training writes, in this order:
    ///
    /// - an optional input scaling, `Sub` then `Div`, each by a constant of the input's width;
    /// - `Gemm` then `Relu` for each hidden layer, and a last `Gemm`;
    /// - an optional output scaling, `Mul` then `Add`, each by a constant of the output's width.
    ///
    /// Every operator reads the one before it. Every `Gemm` takes its weights, one row for each
    /// output, and a bias as constants, with `alpha` and `beta` of 1, `transA` of 0 and `transB`
    /// of 1.
    ///
    /// # Errors
    ///
    /// Returns why the file is anything else, naming the operator or the attribute that does not
    /// fit. Such a network still [runs](Self::run).
    pub fn dense(&self) -> Result<&DenseNetwork, &NotDense> {
        self.dense.as_ref()
    }

    /// Runs the network on `input` and writes its result into `output`.
    ///
    /// # Errors
    ///
    /// Returns an error when `input` is not [`input_width`](Self::input_width) values long, when
    /// `output` is not [`output_width`](Self::output_width) values long, or when the network
    /// fails to run. `output` is left as it was in each case.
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

impl Serialize for Network {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.onnx.serialize(serializer)
    }
}

impl<'de> Deserialize<'de> for Network {
    fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        let onnx = Vec::<u8>::deserialize(deserializer)?;
        Self::from_onnx(onnx).map_err(|error| D::Error::custom(format!("{error:#}")))
    }
}

impl Asset for Network {
    fn name() -> &'static str {
        "Network"
    }
}

impl LoadableAsset for Network {}
