// Checked with graph for bn128, bls12381 and goldilocks.
//witnesscalc:enabled graph
pragma circom 2.0.0;

// Every binary and unary operator whose result depends on the bit length of
// the prime or on the sign of an operand (a value above p/2 is negative),
// applied to every pair of the inputs. The inputs are the values around 0,
// p/2, p and the bit length of the prime; they differ per prime, see
// circuit50_field_ops_inputs_<prime>.json.
template FieldOps(N) {
    signal input a[N];
    signal output shl[N][N];
    signal output shr[N][N];
    signal output band[N][N];
    signal output bor[N][N];
    signal output bxor[N][N];
    signal output lt[N][N];
    signal output gt[N][N];
    signal output leq[N][N];
    signal output geq[N][N];
    signal output idiv[N][N - 1];
    signal output mod[N][N - 1];
    signal output bnot[N];
    signal output neg[N];
    signal output k[8];

    for (var i = 0; i < N; i++) {
        for (var j = 0; j < N; j++) {
            shl[i][j] <-- a[i] << a[j];
            shr[i][j] <-- a[i] >> a[j];
            band[i][j] <-- a[i] & a[j];
            bor[i][j] <-- a[i] | a[j];
            bxor[i][j] <-- a[i] ^ a[j];
            lt[i][j] <-- a[i] < a[j];
            gt[i][j] <-- a[i] > a[j];
            leq[i][j] <-- a[i] <= a[j];
            geq[i][j] <-- a[i] >= a[j];
            // a[0] is 0, and a division by 0 is an error in circom
            if (j > 0) {
                idiv[i][j - 1] <-- a[i] \ a[j];
                mod[i][j - 1] <-- a[i] % a[j];
            }
        }
        bnot[i] <-- ~a[i];
        neg[i] <-- -a[i];
    }

    // the same operators on constants
    k[0] <-- 1 << 64;
    k[1] <-- (0 - 1) >> 1;
    k[2] <-- ~0;
    k[3] <-- 1 << (0 - 1);
    k[4] <-- (0 - 1) >> (0 - 1);
    k[5] <-- (0 - 1) \ 3;
    k[6] <-- (0 - 1) % 1000;
    k[7] <-- (0 - 1) < 1;
}

component main = FieldOps(30);
