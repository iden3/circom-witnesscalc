// Checked with graph and vm.
//witnesscalc:enabled graph vm
pragma circom 2.0.0;

// The inputs are at and above the prime, wider than the integer type of any
// supported field (2^64, 2^254, 2^255, 2^256 + 5) and negative. circom reduces
// an input of any size mod p.
template InputReduction(N) {
    signal input a[N];
    signal input b;
    signal output sq[N];
    signal output c;

    for (var i = 0; i < N; i++) {
        sq[i] <== a[i] * a[i];
    }
    c <== b + 1;
}

component main = InputReduction(10);
