//witnesscalc:enabled graph
// The vm backend fails on this circuit; vm2 was not checked.
pragma circom 2.0.0;

// circom allows an array returned from a function to initialize a variable
// of a different size (circom-ecdsa does it in short_div:
// `var norm_a[200] = long_scalar_mult(...)` where long_scalar_mult returns
// `var out[100]`) or to be assigned to it. The first min(returned size,
// destination size) values are copied.
//
// Only those values are read here. What the rest of a bigger destination
// holds afterwards differs between circom's own witness generators: the C++
// one leaves it untouched and the wasm one fills it with the values that
// follow the returned array in the stack memory of the function.

function inc3(a) {
    var r[3];
    for (var i = 0; i < 3; i++) {
        r[i] = a[i] + 1;
    }
    return r;
}

function seq6(a) {
    var r[6];
    for (var i = 0; i < 6; i++) {
        r[i] = a[i % 3] * (i + 2);
    }
    return r;
}

// the destination inside of a function is bigger than the returned array
function biggerDestination(a) {
    var init[6] = inc3(a);
    var acc[6];
    for (var i = 0; i < 6; i++) {
        acc[i] = 10 * (i + 1) + a[0];
    }
    acc = inc3(a);
    var res[3];
    for (var i = 0; i < 3; i++) {
        res[i] = acc[i] * 2 + init[i];
    }
    return res;
}

// the destination inside of a function is smaller than the returned array
function smallerDestination(a) {
    var init[3] = seq6(a);
    var afterInit = 300 + a[0];
    var acc[3];
    acc = seq6(a);
    var after = 100 + a[1];
    var res[4];
    for (var i = 0; i < 3; i++) {
        res[i] = acc[i] + 1 + 3 * init[i];
    }
    res[3] = after + afterInit;
    return res;
}

template Main() {
    signal input in[3];
    signal output fnBigger[3];
    signal output fnSmaller[4];
    signal output tmplBigger[3];
    signal output tmplSmaller[4];

    var a[3] = biggerDestination(in);
    for (var i = 0; i < 3; i++) {
        fnBigger[i] <-- a[i];
    }

    var b[4] = smallerDestination(in);
    for (var i = 0; i < 4; i++) {
        fnSmaller[i] <-- b[i];
    }

    // the same in a template
    var cInit[6] = inc3(in);
    var c[6];
    for (var i = 0; i < 6; i++) {
        c[i] = in[0] * (i + 2);
    }
    c = inc3(in);
    for (var i = 0; i < 3; i++) {
        tmplBigger[i] <-- c[i] + 3 + 5 * cInit[i];
    }

    var dInit[3] = seq6(in);
    var afterInit = in[1] + 400;
    var d[3];
    d = seq6(in);
    var after = in[2] + 200;
    for (var i = 0; i < 3; i++) {
        tmplSmaller[i] <-- d[i] + 4 + 7 * dInit[i];
    }
    tmplSmaller[3] <-- after + afterInit;
}

component main = Main();
