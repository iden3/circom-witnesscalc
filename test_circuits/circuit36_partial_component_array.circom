// Not enabled for any backend in the test scripts: they compare with the
// witness of circom's wasm, which is wrong for this circuit. circom (2.2.3 and
// master of 2026-10) does not run a component without inputs when its template
// is assigned to only some positions of an array, so k[0].o and k[2].o stay 0
// in the wasm witness. circom's C++ witness calculator runs them, and the
// graph backend gives the same witness as C++:
//   circom --c circuit36_partial_component_array.circom
//   expected outputs for in = 7: g = [12, 12], h = [18, 29, 18], m = [49, 64]
//witnesscalc:enabled !graph !graph_v1 !vm !vm2
pragma circom 2.0.0;

// An array of components where a template without inputs is assigned to only
// some of the positions: the other positions are left unset or hold another
// template. Every assigned component must run once, on creation.

template K() {
    signal output o;
    o <== 5;
}

template P(k) {
    signal output o;
    o <== k;
}

template Sq() {
    signal input x;
    signal output o;
    o <== x * x;
}

template Main() {
    signal input in;
    signal output g[2];
    signal output h[3];
    signal output m[2];

    // positions 0 and 2 of 3
    component k[3];
    k[0] = K();
    k[2] = K();
    g[0] <== k[0].o + in;
    g[1] <== k[2].o + in;

    // the same template with different parameters, with a gap
    component p[5];
    p[1] = P(11);
    p[3] = P(22);
    p[4] = P(11);
    h[0] <== p[1].o + in;
    h[1] <== p[3].o + in;
    h[2] <== p[4].o + in;

    // a template without inputs next to a template with inputs
    component s[4];
    s[0] = Sq();
    s[3] = Sq();
    s[0].x <== in;
    s[3].x <== in + 1;
    m[0] <== s[0].o;
    m[1] <== s[3].o;
}

component main = Main();
