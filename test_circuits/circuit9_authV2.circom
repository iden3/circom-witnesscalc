// Baby Jubjub and EdDSA are defined over the bn128 scalar field: with any
// other prime the constraints of this circuit cannot be satisfied.
//witnesscalc:enabled !bls12381 !goldilocks !grumpkin
pragma circom 2.1.1;

include "../test_deps/iden3-circuits-authV2/circuits/auth/authV2.circom";

component main {public [challenge, gistRoot]} = AuthV2(40, 64);
