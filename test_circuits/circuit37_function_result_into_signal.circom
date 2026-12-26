pragma circom 2.1.6;

//witnesscalc:enabled graph

// A function result is stored directly into a signal, without a variable in
// between: a single value, an array, and the same from a function with a
// branch on a signal.

function inc(x) {
    return x + 1;
}

function pair(x, y) {
    var r[2];
    r[0] = x * y;
    r[1] = x + y;
    return r;
}

function pick(c, x) {
    if (c == 0) {
        return x * 3;
    }
    return x + 100;
}

template T() {
    signal input a;
    signal input b;
    signal output single;
    signal output arr[2];
    signal output branch;
    signal mid[2];

    single <-- inc(a);
    arr <-- pair(a, b);
    branch <-- pick(b, a);
    mid <-- pair(single, branch);
    single === a + 1;
    signal output last;
    last <== mid[0] + mid[1];
}

component main = T();
