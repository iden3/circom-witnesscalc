pragma circom 2.0.0;

//witnesscalc:enabled graph vm

// Regression test: return statements under signal-dependent conditions in
// a function. An earlier return has to win over a later one, a return in
// a nested branch has to depend on the conditions of all the enclosing
// branches, and it has to return the value as of its own point.

// The inner return is reached only if c1 is true.
function nested_in_if(c1, c2, a) {
    var x = a;
    if (c1 != 0) {
        if (c2 != 0) {
            return 100;
        }
        x = x + 1;
    } else {
        x = x + 2;
    }
    return x;
}

// The return of the if branch wins when both c1 and c2 are true.
function nested_in_else(c1, c2, a) {
    var x = a;
    if (c1 != 0) {
        return 1;
    } else {
        if (c2 != 0) {
            return 2;
        }
        x = 3;
    }
    return x;
}

// One side returns at its end and has a conditional return before that.
function return_after_nested(c1, c2, a) {
    var x = a;
    if (c1 != 0) {
        x = x + 10;
        if (c2 != 0) {
            return x;
        }
        x = x * 2;
        return x + 1;
    }
    x = x + 5;
    return x;
}

// The same in the else branch.
function return_after_nested_else(c1, c2, a) {
    var x = a;
    if (c1 != 0) {
        x = x + 5;
    } else {
        x = x + 10;
        if (c2 != 0) {
            return x;
        } else {
            x = x * 2;
        }
        return x + 1;
    }
    return x * 3;
}

// Returns one after another. The variable is changed after the first one.
function sequential(c1, c2, a) {
    var x = a;
    if (c1 != 0) {
        return x;
    }
    x = x + 7;
    if (c2 != 0) {
        return x;
    }
    x = x * 3;
    return x;
}

// A conditional return followed by a branch where both sides return.
function then_both_return(c1, c2, a) {
    var x = a;
    if (c1 == 0) {
        return x + 50;
    }
    x = x + 1;
    if (c2 != 0) {
        return x + 60;
    } else {
        return x + 70;
    }
}

// Three levels, with returns on the different ones.
function three_levels(c1, c2, c3, a) {
    var x = a;
    if (c1 != 0) {
        x = x + 1;
        if (c2 != 0) {
            x = x + 2;
            if (c3 != 0) {
                return x;
            }
            x = x + 4;
        } else {
            if (c3 == 0) {
                return x + 1000;
            }
        }
        x = x + 8;
    }
    if (c3 != 0) {
        return x + 2000;
    }
    return x;
}

// The result of a function with conditional returns is used by another
// one in its own conditional return.
function calls(c1, c2, a) {
    var y = sequential(c2, c1, a);
    if (nested_in_else(c1, c2, a) == 2) {
        return y + 500;
    }
    y = y + nested_in_if(c1, c2, a);
    return y;
}

template Main() {
    signal input c[2];
    signal input a;
    signal output out[36];
    signal sq;

    sq <== a * a;

    var r[36];
    var n = 0;
    for (var i = 0; i < 2; i++) {
        for (var j = 0; j < 2; j++) {
            r[n] = nested_in_if(c[i], c[j], a);
            r[n + 1] = nested_in_else(c[i], c[j], a);
            r[n + 2] = return_after_nested(c[i], c[j], a);
            r[n + 3] = return_after_nested_else(c[i], c[j], a);
            r[n + 4] = sequential(c[i], c[j], a);
            r[n + 5] = then_both_return(c[i], c[j], a);
            r[n + 6] = calls(c[i], c[j], a);
            r[n + 7] = three_levels(c[i], c[j], c[0], a);
            r[n + 8] = three_levels(c[i], c[j], c[1], a);
            n += 9;
        }
    }
    for (var k = 0; k < 36; k++) {
        out[k] <-- r[k];
    }
}

component main = Main();
