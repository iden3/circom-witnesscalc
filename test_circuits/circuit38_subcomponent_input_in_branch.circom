pragma circom 2.1.6;

//witnesscalc:enabled graph

// An input signal of a subcomponent is assigned inside a branch on a
// condition that depends on a signal. Both sides of the branch assign it.

template A() {
    signal input x;
    signal output y;
    y <-- x + 100;
}

template B(n) {
    signal input v[n];
    signal input k;
    signal output s;
    var acc = k;
    for (var i = 0; i < n; i++) {
        acc += v[i] * (i + 1);
    }
    s <-- acc;
}

template T() {
    signal input in;
    signal input w;
    signal output o[5];

    // the only input, set in the branch
    component c = A();
    if (in == 1) { c.x <-- 5; } else { c.x <-- w; }
    o[0] <-- c.y;

    // an array input set in the branch, the last input set after it
    component b = B(3);
    if (w > 2) {
        b.v <-- [in, w, 7];
    } else {
        b.v[0] <-- 1; b.v[1] <-- 2; b.v[2] <-- w;
    }
    b.k <-- in;
    o[1] <-- b.s;

    // the last input set in the branch
    component b2 = B(2);
    b2.v[0] <-- w;
    b2.v[1] <-- in;
    if (in == w) { b2.k <-- 1000; } else { b2.k <-- w * in; }
    o[2] <-- b2.s;

    // nested branches, and the same value on both sides
    component d = A();
    component e = A();
    if (in == 1) {
        if (w == 3) { d.x <-- 11; } else { d.x <-- 22; }
        e.x <-- w;
    } else {
        if (w == 4) { d.x <-- 33; } else { d.x <-- in; }
        e.x <-- w;
    }
    o[3] <-- d.y;
    o[4] <-- e.y;
}

component main = T();
