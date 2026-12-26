pragma circom 2.0.0;

//witnesscalc:enabled graph vm

// Regression test: a variable that is assigned and then read in the same
// side of a branch on a signal-dependent condition in a template. The read
// used to see the value from before the branch.

template ReadAfterWrite() {
    signal input a;
    signal output o;

    var x = 1;
    var y = 0;
    if (a == 0) {
        x = 5;
        y = x + 1;
    } else {
        y = 7;
    }
    o <-- y;
}

// The same variable is updated several times in each side.
template Accumulate() {
    signal input a;
    signal input b;
    signal output o[2];

    var x = b;
    var y = 0;
    if (a == 0) {
        x = x + 1;
        x = x * 2;
        y = x + 3;
        x = x + y;
    } else {
        y = x + 10;
        y = y * y;
        x = y + 1;
    }
    o[0] <-- x;
    o[1] <-- y;
}

// A nested branch reads and updates what the enclosing branch has
// assigned, and the enclosing branch reads what the nested one has
// assigned. The else side must not see the assignments of the if side.
template Nested() {
    signal input a;
    signal input b;
    signal input v;
    signal output o[3];

    var x = v;
    var y = 100;
    var arr[2] = [v, v + 1];
    if (a == 0) {
        x = x + 1;
        arr[0] = x * 3;
        if (b == 0) {
            y = x + arr[0];
            x = y * 2;
        } else {
            x = x + 20;
        }
        y = y + x;
        arr[1] = arr[0] + y;
    } else {
        y = x + arr[0] + arr[1];
        if (b == 0) {
            x = y + 1;
        }
        arr[0] = x + y;
    }
    o[0] <-- x;
    o[1] <-- y;
    o[2] <-- arr[0] + 1000 * arr[1];
}

template Main() {
    signal input c[2];
    signal input v;
    signal output out[18];
    signal sq;

    sq <== v * v;

    component r[2];
    component acc[2];
    component n[2][2];
    for (var i = 0; i < 2; i++) {
        r[i] = ReadAfterWrite();
        r[i].a <== c[i];
        out[i] <== r[i].o;

        acc[i] = Accumulate();
        acc[i].a <== c[i];
        acc[i].b <== v;
        out[2 + 2 * i] <== acc[i].o[0];
        out[3 + 2 * i] <== acc[i].o[1];

        for (var j = 0; j < 2; j++) {
            n[i][j] = Nested();
            n[i][j].a <== c[i];
            n[i][j].b <== c[j];
            n[i][j].v <== v;
            for (var k = 0; k < 3; k++) {
                out[6 + 6 * i + 3 * j + k] <== n[i][j].o[k];
            }
        }
    }
}

component main = Main();
