#![allow(non_upper_case_globals)]
#![allow(non_camel_case_types)]
#![allow(non_snake_case)]
// #[allow(dead_code)]
pub mod field;
pub mod graph;
pub mod storage;
pub mod vm;
pub mod vm2;
mod vm2_setup;
pub mod ast;

pub mod parser;

use std::collections::HashMap;
use std::ffi::{c_char, c_int, c_void, CStr};
use std::io::Cursor;
use std::slice::from_raw_parts;
use anyhow::anyhow;
use ruint::aliases::U256;
use ruint::ParseError;
use crate::graph::{check_references, evaluate, Nodes, NodesInterface, NodesStorage, VecNodes};
use wtns_file::FieldElement;
use ark_bn254::Fr;
use ark_ff::{BigInteger, PrimeField};
use indicatif::{ProgressBar, ProgressStyle};
use crate::field::{bls12381_prime, bn254_prime, Field, FieldOperations, FieldOps, U254, U255, U64};
use crate::storage::proto_deserializer::{deserialize_witnesscalc_graph_from_bytes, InputInfo};
use crate::storage::{deserialize_witnesscalc_vm2_body, read_witnesscalc_vm2_header, WITNESSCALC_CVM_MAGIC, WITNESSCALC_GRAPH_MAGIC_002, WITNESSCALC_GRAPH_MAGIC_001};
use crate::vm2::{execute, Circuit, RuntimeError};
use crate::vm2::InputInfoSliceExt;
use crate::vm2_setup::{build_component_tree, init_signals, init_signals_with, validate_types};

pub type InputSignalsInfo = HashMap<String, (usize, usize)>;

pub mod proto {
    include!(concat!(env!("OUT_DIR"), "/circom_witnesscalc.proto.rs"));

    pub mod vm {
        include!(concat!(env!("OUT_DIR"), "/circom_witnesscalc.proto.vm.rs"));
    }
}

include!(concat!(env!("OUT_DIR"), "/bindings.rs"));
// include!("bindings.rs");

fn prepare_status(status: *mut gw_status_t, code: GW_ERROR_CODE, error_msg: &str) {
    if !status.is_null() {
        let bs = error_msg.as_bytes();
        unsafe {
            (*status).code = code;
            (*status).error_msg = libc::malloc(bs.len()+1) as *mut c_char;
            libc::memcpy((*status).error_msg as *mut c_void, bs.as_ptr() as *mut c_void, bs.len());
            *((*status).error_msg.add(bs.len())) = 0;
        }
    }
}

/// # Safety
/// 
/// This function is unsafe because it dereferences raw pointers and can cause
/// undefined behavior if misused.
#[no_mangle]
pub unsafe extern "C" fn gw_calc_witness(
    inputs: *const c_char,
    graph_data: *const c_void, graph_data_len: usize,
    wtns_data: *mut *mut c_void, wtns_len: *mut usize,
    status: *mut gw_status_t) -> c_int {

    if inputs.is_null() {
        prepare_status(status, GW_ERROR_CODE_ERROR, "inputs is null");
        return 1;
    }

    if graph_data.is_null() {
        prepare_status(status, GW_ERROR_CODE_ERROR, "graph_data is null");
        return 1;
    }

    if graph_data_len == 0 {
        prepare_status(status, GW_ERROR_CODE_ERROR, "graph_data_len is 0");
        return 1;
    }

    let graph_data_r: &[u8];
    unsafe {
        graph_data_r = from_raw_parts(graph_data as *const u8, graph_data_len);
    }


    let inputs_str: &str;
    unsafe {
        let c = CStr::from_ptr(inputs);
        match c.to_str() {
            Ok(x) => {
                inputs_str = x;
            }
            Err(e) => {
                prepare_status(
                    status, GW_ERROR_CODE_ERROR,
                    format!(
                        "Failed to parse inputs as UTF-8 string: {}",
                        e).as_str());
                return 1;
            }
        }
    }

    let witness_data = match calc_witness(inputs_str, graph_data_r) {
        Ok(witness) => witness,
        Err(e) => {
            prepare_status(status, GW_ERROR_CODE_ERROR, format!("Failed to calculate witness: {:?}", e).as_str());
            return 1;
        }
    };

    unsafe {
        *wtns_len = witness_data.len();
        *wtns_data = libc::malloc(witness_data.len());
        if (*wtns_data).is_null() {
            prepare_status(status, GW_ERROR_CODE_ERROR, "Failed to allocate memory for wtns_data");
            return 1;
        }
        libc::memcpy(*wtns_data, witness_data.as_ptr() as *const c_void, witness_data.len());
    }

    if !status.is_null() {
        // gw_free_status accepts a null error_msg.
        unsafe {
            (*status).code = GW_ERROR_CODE_OK;
            (*status).error_msg = std::ptr::null_mut();
        }
    }

    0
}

// create a wtns file bytes from witness (array of field elements)
pub fn wtns_from_u256_witness(witness: Vec<U256>) -> Vec<u8> {
    let vec_witness: Vec<FieldElement<32>> = witness
        .iter()
        .map(|a| TryInto::<[u8; 32]>::try_into(a.as_le_slice()).unwrap().into())
        .collect();
    wtns_from_witness(vec_witness)
}

fn wtns_from_witness(witness: Vec<FieldElement<32>>) -> Vec<u8> {
    let mut buf = Vec::new();
    let m: [u8; 32] = Fr::MODULUS.to_bytes_le().as_slice().try_into().unwrap();
    let mut wtns_f = wtns_file::WtnsFile::from_vec(witness, m.into());
    wtns_f.version = 2;
    // We write into the buffer, so we should not have any errors here.
    // Panic in case of out of memory is fine.
    wtns_f.write(&mut buf).unwrap();
    buf
}

pub fn wtns_from_witness2<const FS: usize, T: FieldOps>(
    witness: Vec<FieldElement<FS>>, prime: T) -> Vec<u8> {

    let mut buf = Vec::new();
    let m: [u8; FS] = prime.to_le_bytes().as_slice().try_into().unwrap();
    let mut wtns_f = wtns_file::WtnsFile::from_vec(witness, m.into());
    wtns_f.version = 2;
    // We write into the buffer, so we should not have any errors here.
    // Panic in case of out of memory is fine.
    wtns_f.write(&mut buf).unwrap();
    buf
}

pub fn calc_witness(
    inputs: &str,
    wcd_data: &[u8]) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    if wcd_data.starts_with(WITNESSCALC_GRAPH_MAGIC_002) ||
        wcd_data.starts_with(WITNESSCALC_GRAPH_MAGIC_001) {
        calc_witness_graph(inputs, wcd_data)
    } else if wcd_data.starts_with(WITNESSCALC_CVM_MAGIC) {
        calc_witness_vm2_buf(wcd_data, inputs)
    } else {
        Err("Unknown WCD file format".into())
    }
}

fn calc_witness_graph(
    inputs: &str,
    graph_data: &[u8]) -> Result<Vec<u8>, Box<dyn std::error::Error>> {

    let start = std::time::Instant::now();
    let (nodes, signals, input_info): (Box<dyn NodesInterface>, Vec<usize>, InputInfo) =
        deserialize_witnesscalc_graph_from_bytes(graph_data)?;
    println!("Graph loaded in {:?}", start.elapsed());

    let start = std::time::Instant::now();
    // let mut inputs_buffer = get_inputs_buffer(nodes.get_inputs_size());
    // populate_inputs(&inputs, &input_mapping, &mut inputs_buffer);
    println!("Inputs populated in {:?}", start.elapsed());

    // The field type was chosen by the deserializer from the prime's bit
    // length: U254 for bn128 and grumpkin, U255 for bls12381, U64 for
    // goldilocks.
    let nodes = nodes.as_any();
    if let Some(nodes) = nodes.downcast_ref::<Nodes<U254, VecNodes>>() {
        let result = calc_witness_typed(
            nodes, inputs, &signals, &input_info)?;
        witness(result, nodes.prime())
    } else if let Some(nodes) = nodes.downcast_ref::<Nodes<U255, VecNodes>>() {
        let result = calc_witness_typed(
            nodes, inputs, &signals, &input_info)?;
        witness(result, nodes.prime())
    } else if let Some(nodes) = nodes.downcast_ref::<Nodes<U64, VecNodes>>() {
        let result = calc_witness_typed(
            nodes, inputs, &signals, &input_info)?;
        witness(result, nodes.prime())
    } else {
        Err(anyhow!("Invalid nodes type").into())
    }
}

fn calc_witness_typed<T: FieldOps, NS: NodesStorage>(
    nodes: &Nodes<T, NS>, inputs: &str, signals: &[usize],
    inputs_info: &InputInfo) -> Result<Vec<T>, Box<dyn std::error::Error>> {

    let inputs = match inputs_info {
        InputInfo::V1(inputs_mapping) => {
            // flatten inputs as flat arrays
            let inputs = deserialize_and_flatten_inputs(
                inputs.as_bytes(), &nodes.ff)?;
            init_inputs_from_inputs_mapping(&inputs, inputs_mapping)?
        },
        InputInfo::V2{input_info, types} => {
            init_inputs_from_v2(inputs, &nodes.ff, input_info, types)?
        }
    };

    check_references(
        &nodes.nodes, inputs.len(), nodes.constants.len(), signals)?;

    let result = evaluate(
        &nodes.ff, &nodes.nodes, &inputs, signals, &nodes.constants);

    Ok(result)
}

fn init_inputs_from_inputs_mapping<T: FieldOps>(
    input_list: &HashMap<String, Vec<T>>,
    inputs_info: &InputSignalsInfo) -> Result<Vec<T>, Box<dyn std::error::Error>> {

    let mut inputs_len: usize = 1;
    for (offset, len) in inputs_info.values() {
        let idx = offset + len;
        if idx > inputs_len {
            inputs_len = idx;
        }
    }
    // The offsets and the lengths are read from the graph file and are not
    // trusted: check that the values fill the inputs before the inputs are
    // allocated.
    let mut inputs_filled: usize = 1;
    for (key, value) in input_list {
        match inputs_info.get(key) {
            None => {
                return Err(anyhow!("Invalid input signal name for the circuit: {}", key).into());
            }
            Some(&(_, len)) => {
                if len != value.len() {
                    return Err(anyhow!("Invalid input signal {} length: {}", key, len).into());
                }
                inputs_filled += len;
            }
        }
    };

    if inputs_filled != inputs_len {
        return Err(anyhow!("Invalid input signal count: {}, expected {}", inputs_filled, inputs_len).into());
    }

    let mut inputs = vec![T::zero(); inputs_len];
    inputs[0] = T::one();
    for (key, value) in input_list {
        let (offset, _) = inputs_info[key];
        inputs[offset..offset + value.len()].copy_from_slice(value);
    }

    Ok(inputs)
}

fn init_inputs_from_v2<T: FieldOps>(
    inputs_json: &str,
    ff: &Field<T>,
    input_info: &[vm2::InputInfo],
    types: &[vm2::Type],
) -> Result<Vec<T>, Box<dyn std::error::Error>> {
    let inputs_size = input_info.get_total_size(types)?;
    let min_offset = input_info.min_offset().unwrap_or(0);
    let inputs_len = inputs_size.checked_add(1)
        .ok_or(RuntimeError::OperationOverflows)?;

    // Input 0 is the constant one, the input signals follow it in the order
    // of their offsets. The sizes and the offsets are read from the graph
    // file and are not trusted: the inputs are allocated when the first
    // value is set, and init_signals_with sets nothing unless the JSON has a
    // value for every input signal.
    let mut inputs: Vec<T> = Vec::new();
    let inputs_cursor = Cursor::new(inputs_json.as_bytes());
    init_signals_with(
        inputs_cursor, ff, types, input_info,
        |signal_idx, value| {
            if inputs.is_empty() {
                inputs.resize(inputs_len, T::zero());
            }
            // init_signals_with checked the index.
            inputs[signal_idx - min_offset + 1] = value;
            Ok(())
        })?;
    if inputs.is_empty() {
        // A circuit without input signals.
        inputs.push(T::zero());
    }
    inputs[0] = T::one();

    Ok(inputs)
}

#[derive(Debug)]
pub enum Error {
    InputsUnmarshal(String),
    InputFieldNumberParseError(ParseError)
}

impl From<ParseError> for Error {
    fn from(e: ParseError) -> Self {
        Error::InputFieldNumberParseError(e)
    }
}

fn calc_value_len(v: &serde_json::Value) -> usize {
    match v {
        serde_json::Value::Array(arr) => arr.iter().map(calc_value_len).sum(),
        serde_json::Value::Object(map) => map.values().map(calc_value_len).sum(),
        _ => 1,
    }
}

fn flatten_value(
    key: &str,
    v: &serde_json::Value,
    vals: &mut Vec<U256>) -> Result<(), Error> {

    match v {
        serde_json::Value::String(s) => {
            vals.push(U256::from_str_radix(s.as_str(),10)?);
        }
        serde_json::Value::Number(n) => {
            vals.push(U256::from(
                n.as_u64()
                    .ok_or(Error::InputsUnmarshal(format!(
                        "signal value is not a positive integer: {}",
                        key).to_string()))?));
        }
        serde_json::Value::Array(arr) => {
            for (idx, nested) in arr.iter().enumerate() {
                let nested_key = format!("{}[{}]", key, idx);
                flatten_value(&nested_key, nested, vals)?;
            }
        }
        serde_json::Value::Object(map) => {
            for (nested_key, nested_val) in map.iter() {
                let nested_path = if key.is_empty() {
                    nested_key.to_string()
                } else {
                    format!("{}.{}", key, nested_key)
                };
                flatten_value(&nested_path, nested_val, vals)?;
            }
        }
        _ => {
            return Err(Error::InputsUnmarshal(
                format!(
                    "value for key {} must be an a number as a string, as a number of an array of strings of numbers",
                    key)));
        }
    };

    Ok(())
}

fn flatten_array<T: FieldOps>(
    key: &str,
    v: &serde_json::Value,
    ff: &Field<T>,
    vals: &mut Vec<T>) -> Result<(), Box<dyn std::error::Error>> {

    match v {
        serde_json::Value::String(s) => {
            let i = ff.parse_str(s)?;
            vals.push(i);
        }
        serde_json::Value::Number(n) => {
            if !n.is_u64() {
                return Err(anyhow!("signal value is not a positive integer: {}", key).into());
            }
            let n = n.as_u64().unwrap().to_string();
            let i = ff.parse_str(&n)?;
            vals.push(i);
        }
        serde_json::Value::Array(arr) => {
            for (idx, nested) in arr.iter().enumerate() {
                let nested_key = format!("{}[{}]", key, idx);
                flatten_array(&nested_key, nested, ff, vals)?;
            }
        }
        _ => {
            return Err(anyhow!(
                "value for key {} must be an a number as a string, as a number of an array of strings or numbers",
                key).into());
        }
    };

    Ok(())
}

pub fn deserialize_inputs(inputs_data: &[u8]) -> Result<HashMap<String, Vec<U256>>, Error> {
    let v: serde_json::Value = serde_json::from_slice(inputs_data).unwrap();

    let map = if let serde_json::Value::Object(map) = v {
        map
    } else {
        return Err(Error::InputsUnmarshal("inputs must be an object".to_string()));
    };

    let mut inputs: HashMap<String, Vec<U256>> = HashMap::new();
    for (k, v) in map {
        let vals = match v {
            serde_json::Value::String(_) |
            serde_json::Value::Number(_) |
            serde_json::Value::Array(_) |
            serde_json::Value::Object(_) => {
                let mut buf = Vec::with_capacity(calc_value_len(&v));
                flatten_value(k.as_str(), &v, &mut buf)?;
                buf
            }
            _ => {
                return Err(Error::InputsUnmarshal(format!(
                    "value for key {} must be an a number as a string, as a number of an array of strings of numbers",
                    k.clone())));
            }
        };
        inputs.insert(k.clone(), vals);
    }
    Ok(inputs)
}

pub fn deserialize_and_flatten_inputs<T: FieldOps>(
    inputs_data: &[u8],
    ff: &Field<T>) -> Result<HashMap<String, Vec<T>>, Box<dyn std::error::Error>> {

    let v: serde_json::Value = serde_json::from_slice(inputs_data)?;

    let map = if let serde_json::Value::Object(map) = v {
        map
    } else {
        return Err(anyhow!("inputs must be an object").into());
    };

    let mut inputs: HashMap<String, Vec<T>> = HashMap::new();
    for (k, v) in map {
        let vals = match v {
            serde_json::Value::String(_) |
            serde_json::Value::Number(_) |
            serde_json::Value::Array(_) => {
                let mut buf = Vec::with_capacity(calc_value_len(&v));
                flatten_array(k.as_str(), &v, ff, &mut buf)?;
                buf
            }
            _ => {
                return Err(anyhow!(
                    "value for key {} must be an a number as a string, as a number of an array of strings or numbers",
                    k.clone()).into());
            }
        };
        inputs.insert(k.clone(), vals);
    }
    Ok(inputs)
}

pub fn progress_bar(n: usize) -> ProgressBar {
    let n: u64 = n.try_into().unwrap();
    let pb = ProgressBar::new(n);
    pb.set_style(
        ProgressStyle::default_bar()
            .template("{spinner:.green} [{elapsed_precise}] [{bar:40.cyan/blue}] {pos}/{len} ({eta})\n{msg}")
            .unwrap()
            .progress_chars("#>-")
    );
    pb
}

pub fn calc_witness_vm2_buf(
    compiled_bytecode: &[u8],
    inputs_json: &str) -> Result<Vec<u8>, Box<dyn std::error::Error>> {

    let mut reader = std::io::Cursor::new(&compiled_bytecode);
    let inputs_reader = std::io::Cursor::new(
        inputs_json.as_bytes());
    let prime = read_witnesscalc_vm2_header(&mut reader)?;
    let mut witness_buf: Vec<u8> = Vec::new();
    if prime == num_bigint::BigUint::from_bytes_le(&bn254_prime.to_le_bytes_vec()) {
        let ff = Field::new(bn254_prime);
        let circuit = deserialize_witnesscalc_vm2_body(&mut reader, ff)?;
        calculate_witness_vm2(&circuit, inputs_reader, &mut witness_buf)?;
    } else if prime == num_bigint::BigUint::from_bytes_le(&bls12381_prime.to_le_bytes_vec()) {
        let ff = Field::new(bls12381_prime);
        let circuit = deserialize_witnesscalc_vm2_body(&mut reader, ff)?;
        calculate_witness_vm2(&circuit, inputs_reader, &mut witness_buf)?;
    } else {
        return Err("ERROR: Unsupported prime field".into());
    }
    Ok(witness_buf)
}

pub fn calculate_witness_vm2<T: FieldOps>(
    circuit: &Circuit<T>, inputs_json: impl std::io::Read,
    mut w: impl std::io::Write) -> Result<(), Box<dyn std::error::Error>> {

    validate_types(&circuit.types, &circuit.templates)?;

    let mut component_tree = build_component_tree(
        circuit.main_template_id, &circuit.templates)?;

    init_signals(
        inputs_json, &circuit.field, &circuit.types, &circuit.input_infos,
        &mut component_tree)?;

    #[cfg(feature = "debug_vm2")]
    vm2_setup::debug_component_tree(&component_tree, &circuit.templates);

    let start = std::time::Instant::now();
    execute(circuit, &circuit.field, &mut component_tree)
        .map_err(|e| -> Box<dyn std::error::Error> { e })?;
    println!("VM2 executed in {:?}", start.elapsed());

    let witness_signals = witness_signals(&component_tree, &circuit.witness)?;
    let wtns_data = witness(witness_signals, circuit.field.prime)?;

    w.write_all(&wtns_data)?;
    w.flush()?;

    Ok(())
}

fn witness_signals<T: FieldOps>(
    component_tree: &vm2::Component<T>,
    witness_signals: &[usize]) -> Result<Vec<T>, Box<dyn std::error::Error>> {

    let start = std::time::Instant::now();
    let signals_num = component_tree.total_signals_len() + 1;
    let mut signals = Vec::with_capacity(signals_num);
    signals.push(Some(T::one()));
    component_tree.write_all_signals(&mut signals);

    let mut witness: Vec<T> = Vec::with_capacity(witness_signals.len());
    for idx in witness_signals {
        let signal = signals.get(*idx)
            .ok_or_else(|| format!(
                "witness index {} outside signal range {}",
                idx, signals.len()))?;
        witness.push(signal.unwrap_or_else(T::zero));
    }

    println!(
        "Witness signals gathered in {:?}. Total signals: {}, witness signals: {}.",
        start.elapsed(), signals_num, witness.len());

    Ok(witness)
}
fn witness<T: FieldOps>(
    witness_signals: Vec<T>,
    prime: T) -> Result<Vec<u8>, Box<dyn std::error::Error>> {

    match T::BYTES {
        8 => {
            let vec_witness: Vec<FieldElement<8>> = witness_signals
                .iter()
                .map(|a| {
                    let mut bs = [0u8; 8];
                    a.write_le_bytes(&mut bs);
                    bs.into()
                })
                .collect();
            Ok(wtns_from_witness2(vec_witness, prime))
        }
        32 => {
            let vec_witness: Vec<FieldElement<32>> = witness_signals
                .iter()
                .map(|a| {
                    let mut bs = [0u8; 32];
                    a.write_le_bytes(&mut bs);
                    bs.into()
                })
                .collect();
            Ok(wtns_from_witness2(vec_witness, prime))
        }
        _ => {
            todo!()
        }
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use prost::Message;
    use ruint::aliases::U256;
    use ruint::uint;
    use crate::proto::InputNode;
    use crate::field::{Field, FieldOperations, U254, U255, bn254_prime, bls12381_prime};
    use crate::field::{FieldOps, U64};
    use crate::graph::{Node, Nodes, NodesInterface, Operation, TresOperation, UnoOperation, VecNodes};
    use crate::storage::serialize_witnesscalc_graph;
    use crate::vm2;
    use crate::vm2::{Circuit, Function, OpCode, Template};

    fn minimal_vm2_circuit(code: Vec<u8>, witness: Vec<usize>) -> Circuit<U254> {
        Circuit {
            main_template_id: 0,
            templates: vec![Template {
                name: "Main".to_string(),
                code,
                signals_num: 1,
                number_of_inputs: 0,
                components: vec![],
                inputs: vec![],
                outputs: vec![],
                ff_variable_names: vec![],
                i64_variable_names: vec![],
            }],
            functions: vec![],
            function_registry: HashMap::new(),
            field: Field::new(bn254_prime),
            witness,
            signals_num: 1,
            input_infos: vec![],
            types: vec![],
        }
    }

    fn push_i64(code: &mut Vec<u8>, value: i64) {
        code.push(OpCode::PushI64 as u8);
        code.extend(value.to_le_bytes());
    }

    fn calc_vm2_err(circuit: &Circuit<U254>) -> String {
        let mut artifact = Vec::new();
        crate::storage::serialize_witnesscalc_vm2(&mut artifact, circuit).unwrap();
        super::calc_witness("{}", &artifact)
            .unwrap_err()
            .to_string()
    }

    #[test]
    fn test_ok() {
        let data = r#"
    {
        "key1": ["123", "456", 100500],
        "key2": "789",
        "key3": 123123
    }
    "#;
        let inputs = super::deserialize_inputs(data.as_bytes()).unwrap();
        let want: HashMap<String, Vec<U256>> = [
            ("key1".to_string(), vec![uint!(123_U256), uint!(456_U256), uint!(100500_U256)]),
            ("key2".to_string(), vec![uint!(789_U256)]),
            ("key3".to_string(), vec![uint!(123123_U256)]),
        ].iter().cloned().collect();

        // Check that both maps have the same length
        assert_eq!(inputs.len(), want.len(), "HashMaps do not have the same length");

        // Iterate and compare each key-value pair
        for (key, value) in &inputs {
            assert_eq!(want.get(key), Some(value), "Mismatch at key: {}", key);
        }
    }

    #[test]
    fn calc_witness_rejects_out_of_range_main_template() {
        // A well-formed-but-malicious artifact: it decodes cleanly, yet its
        // main_template_id points past the (empty) templates table. calc_witness
        // must return an error instead of panicking inside the interpreter.
        let ff = Field::new(bn254_prime);
        let circuit = crate::vm2::Circuit {
            main_template_id: 0,
            templates: vec![],
            functions: vec![],
            function_registry: HashMap::new(),
            field: ff,
            witness: vec![],
            signals_num: 0,
            input_infos: vec![],
            types: vec![],
        };
        let mut artifact = Vec::new();
        crate::storage::serialize_witnesscalc_vm2(&mut artifact, &circuit).unwrap();

        let err = super::calc_witness("{}", &artifact).unwrap_err();
        assert!(err.to_string().contains("Invalid template ID"),
            "expected the template-id guard to reject it, got: {err}");
    }

    #[test]
    fn calc_witness_rejects_cyclic_bus_type() {
        // The artifact decodes cleanly, but its bus type contains a field of its
        // own type. Sizing a signal of that type would recurse forever, so
        // calc_witness must reject it instead of overflowing the stack.
        let ff = Field::new(bn254_prime);
        let circuit = crate::vm2::Circuit {
            main_template_id: 0,
            templates: vec![crate::vm2::Template {
                name: "Main".to_string(),
                code: vec![],
                signals_num: 1,
                number_of_inputs: 0,
                components: vec![],
                inputs: vec![],
                outputs: vec![],
                ff_variable_names: vec![],
                i64_variable_names: vec![],
            }],
            functions: vec![],
            function_registry: HashMap::new(),
            field: ff,
            witness: vec![],
            signals_num: 1,
            input_infos: vec![],
            types: vec![crate::vm2::Type {
                name: "b".to_string(),
                fields: vec![crate::vm2::TypeField {
                    name: "f".to_string(),
                    kind: crate::vm2::TypeFieldKind::Bus(0),
                    offset: 0,
                    base_type_size: 1,
                    dims: vec![],
                }],
            }],
        };
        let mut artifact = Vec::new();
        crate::storage::serialize_witnesscalc_vm2(&mut artifact, &circuit).unwrap();

        let err = super::calc_witness("{}", &artifact).unwrap_err();
        assert!(err.to_string().contains("cycle"),
            "expected the bus-type cycle guard to reject it, got: {err}");
    }

    #[test]
    fn calc_witness_rejects_dangling_nested_bus_type() {
        let mut circuit = minimal_vm2_circuit(vec![], vec![]);
        circuit.templates[0].outputs = vec![crate::vm2::Signal::Bus(0, vec![])];
        circuit.types = vec![crate::vm2::Type {
            name: "outer".to_string(),
            fields: vec![crate::vm2::TypeField {
                name: "inner".to_string(),
                kind: crate::vm2::TypeFieldKind::Bus(7),
                offset: 0,
                base_type_size: 1,
                dims: vec![],
            }],
        }];

        let err = calc_vm2_err(&circuit);
        assert!(err.contains("Invalid type ID: 7"),
            "expected the nested bus-type guard to reject it, got: {err}");
    }

    #[test]
    fn calc_witness_rejects_truncated_vm2_immediate() {
        let circuit = minimal_vm2_circuit(vec![OpCode::PushI64 as u8], vec![]);
        let err = calc_vm2_err(&circuit);
        assert!(err.contains("Code range is out of bounds"),
            "expected truncated immediate to be rejected, got: {err}");
    }

    #[test]
    fn calc_witness_rejects_vm2_jump_target_out_of_range() {
        let mut code = vec![OpCode::Jump as u8];
        code.extend(100_i32.to_le_bytes());
        let circuit = minimal_vm2_circuit(code, vec![]);
        let err = calc_vm2_err(&circuit);
        assert!(err.contains("Code index is out of bounds"),
            "expected out-of-range jump target to be rejected, got: {err}");
    }

    #[test]
    fn calc_witness_rejects_vm2_component_index_out_of_range() {
        let mut code = Vec::new();
        push_i64(&mut code, 7);
        push_i64(&mut code, 0);
        code.push(OpCode::LoadCmpSignal as u8);

        let circuit = minimal_vm2_circuit(code, vec![]);
        let err = calc_vm2_err(&circuit);
        assert!(err.contains("Component index 7 is out of bounds"),
            "expected component-index guard to reject it, got: {err}");
    }

    #[test]
    fn calc_witness_rejects_vm2_stack_underflow() {
        let circuit = minimal_vm2_circuit(vec![OpCode::LoadSignal as u8], vec![]);
        let err = calc_vm2_err(&circuit);
        assert!(err.contains("Stack is empty"),
            "expected stack underflow to be rejected, got: {err}");
    }

    #[test]
    fn calc_witness_rejects_vm2_memory_load_out_of_range() {
        let mut code = Vec::new();
        push_i64(&mut code, 0);
        code.push(OpCode::FfLoad as u8);

        let circuit = minimal_vm2_circuit(code, vec![]);
        let err = calc_vm2_err(&circuit);
        assert!(err.contains("Memory address is out of bounds"),
            "expected memory bounds guard to reject it, got: {err}");
    }

    #[test]
    fn calc_witness_rejects_vm2_mreturn_memory_out_of_range() {
        let mut function_code = Vec::new();
        push_i64(&mut function_code, 0);
        push_i64(&mut function_code, 0);
        push_i64(&mut function_code, 1);
        function_code.push(OpCode::FfMReturn as u8);

        let mut code = vec![OpCode::FfMCall as u8];
        code.extend(0_u32.to_le_bytes());
        code.push(0);

        let mut circuit = minimal_vm2_circuit(code, vec![]);
        circuit.functions.push(Function {
            name: "return_memory".to_string(),
            code: function_code,
            ff_variable_names: vec![],
            i64_variable_names: vec![],
        });

        let err = calc_vm2_err(&circuit);
        assert!(err.contains("Memory address is out of bounds"),
            "expected FfMReturn memory guard to reject it, got: {err}");
    }

    #[test]
    fn calc_witness_rejects_vm2_witness_index_out_of_range() {
        let circuit = minimal_vm2_circuit(vec![], vec![3]);
        let err = calc_vm2_err(&circuit);
        assert!(err.contains("witness index"));
        assert!(err.contains("outside signal range"));
    }

    // The VM2 checks do not depend on the field: an artifact over the
    // BLS12-381 scalar field is rejected the same way as one over bn128.
    #[test]
    fn calc_witness_rejects_malformed_vm2_bls12381() {
        fn bls12381_circuit(circuit: Circuit<U254>) -> Circuit<U255> {
            Circuit {
                main_template_id: circuit.main_template_id,
                templates: circuit.templates,
                functions: circuit.functions,
                function_registry: circuit.function_registry,
                field: Field::new(bls12381_prime),
                witness: circuit.witness,
                signals_num: circuit.signals_num,
                input_infos: circuit.input_infos,
                types: circuit.types,
            }
        }

        fn calc(circuit: Circuit<U254>) -> Result<Vec<u8>, String> {
            let mut artifact = Vec::new();
            crate::storage::serialize_witnesscalc_vm2(
                &mut artifact, &bls12381_circuit(circuit)).unwrap();
            super::calc_witness("{}", &artifact).map_err(|e| e.to_string())
        }

        let wtns = calc(minimal_vm2_circuit(vec![], vec![0])).unwrap();
        let wtns = wtns_file::WtnsFile::<32>::read(wtns.as_slice()).unwrap();
        assert_eq!(
            bls12381_prime.to_le_bytes_vec().as_slice(),
            wtns.header.prime.as_bytes());
        assert_eq!(1, wtns.witness.0.len());

        let err = calc(minimal_vm2_circuit(vec![], vec![3])).unwrap_err();
        assert!(err.contains("witness index 3 outside signal range"), "{err}");

        let err = calc(minimal_vm2_circuit(
            vec![OpCode::LoadSignal as u8], vec![])).unwrap_err();
        assert!(err.contains("Stack is empty"), "{err}");

        let err = calc(minimal_vm2_circuit(
            vec![OpCode::PushI64 as u8], vec![])).unwrap_err();
        assert!(err.contains("Code range is out of bounds"), "{err}");

        let mut code = Vec::new();
        push_i64(&mut code, 0);
        code.push(OpCode::FfLoad as u8);
        let err = calc(minimal_vm2_circuit(code, vec![])).unwrap_err();
        assert!(err.contains("Memory address is out of bounds"), "{err}");

        let mut circuit = minimal_vm2_circuit(vec![], vec![]);
        circuit.templates[0].outputs = vec![crate::vm2::Signal::Bus(0, vec![])];
        circuit.types = vec![crate::vm2::Type {
            name: "b".to_string(),
            fields: vec![crate::vm2::TypeField {
                name: "f".to_string(),
                kind: crate::vm2::TypeFieldKind::Bus(0),
                offset: 0,
                base_type_size: 1,
                dims: vec![],
            }],
        }];
        let err = calc(circuit).unwrap_err();
        assert!(err.contains("cycle"), "{err}");

        let mut circuit = minimal_vm2_circuit(vec![], vec![]);
        circuit.templates.clear();
        let err = calc(circuit).unwrap_err();
        assert!(err.contains("Invalid template ID"), "{err}");
    }

    #[test]
    fn test_ok2() {
        let i: InputNode = InputNode {
            idx: 1,
        };
        let v = i.encode_to_vec();
        println!("{:?}", v.len());
    }

    #[test]
    fn test_deserialize_and_flatten_inputs() {
        let data = r#"{"v":{"a":1,"b":{"c":2},"d":[3,4]}}"#;
        let ff = Field::new(bn254_prime);
        let err = super::deserialize_and_flatten_inputs::<U254>(data.as_bytes(), &ff).unwrap_err();
        assert!(err.to_string().contains("value for key v must be an a number as a string, as a number of an array of strings or numbers"));

        let data = r#"{"v":"1", "b": [[1, "2"], [3]]}"#;
        let res = super::deserialize_and_flatten_inputs::<U254>(data.as_bytes(), &ff).unwrap();
        let mut want = HashMap::new();
        want.insert(String::from("v"), vec![U254::from(1)]);
        want.insert(String::from("b"), vec![
            U254::from(1),
            U254::from(2),
            U254::from(3)]);
        assert_eq!(res, want);
    }

    // The whole graph path for a prime other than bn128: build a graph over
    // the BLS12-381 scalar field, store it as a .wcd, and calculate the
    // witness through the public entry point.
    #[test]
    fn test_calc_witness_bls12381() {
        let mut nodes = Nodes::new(bls12381_prime, "bls12381", VecNodes::new());
        nodes.push_noopt(Node::Input(0)); // node 0: the constant-one signal
        nodes.push_noopt(Node::Input(1)); // node 1: a
        nodes.push_noopt(Node::Input(2)); // node 2: b
        let minus_one = (&nodes.ff).parse_str("-1").unwrap();
        let c = nodes.const_node_idx_from_value(minus_one);
        assert_eq!(3, c);
        nodes.push_noopt(Node::Op(Operation::Mul, 1, 2)); // node 4: a * b
        nodes.push_noopt(Node::Op(Operation::Add, 4, c)); // node 5: a * b - 1
        nodes.push_noopt(Node::Op(Operation::Shl, 1, 2)); // node 6: a << b

        let input_infos = vec![
            vm2::InputInfo {
                name: "a".to_string(),
                offset: 1,
                lengths: vec![],
                type_id: None,
            },
            vm2::InputInfo {
                name: "b".to_string(),
                offset: 2,
                lengths: vec![],
                type_id: None,
            },
        ];
        let witness_signals = [0, 5, 6, 1, 2];

        let mut wcd = Vec::new();
        serialize_witnesscalc_graph(
            &mut wcd, &nodes, &witness_signals, &input_infos, &[]).unwrap();

        // a = -1 = p - 1, the largest field element
        let wtns = super::calc_witness(r#"{"a": "-1", "b": 2}"#, &wcd).unwrap();

        let wtns = wtns_file::WtnsFile::<32>::read(wtns.as_slice()).unwrap();
        assert_eq!(32, wtns.header.field_size);
        assert_eq!(
            bls12381_prime.to_le_bytes_vec().as_slice(),
            wtns.header.prime.as_bytes());

        let got: Vec<String> = wtns.witness.0.iter()
            .map(|x| U255::try_from_le_slice(x.as_bytes()).unwrap().to_string())
            .collect();
        // Expected values computed outside this crate. The shift is where a
        // wrong field width would show: (a << 2) is cut to 255 bits before
        // it is reduced.
        let want = vec![
            "1",
            // a * b - 1 = p - 3
            "52435875175126190479447740508185965837690552500527637822603658699938581184510",
            // ((p - 1) << 2) & (2^255 - 1), reduced mod p
            "36055366844530468782434484519712001570857233003649705231228258787884630278144",
            // a = p - 1
            "52435875175126190479447740508185965837690552500527637822603658699938581184512",
            "2",
        ];
        assert_eq!(want, got);
    }

    // A .wcd the library can not load is an error for the caller: a panic
    // would abort a process that calls through the C API.
    #[test]
    fn test_calc_witness_unsupported_prime() {
        // 2^128 + 51 has 129 bits: no field type exists for it.
        let prime = U254::from_str_radix(
            "340282366920938463463374607431768211507", 10).unwrap();
        let nodes = Nodes::new(prime, "notacurve", VecNodes::new());
        let mut wcd = Vec::new();
        serialize_witnesscalc_graph(&mut wcd, &nodes, &[], &[], &[]).unwrap();

        let err = super::calc_witness("{}", &wcd).unwrap_err();
        assert_eq!("unsupported prime notacurve: 129 bits", err.to_string());
    }

    // A graph with one input signal and the witness [1, a, a * a], stored
    // as a .wcd file.
    fn graph_wcd<T: FieldOps + 'static>(
        prime: T, prime_str: &str, tweak: impl FnOnce(&mut Nodes<T, VecNodes>),
        witness_signals: &[usize]) -> Vec<u8> {

        let mut nodes = Nodes::new(prime, prime_str, VecNodes::new());
        nodes.push_noopt(Node::Input(0));
        nodes.push_noopt(Node::Input(1));
        nodes.push_noopt(Node::Op(Operation::Mul, 1, 1));
        tweak(&mut nodes);
        let input_infos = vec![
            vm2::InputInfo {
                name: "a".to_string(),
                offset: 1,
                lengths: vec![],
                type_id: None,
            },
        ];
        let mut wcd = Vec::new();
        serialize_witnesscalc_graph(
            &mut wcd, &nodes, witness_signals, &input_infos, &[]).unwrap();
        wcd
    }

    fn graph_err<T: FieldOps + 'static>(
        prime: T, prime_str: &str, tweak: impl FnOnce(&mut Nodes<T, VecNodes>),
        witness_signals: &[usize]) -> String {

        let wcd = graph_wcd(prime, prime_str, tweak, witness_signals);
        super::calc_witness(r#"{"a": 3}"#, &wcd).unwrap_err().to_string()
    }

    // A graph is evaluated by index: the references of a loaded graph are
    // checked first, for every field type.
    #[test]
    fn test_calc_witness_graph_bad_references() {
        fn check<T: FieldOps + 'static>(prime: T, prime_str: &str) {
            let wcd = graph_wcd(prime, prime_str, |_| {}, &[0, 1, 2]);
            super::calc_witness(r#"{"a": 3}"#, &wcd).unwrap();

            // A node may only use the nodes before it.
            assert_eq!(
                "node 3 refers to node 3 that is not before it",
                graph_err(prime, prime_str, |nodes| {
                    nodes.push_noopt(Node::UnoOp(UnoOperation::Neg, 3));
                }, &[0, 1, 2]));
            assert_eq!(
                "node 3 refers to node 7 that is not before it",
                graph_err(prime, prime_str, |nodes| {
                    nodes.push_noopt(Node::Op(Operation::Add, 1, 7));
                }, &[0, 1, 2]));
            assert_eq!(
                "node 3 refers to node 4 that is not before it",
                graph_err(prime, prime_str, |nodes| {
                    nodes.push_noopt(
                        Node::TresOp(TresOperation::TernCond, 0, 1, 4));
                }, &[0, 1, 2]));
            // The circuit has two input signals: the constant one and a.
            assert_eq!(
                "node 3 refers to input signal 2, the circuit has 2",
                graph_err(prime, prime_str, |nodes| {
                    nodes.push_noopt(Node::Input(2));
                }, &[0, 1, 2]));
            assert_eq!(
                "witness signal refers to node 3, the graph has 3",
                graph_err(prime, prime_str, |_| {}, &[0, 1, 3]));
        }

        check(bn254_prime, "bn128");
        check(bls12381_prime, "bls12381");
        check(
            <U64 as FieldOps>::from_str("18446744069414584321").unwrap(),
            "goldilocks");
    }

    // Any prefix of a graph file and any single damaged byte of it is either
    // an error or another loadable graph, never a panic.
    #[test]
    fn test_calc_witness_graph_damaged() {
        fn check<T: FieldOps + 'static>(prime: T, prime_str: &str) {
            let wcd = graph_wcd(prime, prime_str, |nodes| {
                let c = (&nodes.ff).parse_str("-1").unwrap();
                let c = nodes.const_node_idx_from_value(c);
                nodes.push_noopt(Node::Op(Operation::Div, 2, c));
                nodes.push_noopt(Node::UnoOp(UnoOperation::Neg, 4));
                nodes.push_noopt(
                    Node::TresOp(TresOperation::TernCond, 1, 4, 5));
            }, &[0, 1, 6]);
            super::calc_witness(r#"{"a": 3}"#, &wcd).unwrap();

            for len in 0..wcd.len() {
                assert!(
                    super::calc_witness(r#"{"a": 3}"#, &wcd[..len]).is_err(),
                    "{}: a file cut to {} bytes was loaded", prime_str, len);
            }

            for i in 0..wcd.len() {
                for x in [0x01, 0x80, 0xff] {
                    let mut wcd = wcd.clone();
                    wcd[i] ^= x;
                    let _ = super::calc_witness(r#"{"a": 3}"#, &wcd);
                }
            }
        }

        check(bn254_prime, "bn128");
        check(bls12381_prime, "bls12381");
        check(
            <U64 as FieldOps>::from_str("18446744069414584321").unwrap(),
            "goldilocks");
    }

    #[test]
    fn test_calc_witness_vm2_truncated() {
        for prime in [
            bn254_prime.to_le_bytes_vec(), bls12381_prime.to_le_bytes_vec()] {

            let mut wcd = crate::storage::WITNESSCALC_CVM_MAGIC.to_vec();
            assert!(super::calc_witness("{}", &wcd).is_err());

            wcd.push(prime.len() as u8);
            wcd.extend_from_slice(&prime);
            assert!(super::calc_witness("{}", &wcd).is_err());
        }
    }
}
