//witnesscalc:enabled graph
// The vm backend panics on this circuit; vm2 was not checked.
pragma circom 2.0.0;

// A template may leave some of its output signals unassigned. circom's
// witness generators read such signals as 0. Read the unassigned output of
// a subcomponent, after the subcomponent has run, in every way a template
// can read a subcomponent signal: as a single signal, as an array stored
// into signals, as an array stored into another subcomponent's input, into
// a variable and as a function argument. Each of them is read more than
// once.

function sum3(arr) {
    return arr[0] + 2 * arr[1] + 3 * arr[2];
}

template Leaf() {
    signal input a;
    signal input b;
    signal output out[3];

    out[0] <== a * b;
    // out[1] is intentionally left unassigned
    out[2] <== a + b;
}

template Sum() {
    signal input in[3];
    signal output out;

    out <== in[0] + 2 * in[1] + 3 * in[2];
}

template Main() {
    signal input a;
    signal input b;
    signal output single;
    signal output bulk[3];
    signal output viaSubcomponent;
    signal output viaVariable;
    signal output viaFunction;
    signal output again;

    component leaf = Leaf();
    leaf.a <== a;
    leaf.b <== b;

    single <== leaf.out[0] + leaf.out[1] + 1;

    bulk <== leaf.out;

    component sum = Sum();
    sum.in <== leaf.out;
    viaSubcomponent <== sum.out;

    var v[3] = leaf.out;
    var u = leaf.out[1];
    viaVariable <== v[0] + 5 * v[1] + 7 * v[2] + 11 * u + 1;

    var f = sum3(leaf.out);
    viaFunction <-- f;

    again <== leaf.out[1] + leaf.out[2];
}

component main = Main();
