//! The `Network` asset: what it runs, how it is stored, what it refuses and the dense layers it
//! reads from its file.

use concerto_neural::{Activation, Network};

const STEPPER: &[u8] = include_bytes!("../../../lmm/tests/fixtures/stepper.onnx");
const RATE: [f32; 7] = [0.25, -0.5, 1.0, 2.0, -1.0, 0.5, -0.25];

const STATES: [[f32; 7]; 4] = [
    [0.0; 7],
    [0.5, -1.25, 2.0, 0.25, -0.75, 1.5, 2.0e-5],
    [-2.0, 0.75, -0.5, 1.0, 3.0, -1.0, -1.0e-5],
    [1.25, 2.5, -1.5, -3.0, 0.125, 0.375, 4.0e-6],
];

enum Dense {
    Layers(&'static [Activation]),
    Refused(&'static str),
}

struct File {
    name: &'static str,
    onnx: &'static [u8],
    dense: Dense,
}

#[test]
fn a_network_runs_what_its_file_describes_and_is_the_same_once_stored() {
    let network = Network::from_onnx(STEPPER.to_vec()).unwrap();
    let stored = bincode::serialize(&network).unwrap();
    let decoded: Network = bincode::deserialize(&stored).unwrap();

    for network in [network, decoded] {
        assert_eq!(network.input_width(), 7);
        assert_eq!(network.output_width(), 7);
        let mut output = [0.0; 7];
        network.run(&[0.0; 7], &mut output).unwrap();
        assert_eq!(output, RATE);

        let mut untouched = [9.0; 7];
        assert!(network.run(&[0.0; 6], &mut untouched).is_err());
        assert_eq!(untouched, [9.0; 7]);
    }
}

#[test]
fn bytes_that_hold_no_network_do_not_decode() {
    for bytes in [&b""[..], &b"not onnx"[..]] {
        assert!(Network::from_onnx(bytes.to_vec()).is_err(), "{bytes:?}");
        let stored = bincode::serialize(bytes).unwrap();
        assert!(
            bincode::deserialize::<Network>(&stored).is_err(),
            "{bytes:?}"
        );
    }
}

#[test]
fn a_network_gives_the_dense_layers_of_its_file_and_they_run_as_it_does() {
    let files = [
        File {
            name: "trained_decompressor",
            onnx: include_bytes!("../../../lmm/tests/fixtures/trained_decompressor.onnx"),
            dense: Dense::Layers(&[Activation::Relu, Activation::Identity]),
        },
        File {
            name: "trained_stepper",
            onnx: include_bytes!("../../../lmm/tests/fixtures/trained_stepper.onnx"),
            dense: Dense::Layers(&[Activation::Relu, Activation::Relu, Activation::Identity]),
        },
        File {
            name: "trained_projector",
            onnx: include_bytes!("../../../lmm/tests/fixtures/trained_projector.onnx"),
            dense: Dense::Layers(&[
                Activation::Relu,
                Activation::Relu,
                Activation::Relu,
                Activation::Relu,
                Activation::Identity,
            ]),
        },
        File {
            name: "stepper",
            onnx: STEPPER,
            dense: Dense::Layers(&[Activation::Identity]),
        },
        File {
            name: "tanh_stepper",
            onnx: include_bytes!("../../../lmm/tests/fixtures/tanh_stepper.onnx"),
            dense: Dense::Refused("Tanh"),
        },
    ];
    for file in files {
        let name = file.name;
        let network = Network::from_onnx(file.onnx.to_vec()).unwrap();
        match (network.dense(), file.dense) {
            (Ok(dense), Dense::Layers(activations)) => {
                let found: Vec<Activation> =
                    dense.layers.iter().map(|layer| layer.activation).collect();
                assert_eq!(found, activations, "{name}");
                assert_eq!(dense.input_width(), network.input_width(), "{name}");
                assert_eq!(dense.input_scale.len(), network.input_width(), "{name}");
                assert_eq!(dense.output_width(), network.output_width(), "{name}");
                let mut output = vec![0.0; dense.output_width()];
                let not_numbers = vec![f32::NAN; dense.input_width()];
                dense.run(&not_numbers, &mut output).unwrap();
                assert!(
                    output.iter().all(|value| value.is_nan()),
                    "{name}: {output:?}"
                );
            }
            (Err(reason), Dense::Refused(operator)) => {
                assert!(reason.to_string().contains(operator), "{name}: {reason}");
            }
            (Ok(_), Dense::Refused(operator)) => panic!("{name}: dense with {operator} in it"),
            (Err(reason), Dense::Layers(_)) => panic!("{name}: {reason}"),
        }
        for state in STATES {
            let input = &state[..network.input_width()];
            let mut expected = vec![0.0; network.output_width()];
            network.run(input, &mut expected).unwrap();
            let Ok(dense) = network.dense() else {
                continue;
            };
            let mut output = vec![0.0; expected.len()];
            dense.run(input, &mut output).unwrap();
            for (lane, (dense, expected)) in output.iter().zip(&expected).enumerate() {
                assert!(
                    (dense - expected).abs() <= 1e-5 * expected.abs().max(1.0),
                    "{name} on {input:?}, output {lane}: {dense} where the network gives {expected}"
                );
            }
            assert!(dense.run(&input[1..], &mut output).is_err(), "{name}");
        }
    }
}
