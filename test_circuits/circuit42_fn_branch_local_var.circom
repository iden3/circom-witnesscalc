pragma circom 2.0.0;

//witnesscalc:enabled graph vm

// Regression test: a variable declared inside one side of a
// signal-dependent branch of a function. It has no value on the other
// side and before the branch, and it is out of scope after the branch.

// A loop variable declared in the if branch.
function loop_in_if(c, a) {
    var x = a;
    if (c != 0) {
        for (var i = 0; i < 3; i++) {
            x = x + i;
        }
    } else {
        x = x + 2;
    }
    return x;
}

// Variables declared in both branches, with and without initial values,
// and variables declared after the branch.
function locals_in_both(c, a) {
    var x = a;
    if (c != 0) {
        var p = x * 2;
        var q;
        var arr[3];
        arr[1] = p;
        x = p + q + arr[0] + arr[1];
    } else {
        var u[2];
        u[0] = x + 1;
        var w = u[0] + u[1];
        x = w * 3;
    }
    var y;
    var z[2];
    var t = x + y + z[0] + z[1];
    return t;
}

// A variable declared in a branch that is nested in a loop and in another
// branch, with a conditional return next to it.
function nested(c1, c2, a) {
    var x = a;
    for (var i = 0; i < 2; i++) {
        if (c1 != 0) {
            var k = x + i;
            if (c2 != 0) {
                var m = k * 2;
                if (i == 1) {
                    return m;
                }
                x = x + m;
            } else {
                for (var j = 0; j < 2; j++) {
                    var s = j + k;
                    x = x + s;
                }
            }
        }
    }
    var last = x + 1;
    return last;
}

template Main() {
    signal input c[2];
    signal input a;
    signal output out[8];
    signal sq;

    sq <== a * a;

    var r[8];
    for (var i = 0; i < 2; i++) {
        r[i] = loop_in_if(c[i], a);
        r[2 + i] = locals_in_both(c[i], a);
        for (var j = 0; j < 2; j++) {
            r[4 + i * 2 + j] = nested(c[i], c[j], a);
        }
    }
    for (var k = 0; k < 8; k++) {
        out[k] <-- r[k];
    }
}

component main = Main();
