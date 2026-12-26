pragma circom 2.0.0;

//witnesscalc:enabled graph vm

// Regression test: arrays in signal-dependent branches of a function,
// as in mod_inv and long_sub_mod_p of circom-ecdsa's bigint_func.circom.

function pair(a, b) {
    var r[2];
    r[0] = a + b;
    r[1] = a * b;
    return r;
}

// An array is returned under a condition, as in mod_inv.
function early_array_return(c, a) {
    var ret[3];
    if (c == 1) {
        for (var i = 0; i < 3; i++) {
            ret[i] = 0;
        }
        return ret;
    }
    ret[0] = a;
    ret[1] = a + 1;
    ret[2] = a + 2;
    return ret;
}

// The result of a call is assigned to an array on both sides, as in
// long_sub_mod_p.
function array_call_in_branch(c, a) {
    var tmp[2];
    if (c == 1) {
        tmp = pair(a, 3);
    } else {
        tmp = pair(a, 4);
    }
    return tmp;
}

// Both sides return an array.
function both_return_array(c, a) {
    var x[2] = pair(a, 2);
    if (c == 1) {
        x[0] = x[0] + 100;
        return x;
    } else {
        var y[2] = pair(a, 5);
        return y;
    }
}

// The array is changed after the conditional return: the values as of
// the return statement have to be returned.
function array_changed_after_return(c, a) {
    var x[2] = pair(a, 2);
    if (c == 1) {
        return x;
    }
    x[0] = 77;
    if (c == 2) {
        x[1] = 88;
        return x;
    }
    x[1] = 99;
    return x;
}

// A conditional return of an array from a nested function call.
function nested_calls(c, a) {
    var x[3] = early_array_return(c, a);
    var y[2] = array_changed_after_return(c, x[1]);
    if (y[0] == 77) {
        return pair(y[1], x[2]);
    }
    return y;
}

template Main() {
    signal input c[3];
    signal input a;
    signal output out[33];
    signal sq;

    sq <== a * a;

    var n = 0;
    var r3[3];
    var r2[2];
    for (var i = 0; i < 3; i++) {
        r3 = early_array_return(c[i], a);
        for (var k = 0; k < 3; k++) {
            out[n + k] <-- r3[k];
        }
        r2 = array_call_in_branch(c[i], a);
        out[n + 3] <-- r2[0];
        out[n + 4] <-- r2[1];
        r2 = both_return_array(c[i], a);
        out[n + 5] <-- r2[0];
        out[n + 6] <-- r2[1];
        r2 = array_changed_after_return(c[i], a);
        out[n + 7] <-- r2[0];
        out[n + 8] <-- r2[1];
        r2 = nested_calls(c[i], a);
        out[n + 9] <-- r2[0];
        out[n + 10] <-- r2[1];
        n += 11;
    }
}

component main = Main();
