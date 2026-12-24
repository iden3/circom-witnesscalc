//witnesscalc:enabled graph
// The vm backend panics on this circuit; vm2 was not checked.
pragma circom 2.0.0;

// A zero-length array store into a subcomponent input does not change the
// number of inputs the subcomponent still waits for. Wherever such a store
// is placed relative to the other inputs, the subcomponent must run exactly
// once: not a second time when the zero-length store comes after the last
// real input or is the only input (the component is then run on creation),
// and not before all its real inputs are set.

template Leaf() {
    signal input a;
    signal output out;

    out <== a * a;
}

// The zero-length array is the only input and the template has a child.
template OnlyEmpty(N) {
    signal input arr[N];
    signal output out;

    component leaf = Leaf();
    leaf.a <== 3;

    var sum = 0;
    for (var i = 0; i < N; i++) {
        sum += arr[i];
    }
    out <== leaf.out + sum;
}

// The zero-length array is declared before the real inputs.
template EmptyFirst(N) {
    signal input arr[N];
    signal input a;
    signal input b;
    signal output out;

    component leaf = Leaf();
    leaf.a <== a;

    out <== leaf.out * b;
}

// The zero-length array is declared between the real inputs.
template EmptyMiddle(N) {
    signal input a;
    signal input arr[N];
    signal input b;
    signal output out;

    component leaf = Leaf();
    leaf.a <== a;

    out <== leaf.out * b;
}

// The zero-length array is declared after the real inputs.
template EmptyLast(N) {
    signal input a;
    signal input b;
    signal input arr[N];
    signal output out;

    component leaf = Leaf();
    leaf.a <== a;

    out <== leaf.out * b;
}

template Main() {
    signal input x;
    signal input y;
    signal input emptyArr[0];
    signal output out[7];

    component onlyEmpty = OnlyEmpty(0);
    onlyEmpty.arr <== emptyArr;
    out[0] <== onlyEmpty.out + x;

    // stores in the order of declaration
    component first = EmptyFirst(0);
    first.arr <== emptyArr;
    first.a <== x;
    first.b <== y;
    out[1] <== first.out;

    component middle = EmptyMiddle(0);
    middle.a <== x;
    middle.arr <== emptyArr;
    middle.b <== y;
    out[2] <== middle.out;

    component last = EmptyLast(0);
    last.a <== x;
    last.b <== y;
    last.arr <== emptyArr;
    out[3] <== last.out;

    // the zero-length store is the last one though it is declared first
    component first2 = EmptyFirst(0);
    first2.a <== x + 1;
    first2.b <== y;
    first2.arr <== emptyArr;
    out[4] <== first2.out;

    // the zero-length store is the first one though it is declared last
    component last2 = EmptyLast(0);
    last2.arr <== emptyArr;
    last2.a <== x + 2;
    last2.b <== y;
    out[5] <== last2.out;

    // the zero-length store is repeated after the component has run
    component last3 = EmptyLast(0);
    last3.a <== x + 3;
    last3.arr <== emptyArr;
    last3.b <== y;
    out[6] <== last3.out;
}

component main = Main();
