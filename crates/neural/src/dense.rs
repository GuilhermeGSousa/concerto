use std::fmt;

use anyhow::ensure;
use tract_onnx::pb::{tensor_proto::DataType, GraphProto, NodeProto, TensorProto};

const END_OF_CHAIN: &str = "the end of the chain";

/// What a [`DenseLayer`] does to each sum it computes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Activation {
    /// Gives 0 for a sum below 0 and keeps any other, so a sum that is not a number stays one.
    Relu,
    /// Keeps the sum as it is.
    Identity,
}

impl Activation {
    fn apply(self, sum: f32) -> f32 {
        match self {
            Self::Relu if sum < 0.0 => 0.0,
            Self::Relu | Self::Identity => sum,
        }
    }
}

/// One fully connected layer of a [`DenseNetwork`].
///
/// Each output is `activation(row · input + bias)`, with its own row of the weights and its own
/// bias.
#[derive(Clone, Debug, PartialEq)]
pub struct DenseLayer {
    /// The number of values the layer takes.
    pub inputs: usize,
    /// The number of values the layer gives.
    pub outputs: usize,
    /// The weights in row-major order: a row of [`inputs`](Self::inputs) values for each of the
    /// [`outputs`](Self::outputs).
    pub weights: Vec<f32>,
    /// The value added to each output's sum, [`outputs`](Self::outputs) long.
    pub bias: Vec<f32>,
    /// What the layer does to each sum.
    pub activation: Activation,
}

impl DenseLayer {
    fn run(&self, input: &[f32]) -> anyhow::Result<Vec<f32>> {
        ensure!(
            input.len() == self.inputs,
            "a layer takes {} values and was given {}",
            self.inputs,
            input.len()
        );
        ensure!(
            self.inputs.checked_mul(self.outputs) == Some(self.weights.len())
                && self.bias.len() == self.outputs,
            "a layer of {} inputs and {} outputs holds {} weights and {} biases",
            self.inputs,
            self.outputs,
            self.weights.len(),
            self.bias.len()
        );
        let outputs = self.bias.iter().enumerate().map(|(row, bias)| {
            let weights = &self.weights[row * self.inputs..][..self.inputs];
            let products = weights
                .iter()
                .zip(input)
                .map(|(weight, value)| weight * value);
            self.activation.apply(products.sum::<f32>() + bias)
        });
        Ok(outputs.collect())
    }

    fn fold_output_scaling(&mut self, deviation: &[f32], mean: &[f32]) {
        for (row, (deviation, mean)) in deviation.iter().zip(mean).enumerate() {
            for weight in &mut self.weights[row * self.inputs..][..self.inputs] {
                *weight *= deviation;
            }
            self.bias[row] = deviation * self.bias[row] + mean;
        }
    }
}

/// A network as a chain of fully connected layers, held as plain arrays.
///
/// It scales its input to `(input - input_offset) * input_scale` and runs its
/// [`layers`](Self::layers) on that, each on what the one before it gives. Code that runs a
/// network itself, such as a compute shader, reads the arrays; [`run`](Self::run) is the same
/// computation on the CPU.
///
/// [`Network::dense`](crate::Network::dense) reads one from a network's file. The input scaling
/// stays apart from the first layer because a file may divide by a deviation as small as `1e-5`,
/// and folding that into the weights loses precision in `f32`. The file's output scaling is
/// folded into the last layer.
#[derive(Clone, Debug, PartialEq)]
pub struct DenseNetwork {
    /// The value subtracted from each input; zeros when the file scales no input.
    pub input_offset: Vec<f32>,
    /// The value each input is multiplied by once its offset is subtracted, one for each of
    /// [`input_offset`](Self::input_offset); ones when the file scales no input.
    pub input_scale: Vec<f32>,
    /// The layers in the order they run, each taking what the one before it gives.
    pub layers: Vec<DenseLayer>,
}

impl DenseNetwork {
    pub(crate) fn from_graph(graph: &GraphProto, input_width: usize) -> Result<Self, NotDense> {
        let mut chain = Chain {
            graph,
            taken: 0,
            expected: Vec::new(),
        };
        let mut network = Self {
            input_offset: vec![0.0; input_width],
            input_scale: vec![1.0; input_width],
            layers: Vec::new(),
        };
        if let Some(mean) = chain.scaling("Sub", input_width)? {
            let deviation = chain
                .scaling("Div", input_width)?
                .ok_or_else(|| chain.unexpected())?;
            network.input_offset = mean;
            network.input_scale = deviation
                .iter()
                .map(|deviation| deviation.recip())
                .collect();
        }
        let mut width = input_width;
        let mut last = loop {
            let mut layer = chain.gemm(width)?;
            width = layer.outputs;
            if chain.take("Relu")?.is_none() {
                break layer;
            }
            layer.activation = Activation::Relu;
            network.layers.push(layer);
        };
        if let Some(deviation) = chain.scaling("Mul", width)? {
            let mean = chain
                .scaling("Add", width)?
                .ok_or_else(|| chain.unexpected())?;
            last.fold_output_scaling(&deviation, &mean);
        }
        chain.end()?;
        network.layers.push(last);
        Ok(network)
    }

    /// Returns the number of values [`run`](Self::run) takes.
    pub fn input_width(&self) -> usize {
        self.input_offset.len()
    }

    /// Returns the number of values [`run`](Self::run) gives.
    pub fn output_width(&self) -> usize {
        self.layers
            .last()
            .map_or(self.input_offset.len(), |layer| layer.outputs)
    }

    /// Runs the network on `input` and writes its result into `output`.
    ///
    /// # Errors
    ///
    /// Returns an error when `input` is not [`input_width`](Self::input_width) values long, when
    /// `output` is not [`output_width`](Self::output_width) values long, or when the arrays do
    /// not fit each other: an input scale for each offset, a layer's weights and bias for its
    /// widths, and each layer's inputs for what the one before it gives. `output` is left as it
    /// was in each case.
    pub fn run(&self, input: &[f32], output: &mut [f32]) -> anyhow::Result<()> {
        ensure!(
            input.len() == self.input_width(),
            "the network takes {} values and was given {}",
            self.input_width(),
            input.len()
        );
        ensure!(
            output.len() == self.output_width(),
            "the network gives {} values and was given room for {}",
            self.output_width(),
            output.len()
        );
        ensure!(
            self.input_scale.len() == input.len(),
            "the network scales {} values where it takes {}",
            self.input_scale.len(),
            input.len()
        );
        let scaling = self.input_offset.iter().zip(&self.input_scale);
        let mut values: Vec<f32> = input
            .iter()
            .zip(scaling)
            .map(|(value, (offset, scale))| (value - offset) * scale)
            .collect();
        for layer in &self.layers {
            values = layer.run(&values)?;
        }
        for (slot, value) in output.iter_mut().zip(values) {
            *slot = value;
        }
        Ok(())
    }
}

/// Why a network's file is not a chain of dense layers.
///
/// Its [`Display`](fmt::Display) names the operator or the attribute that does not fit the chain
/// [`Network::dense`](crate::Network::dense) reads.
#[derive(Clone, Debug, PartialEq)]
pub struct NotDense {
    reason: String,
}

impl NotDense {
    fn check_attribute<T: PartialEq + fmt::Display>(
        attribute: &str,
        found: T,
        expected: T,
    ) -> Result<(), Self> {
        if found == expected {
            return Ok(());
        }
        Err(Self {
            reason: format!(
                "the attribute {attribute} of Gemm is {found} where {expected} is expected"
            ),
        })
    }
}

impl fmt::Display for NotDense {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.reason)
    }
}

impl std::error::Error for NotDense {}

struct Constant {
    dims: Vec<usize>,
    values: Vec<f32>,
}

impl Constant {
    fn read(tensor: &TensorProto) -> Option<Self> {
        if tensor.data_type != DataType::Float as i32 {
            return None;
        }
        let dims: Vec<usize> = tensor
            .dims
            .iter()
            .map(|&dim| usize::try_from(dim).ok())
            .collect::<Option<_>>()?;
        let count = dims
            .iter()
            .try_fold(1_usize, |count, &dim| count.checked_mul(dim))?;
        let values: Vec<f32> = if tensor.raw_data.is_empty() {
            tensor.float_data.clone()
        } else {
            tensor
                .raw_data
                .chunks(4)
                .map(|bytes| bytes.try_into().ok().map(f32::from_le_bytes))
                .collect::<Option<_>>()?
        };
        (values.len() == count).then_some(Self { dims, values })
    }
}

struct Chain<'a> {
    graph: &'a GraphProto,
    taken: usize,
    expected: Vec<&'static str>,
}

impl<'a> Chain<'a> {
    fn take(&mut self, operator: &'static str) -> Result<Option<&'a NodeProto>, NotDense> {
        let graph = self.graph;
        let next = graph.node.get(self.taken);
        let Some(node) = next.filter(|node| node.op_type == operator) else {
            self.expected.push(operator);
            return Ok(None);
        };
        if !self.reads_the_value_before(node) {
            return Err(NotDense {
                reason: format!("the operator {operator} does not read the value before it"),
            });
        }
        self.taken += 1;
        self.expected.clear();
        Ok(Some(node))
    }

    fn reads_the_value_before(&self, node: &NodeProto) -> bool {
        let graph = self.graph;
        let Some(read) = node.input.first() else {
            return false;
        };
        let before = self.taken.checked_sub(1).and_then(|at| graph.node.get(at));
        match before {
            Some(before) => before.output.first() == Some(read),
            None => {
                graph.input.iter().any(|input| &input.name == read)
                    && !graph.initializer.iter().any(|tensor| &tensor.name == read)
            }
        }
    }

    fn unexpected(&self) -> NotDense {
        let found = match self.graph.node.get(self.taken) {
            Some(node) => format!("the operator {}", node.op_type),
            None => END_OF_CHAIN.to_owned(),
        };
        let listed = self.expected.join(", ");
        let expected = match listed.rsplit_once(", ") {
            Some((others, last)) => format!("{others} or {last}"),
            None => listed,
        };
        NotDense {
            reason: format!("{found} where {expected} is expected"),
        }
    }

    fn constant(&self, node: &NodeProto, input: usize) -> Option<Constant> {
        let name = node.input.get(input)?;
        let mut constants = self.graph.initializer.iter();
        Constant::read(constants.find(|tensor| &tensor.name == name)?)
    }

    fn scaling(
        &mut self,
        operator: &'static str,
        width: usize,
    ) -> Result<Option<Vec<f32>>, NotDense> {
        let Some(node) = self.take(operator)? else {
            return Ok(None);
        };
        match self.constant(node, 1) {
            Some(constant) if constant.dims == [width] => Ok(Some(constant.values)),
            _ => Err(NotDense {
                reason: format!(
                    "the operator {operator} does not take a constant of shape [{width}]"
                ),
            }),
        }
    }

    fn gemm(&mut self, inputs: usize) -> Result<DenseLayer, NotDense> {
        let Some(node) = self.take("Gemm")? else {
            return Err(self.unexpected());
        };
        let attribute = |name: &str| node.attribute.iter().find(|found| found.name == name);
        let float = |name: &str| attribute(name).map_or(1.0, |found| found.f);
        let int = |name: &str| attribute(name).map_or(0, |found| found.i);
        NotDense::check_attribute("alpha", float("alpha"), 1.0)?;
        NotDense::check_attribute("beta", float("beta"), 1.0)?;
        NotDense::check_attribute("transA", int("transA"), 0)?;
        NotDense::check_attribute("transB", int("transB"), 1)?;
        let constants = self.constant(node, 1).zip(self.constant(node, 2));
        let layer = constants.and_then(|(weights, bias)| {
            let outputs = bias.values.len();
            let fits = weights.dims == [outputs, inputs] && bias.dims == [outputs];
            fits.then_some(DenseLayer {
                inputs,
                outputs,
                weights: weights.values,
                bias: bias.values,
                activation: Activation::Identity,
            })
        });
        layer.ok_or_else(|| NotDense {
            reason: format!(
                "the operator Gemm does not take weights of shape [outputs, {inputs}] and a bias \
                 of shape [outputs]"
            ),
        })
    }

    fn end(mut self) -> Result<(), NotDense> {
        self.expected.push(END_OF_CHAIN);
        let graph = self.graph;
        let last = match graph.node.last() {
            Some(last) if graph.node.len() == self.taken => last,
            _ => return Err(self.unexpected()),
        };
        let written = last.output.first();
        if graph
            .output
            .iter()
            .any(|output| Some(&output.name) == written)
        {
            return Ok(());
        }
        Err(NotDense {
            reason: format!(
                "the operator {} does not give the network's output",
                last.op_type
            ),
        })
    }
}
