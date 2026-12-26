//witnesscalc:enabled graph vm
// vm2 was not checked.
pragma circom 2.0.0;

// Regression test: a signal-dependent (dynamic) `if`/`else` inside a
// circom `function`, where each branch's single statement is a function
// call rather than a plain expression (e.g. passport-zk-circuits'
// `short_div`: `if (norm_b[k] != 0) { ret = short_div_norm(...); } else
// { ret = short_div_norm(...); }`, both branches calling a helper
// function). This exercises the ternary-branch lowering used when the
// condition can't be resolved to a compile-time constant.
//
// Note: the result of `pick` goes through a variable and `<--`: circom's
// degree checker (T3001 "non quadratic constraints") rejects binding the
// value returned from a function with a signal-dependent branch with
// `<==`, and build-circuit does not support storing a function call
// result directly into a signal (`out <-- pick(cond, 5)` hits
// `todo!("Signal")`), which is a separate gap that is not tested here.
function double(x) {
    return x * 2;
}

function triple(x) {
    return x * 3;
}

function pick(cond, x) {
    var ret;
    if (cond != 0) {
        ret = double(x);
    } else {
        ret = triple(x);
    }
    return ret;
}

template Main() {
    signal input cond;
    signal output out;

    var ret = pick(cond, 5);
    out <-- ret;
}

component main = Main();
