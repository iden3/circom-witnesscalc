pragma circom 2.0.0;

//witnesscalc:enabled graph vm

// Regression test: a return statement inside a loop in a function must
// terminate the loop and the function. It used to be ignored, so the
// function went on and returned whatever followed the loop.

// The return condition is known at graph-build time.
function static_return(n, x) {
    for (var i = 0; i < n; i++) {
        if (i == 2) {
            return x + i;
        }
    }
    return 0;
}

// Both sides of a signal-dependent if/else return on the first iteration.
function both_return(n, c, x) {
    var acc = x;
    for (var i = 0; i < n; i++) {
        acc = acc + 1;
        if (c != 0) {
            return acc + 10;
        } else {
            return acc + 20;
        }
    }
    return 0;
}

// A signal-dependent return on every iteration: the first one that fires
// wins, and it returns the value as of its own iteration.
function find_first(n, c, x) {
    var acc = x;
    for (var i = 0; i < n; i++) {
        if (c == i) {
            return acc;
        }
        acc = acc * 2 + 1;
    }
    return 1000;
}

// Return from a nested loop.
function nested_loops(n, x) {
    var acc = x;
    for (var i = 0; i < n; i++) {
        for (var j = 0; j < n; j++) {
            acc = acc + 1;
            if (i * n + j == 4) {
                return acc;
            }
        }
    }
    return 0;
}

// Return from a while loop that would otherwise run for longer.
function while_return(x) {
    var i = 0;
    while (i < 100) {
        if (i == 3) {
            return x * i;
        }
        i++;
    }
    return 0;
}

template Main() {
    signal input x;
    signal input c[5];
    signal output out[13];
    signal sq;

    sq <== x * x;

    var r0 = static_return(5, x);
    out[0] <-- r0;
    // The loop is over before the return is reached.
    var r1 = static_return(2, x);
    out[1] <-- r1;
    var r2 = nested_loops(3, x);
    out[2] <-- r2;
    var r3 = while_return(x);
    out[3] <-- r3;

    var r4 = both_return(3, c[0], x);
    out[4] <-- r4;
    var r5 = both_return(3, c[1], x);
    out[5] <-- r5;
    // The loop body is never run.
    var r6 = both_return(0, c[1], x);
    out[6] <-- r6;

    // c = 0, 1, 2, 3, 7: returns on iteration 0..3 or never.
    var r[5];
    for (var k = 0; k < 5; k++) {
        r[k] = find_first(4, c[k], x);
        out[7 + k] <-- r[k];
    }
    var r12 = find_first(0, c[0], x);
    out[12] <-- r12;
}

component main = Main();
