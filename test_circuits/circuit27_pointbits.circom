// Checked with the graph only. The library supports bn128 and bls12381.
//witnesscalc:enabled graph !goldilocks !grumpkin
pragma circom 2.1.5;

// A point of the curve embedded in the field of the circuit (Baby Jubjub for
// bn128, Jubjub for bls12381) is packed into bits and unpacked again.
//
// Unpacking recovers x from y with a square root, which circomlib computes in
// the function sqrt(). build-circuit replaces a function with that name by its
// own square root, so this checks that both give the same root for each prime.
//
// The point depends on the curve:
//     circuit27_pointbits_inputs.json            bn128
//     circuit27_pointbits_inputs_bls12381.json   bls12381

include "../test_deps/circomlib-bls12381/circuits/pointbits.circom";

template Main() {
    input signal in[2];

    component p2b = Point2Bits_Strict();
    component b2p = Bits2Point_Strict();

    Point p;
    p.x <== in[0];
    p.y <== in[1];

    p2b.pin <== BabyCheck()(p);
    b2p.in <== p2b.out;
    b2p.pout === p2b.pin;

    BinaryPoint(maxbits()) output bits <== p2b.out;
}

component main = Main();
