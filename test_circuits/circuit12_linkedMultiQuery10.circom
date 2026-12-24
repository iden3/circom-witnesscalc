// The inputs are values of a 254-bit field. Reduced to goldilocks they do not
// satisfy the constraints, and circom's witness generator fails on an assert.
//witnesscalc:enabled !goldilocks
pragma circom 2.1.1;

include "../test_deps/iden3-circuits-authV2/circuits/linked/multiQuery.circom";

component main = LinkedMultiQuery(10, 32, 64); // 175331 constraints
