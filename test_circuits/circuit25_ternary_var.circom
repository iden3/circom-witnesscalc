// Checked with graph and vm.
//witnesscalc:enabled graph vm
pragma circom 2.0.0;

// Variables that get their first value in a branch on a condition that depends
// on an input signal: there is no value before the branch, and both sides
// assign one. circomlib's Num2BitsNeg does this:
//     var neg0 = in == 0 ? 0 : 2**n - in;

template Branches() {
    signal input a;
    signal input b;
    signal output q; // a / b, or 0 if b is 0
    signal output r; // 1 if a and b are 0, 2 if only a is 0, 3 otherwise
    signal output s; // b + 1 if a is 0, a * b otherwise

    // a ternary that initializes the variable
    var inv = b == 0 ? 0 : 1 / b;

    // a ternary inside one side of another
    var sel = a == 0 ? (b == 0 ? 1 : 2) : 3;

    // an if / else on a declared variable, with another one inside
    var m;
    if (a == 0) {
        if (b == 0) {
            m = 1;
        } else {
            m = b + 1;
        }
    } else {
        m = a * b;
    }

    q <-- a * inv;
    r <-- sel;
    s <-- m;

    // a_is_0 = (a == 0), b_is_0 = (b == 0)
    signal inv_a <-- a == 0 ? 0 : 1 / a;
    signal a_is_0 <== 1 - a * inv_a;
    a * a_is_0 === 0;
    signal inv_b <-- b == 0 ? 0 : 1 / b;
    signal b_is_0 <== 1 - b * inv_b;
    b * b_is_0 === 0;

    signal a_or_0 <== a * (1 - b_is_0);
    q * b === a_or_0;
    q * b_is_0 === 0;

    signal both_0 <== a_is_0 * b_is_0;
    r === 3 - a_is_0 - both_0;

    signal ab <== a * b;
    signal pick <== a_is_0 * (b + 1 - ab);
    s === ab + pick;
}

template Main() {
    signal input a;
    signal input b;
    signal input z;
    signal output q[4];
    signal output r[4];
    signal output s[4];

    // With a and b different from 0 and z = 0, the four instances take every
    // side of every branch.
    var as[4] = [a, z, a, z];
    var bs[4] = [b, b, z, z];

    component c[4];
    for (var i = 0; i < 4; i++) {
        c[i] = Branches();
        c[i].a <== as[i];
        c[i].b <== bs[i];
        q[i] <== c[i].q;
        r[i] <== c[i].r;
        s[i] <== c[i].s;
    }
}

component main = Main();
