//! The `Network` asset: what it runs, how it is stored and what it refuses.

use concerto_neural::Network;

const STEPPER: &[u8] = include_bytes!("../../../lmm/tests/fixtures/stepper.onnx");
const RATE: [f32; 7] = [0.25, -0.5, 1.0, 2.0, -1.0, 0.5, -0.25];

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
