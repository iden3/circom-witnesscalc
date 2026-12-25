// Checked with the graph only. The library supports bn128 and bls12381.
//witnesscalc:enabled graph !goldilocks !grumpkin
pragma circom 2.1.5;

// EdDSA signature verification with Poseidon, on the twisted Edwards curve that
// is embedded in the field of the circuit: Baby Jubjub for bn128, Jubjub for
// bls12381.
//
// This version of circomlib takes the curve and the Poseidon constants from the
// prime that circom compiles for, so a public key and a signature are valid for
// one prime only:
//     circuit26_eddsaposeidon_inputs.json            bn128
//     circuit26_eddsaposeidon_inputs_bls12381.json   bls12381

include "../test_deps/circomlib-bls12381/circuits/eddsaposeidon.circom";
include "../test_deps/circomlib-bls12381/circuits/tags-managing.circom";
include "../test_deps/circomlib-bls12381/circuits/babyjub.circom";

template Main() {
    input signal enabled;
    input Point A;      // public key
    input signal S;     // signature: S and the point R8
    input Point R8;
    input signal M;     // message

    signal enabled_aux <== BinaryCheck()(enabled);
    Point A_aux <== BabyCheck()(A);
    Point R8_aux <== BabyCheck()(R8);

    EdDSAPoseidonVerifier()(enabled_aux, A_aux, S, R8_aux, M);
}

component main = Main();
