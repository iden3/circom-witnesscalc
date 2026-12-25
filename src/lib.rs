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
use std::io::{Cursor, Read};
use std::slice::from_raw_parts;
use anyhow::anyhow;
use sha2::{Digest, Sha256};
use byteorder::{LittleEndian, ReadBytesExt, WriteBytesExt};
use ruint::aliases::U256;
use ruint::ParseError;
use crate::graph::{evaluate_with_values, Nodes, NodesInterface, NodesStorage, VecNodes};
use wtns_file::FieldElement;
use ark_bn254::Fr;
use ark_ff::{BigInteger, PrimeField};
use indicatif::{ProgressBar, ProgressStyle};
use crate::field::{bls12381_prime, bn254_prime, Field, FieldOperations, FieldOps, U254, U255, U64};
use crate::storage::proto_deserializer::{deserialize_witnesscalc_graph_from_bytes, InputInfo};
use crate::storage::{deserialize_witnesscalc_vm2_body, read_witnesscalc_vm2_header, WITNESSCALC_CVM_MAGIC, WITNESSCALC_GRAPH_MAGIC_002, WITNESSCALC_GRAPH_MAGIC_001};
use crate::vm2::{execute, Circuit, Component};
use crate::vm2::InputInfoSliceExt;
use crate::vm2_setup::{build_component_tree, init_signals};

pub type InputSignalsInfo = HashMap<String, (usize, usize)>;

// Witness cache file layout (all integers are little-endian):
//   magic prefix | 3 ASCII digits of format version
//   u32 field element size in bytes | u32 prime size in bytes
//   u32 number of graph nodes | u32 number of flattened inputs
//   32 bytes SHA-256 of the .wcd file the cache was produced from
//   prime | node values | flattened input values
const WITNESS_CACHE_MAGIC_PREFIX: &[u8] = b"wtns.cache.";
const WITNESS_CACHE_VERSION: &[u8; 3] = b"002";
const GRAPH_HASH_LEN: usize = 32;

pub struct CalcWitnessOptions<'a> {
    pub reuse_cache: Option<&'a [u8]>,
    pub generate_cache: bool,
}

impl<'a> Default for CalcWitnessOptions<'a> {
    fn default() -> Self {
        Self {
            reuse_cache: None,
            generate_cache: false,
        }
    }
}

pub struct CalcWitnessResult {
    pub witness: Vec<u8>,
    pub cache: Option<Vec<u8>>,
}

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

pub fn calc_witness_with_cache<'a>(
    inputs: &str,
    wcd_data: &[u8],
    options: CalcWitnessOptions<'a>,
) -> Result<CalcWitnessResult, Box<dyn std::error::Error>> {
    if wcd_data.starts_with(WITNESSCALC_GRAPH_MAGIC_002) ||
        wcd_data.starts_with(WITNESSCALC_GRAPH_MAGIC_001) {
        calc_witness_graph(inputs, wcd_data, options)
    } else if wcd_data.starts_with(WITNESSCALC_CVM_MAGIC) {
        if options.reuse_cache.is_some() || options.generate_cache {
            return Err("Witness cache is not supported for VM circuits".into());
        }
        let witness = calc_witness_vm2_buf(wcd_data, inputs)?;
        Ok(CalcWitnessResult { witness, cache: None })
    } else {
        Err("Unknown WCD file format".into())
    }
}

pub fn calc_witness(
    inputs: &str,
    wcd_data: &[u8]) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    let result = calc_witness_with_cache(inputs, wcd_data, CalcWitnessOptions::default())?;
    Ok(result.witness)
}

fn calc_witness_graph(
    inputs: &str,
    graph_data: &[u8],
    options: CalcWitnessOptions) -> Result<CalcWitnessResult, Box<dyn std::error::Error>> {

    let start = std::time::Instant::now();
    let (nodes, signals, input_info): (Box<dyn NodesInterface>, Vec<usize>, InputInfo) =
        deserialize_witnesscalc_graph_from_bytes(graph_data)?;
    println!("Graph loaded in {:?}", start.elapsed());

    let start = std::time::Instant::now();
    // let mut inputs_buffer = get_inputs_buffer(nodes.get_inputs_size());
    // populate_inputs(&inputs, &input_mapping, &mut inputs_buffer);
    println!("Inputs populated in {:?}", start.elapsed());

    let reuse_cache = options.reuse_cache;
    let generate_cache = options.generate_cache;
    // The cached node values are only valid for the exact graph they were
    // computed with, so the cache is bound to the hash of the .wcd file.
    let graph_hash: [u8; GRAPH_HASH_LEN] = if reuse_cache.is_some() || generate_cache {
        Sha256::digest(graph_data).into()
    } else {
        [0u8; GRAPH_HASH_LEN]
    };

    // The field type was chosen by the deserializer from the prime's bit
    // length: U254 for bn128 and grumpkin, U255 for bls12381, U64 for
    // goldilocks.
    let nodes = nodes.as_any();
    if let Some(nodes) = nodes.downcast_ref::<Nodes<U254, VecNodes>>() {
        let result = calc_witness_typed(
            nodes, inputs, &signals, &input_info, &graph_hash,
            reuse_cache, generate_cache)?;
        Ok(CalcWitnessResult {
            witness: witness(result.witness_values, nodes.prime())?,
            cache: result.cache_bytes,
        })
    } else if let Some(nodes) = nodes.downcast_ref::<Nodes<U255, VecNodes>>() {
        let result = calc_witness_typed(
            nodes, inputs, &signals, &input_info, &graph_hash,
            reuse_cache, generate_cache)?;
        Ok(CalcWitnessResult {
            witness: witness(result.witness_values, nodes.prime())?,
            cache: result.cache_bytes,
        })
    } else if let Some(nodes) = nodes.downcast_ref::<Nodes<U64, VecNodes>>() {
        let result = calc_witness_typed(
            nodes, inputs, &signals, &input_info, &graph_hash,
            reuse_cache, generate_cache)?;
        Ok(CalcWitnessResult {
            witness: witness(result.witness_values, nodes.prime())?,
            cache: result.cache_bytes,
        })
    } else {
        Err(anyhow!("Invalid nodes type").into())
    }
}

fn calc_witness_typed<T: FieldOps + 'static, NS: NodesStorage + 'static>(
    nodes: &Nodes<T, NS>, inputs: &str, signals: &[usize],
    inputs_info: &InputInfo, graph_hash: &[u8; GRAPH_HASH_LEN],
    reuse_cache: Option<&[u8]>,
    generate_cache: bool) -> Result<TypedWitnessResult<T>, Box<dyn std::error::Error>> {

    let flattened_inputs = match inputs_info {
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
    let prime_bytes = T::to_le_bytes(&nodes.prime());

    let (witness_values, node_values) = if let Some(cache_bytes) = reuse_cache {
        let cache = GraphCacheValues::deserialize(
            cache_bytes, &prime_bytes, graph_hash, nodes.len(),
            flattened_inputs.len())?;
        evaluate_with_cache(
            &nodes.ff, &nodes.nodes, &flattened_inputs,
            &cache, signals, &nodes.constants)
    } else {
        evaluate_with_values(
            &nodes.ff, &nodes.nodes, &flattened_inputs, signals,
            &nodes.constants)
    };

    let cache_bytes = if generate_cache {
        Some(GraphCacheValues::serialize(
            &flattened_inputs, &node_values, &prime_bytes, graph_hash)?)
    } else {
        None
    };

    Ok(TypedWitnessResult {
        witness_values,
        cache_bytes,
    })
}

struct TypedWitnessResult<T: FieldOps> {
    witness_values: Vec<T>,
    cache_bytes: Option<Vec<u8>>,
}

struct GraphCacheValues<T: FieldOps> {
    inputs: Vec<T>,
    node_values: Vec<T>,
}

impl<T: FieldOps> GraphCacheValues<T> {
    fn serialize(
        inputs: &[T], node_values: &[T], prime_bytes: &[u8],
        graph_hash: &[u8; GRAPH_HASH_LEN]) -> Result<Vec<u8>, Box<dyn std::error::Error>> {
        let mut buf = Vec::new();
        buf.extend_from_slice(WITNESS_CACHE_MAGIC_PREFIX);
        buf.extend_from_slice(WITNESS_CACHE_VERSION);
        buf.write_u32::<LittleEndian>(T::BYTES as u32)?;
        buf.write_u32::<LittleEndian>(prime_bytes.len() as u32)?;
        buf.write_u32::<LittleEndian>(u32::try_from(node_values.len())
            .map_err(|_| anyhow!("Too many graph nodes for the witness cache format"))?)?;
        buf.write_u32::<LittleEndian>(u32::try_from(inputs.len())
            .map_err(|_| anyhow!("Too many inputs for the witness cache format"))?)?;
        buf.extend_from_slice(graph_hash);
        buf.extend_from_slice(prime_bytes);
        for value in node_values {
            let mut bytes = value.to_le_bytes();
            if bytes.len() != T::BYTES {
                bytes.resize(T::BYTES, 0);
            }
            buf.extend_from_slice(&bytes);
        }
        for value in inputs {
            let mut bytes = value.to_le_bytes();
            if bytes.len() != T::BYTES {
                bytes.resize(T::BYTES, 0);
            }
            buf.extend_from_slice(&bytes);
        }
        Ok(buf)
    }

    fn deserialize(
        data: &[u8], expected_prime: &[u8],
        expected_graph_hash: &[u8; GRAPH_HASH_LEN], node_len: usize,
        input_len: usize) -> Result<Self, Box<dyn std::error::Error>> {
        let magic_len = WITNESS_CACHE_MAGIC_PREFIX.len() + WITNESS_CACHE_VERSION.len();
        if data.len() < magic_len {
            return Err(anyhow!("Witness cache file is too short").into());
        }
        let mut cursor = Cursor::new(data);
        let mut magic = vec![0u8; magic_len];
        cursor.read_exact(&mut magic)?;
        if !magic.starts_with(WITNESS_CACHE_MAGIC_PREFIX) {
            return Err(anyhow!("Invalid witness cache file").into());
        }
        let version = &magic[WITNESS_CACHE_MAGIC_PREFIX.len()..];
        if version != WITNESS_CACHE_VERSION {
            return Err(anyhow!(
                "Unsupported witness cache version {} (expected {}), regenerate the cache",
                String::from_utf8_lossy(version),
                String::from_utf8_lossy(WITNESS_CACHE_VERSION)).into());
        }
        let field_bytes = cursor.read_u32::<LittleEndian>()? as usize;
        if field_bytes != T::BYTES {
            return Err(anyhow!("Witness cache field size mismatch").into());
        }
        let prime_len = cursor.read_u32::<LittleEndian>()? as usize;
        let stored_nodes = cursor.read_u32::<LittleEndian>()? as usize;
        let stored_inputs = cursor.read_u32::<LittleEndian>()? as usize;
        if stored_nodes != node_len {
            return Err(anyhow!(
                "Witness cache node count mismatch (expected {}, got {})",
                node_len, stored_nodes).into());
        }
        if stored_inputs != input_len {
            return Err(anyhow!(
                "Witness cache input count mismatch (expected {}, got {})",
                input_len, stored_inputs).into());
        }
        let mut graph_hash = [0u8; GRAPH_HASH_LEN];
        cursor.read_exact(&mut graph_hash)?;
        if &graph_hash != expected_graph_hash {
            return Err(anyhow!(
                "Witness cache was generated for a different circuit graph (.wcd hash mismatch)").into());
        }
        if prime_len != expected_prime.len() {
            return Err(anyhow!("Witness cache field prime mismatch").into());
        }
        let mut prime_bytes = vec![0u8; prime_len];
        cursor.read_exact(&mut prime_bytes)?;
        if prime_bytes != expected_prime {
            return Err(anyhow!("Witness cache field prime mismatch").into());
        }
        // The counts are equal to the ones of the loaded graph at this point.
        // Check the file holds exactly that many values before allocating.
        let want_len = stored_nodes.checked_add(stored_inputs)
            .and_then(|n| n.checked_mul(field_bytes))
            .and_then(|n| n.checked_add(cursor.position() as usize));
        if want_len != Some(data.len()) {
            return Err(anyhow!(
                "Witness cache file is truncated or has trailing data (expected {:?} bytes, got {})",
                want_len, data.len()).into());
        }
        let mut node_values = Vec::with_capacity(stored_nodes);
        let mut buf = vec![0u8; field_bytes];
        for _ in 0..stored_nodes {
            cursor.read_exact(&mut buf)?;
            if !le_bytes_lt(&buf, &prime_bytes) {
                return Err(anyhow!("Witness cache contains a value that is not a field element").into());
            }
            let value = T::from_le_bytes(&buf).map_err(|e| -> Box<dyn std::error::Error> { e })?;
            node_values.push(value);
        }
        let mut inputs = Vec::with_capacity(stored_inputs);
        for _ in 0..stored_inputs {
            cursor.read_exact(&mut buf)?;
            if !le_bytes_lt(&buf, &prime_bytes) {
                return Err(anyhow!("Witness cache contains a value that is not a field element").into());
            }
            let value = T::from_le_bytes(&buf).map_err(|e| -> Box<dyn std::error::Error> { e })?;
            inputs.push(value);
        }
        Ok(Self { inputs, node_values })
    }
}

// Compares two little-endian encoded numbers of the same byte length.
// The check is done on bytes before the conversion to a field type because
// the conversion may panic for a value that does not fit the type.
fn le_bytes_lt(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().rev().lt(b.iter().rev())
}

fn evaluate_with_cache<T: FieldOps, F: FieldOperations<Type = T>, NS: NodesStorage>(
    ff: F, nodes: &NS, inputs: &[T], cache: &GraphCacheValues<T>,
    outputs: &[usize], constants: &[T]) -> (Vec<T>, Vec<T>)
where Vec<T>: FromIterator<<F as FieldOperations>::Type> {
    assert_eq!(cache.node_values.len(), nodes.len());
    assert_eq!(cache.inputs.len(), inputs.len());
    let mut values = Vec::with_capacity(nodes.len());
    let mut dirty = Vec::with_capacity(nodes.len());

    for i in 0..nodes.len() {
        let node = nodes.get(i).unwrap();
        match node {
            graph::Node::Unknown => panic!("Unknown node"),
            graph::Node::Constant(idx) => {
                values.push(constants[idx]);
                dirty.push(false);
            }
            graph::Node::Input(idx) => {
                let new_val = inputs[idx];
                let old_val = cache.inputs[idx];
                let changed = new_val != old_val;
                let value = if changed {
                    new_val
                } else {
                    cache.node_values[i]
                };
                values.push(value);
                dirty.push(changed);
            }
            graph::Node::Op(op, a, b) => {
                let changed = dirty[a] || dirty[b];
                if changed {
                    let value = ff.op_duo(op, values[a], values[b]);
                    values.push(value);
                } else {
                    values.push(cache.node_values[i]);
                }
                dirty.push(changed);
            }
            graph::Node::UnoOp(op, a) => {
                let changed = dirty[a];
                if changed {
                    let value = ff.op_uno(op, values[a]);
                    values.push(value);
                } else {
                    values.push(cache.node_values[i]);
                }
                dirty.push(changed);
            }
            graph::Node::TresOp(op, a, b, c) => {
                let changed = dirty[a] || dirty[b] || dirty[c];
                if changed {
                    let value = ff.op_tres(op, values[a], values[b], values[c]);
                    values.push(value);
                } else {
                    values.push(cache.node_values[i]);
                }
                dirty.push(changed);
            }
        }
    }

    let witness = outputs.iter().map(|&i| values[i]).collect();
    (witness, values)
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
    let mut inputs = vec![T::zero(); inputs_len];
    inputs[0] = T::one();
    let mut inputs_filled = 1;
    for (key, value) in input_list {
        match inputs_info.get(key) {
            None => {
                return Err(anyhow!("Invalid input signal name for the circuit: {}", key).into());
            }
            Some(&(offset, len)) => {
                if len != value.len() {
                    return Err(anyhow!("Invalid input signal {} length: {}", key, len).into());
                }
                for (i, v) in value.iter().enumerate() {
                    inputs[offset + i] = *v;
                    inputs_filled += 1;
                }
            }
        }
    };

    if inputs_filled != inputs_len {
        return Err(anyhow!("Invalid input signal count: {}, expected {}", inputs_filled, inputs_len).into());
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
    let signals_num = min_offset + inputs_size;
    let mut component = Component::new(0, 0, vec![], inputs_size, signals_num);
    let inputs_cursor = Cursor::new(inputs_json.as_bytes());
    init_signals(inputs_cursor, ff, types, input_info, &mut component)?;
    let mut component_signals = Vec::with_capacity(signals_num);
    component.write_all_signals(&mut component_signals);

    let mut inputs = Vec::with_capacity(inputs_size + 1);
    inputs.push(T::one());
    inputs.extend(
        component_signals.iter()
            .skip(min_offset)
            .take(inputs_size)
            .map(|x| x.expect(
                "[assertion] init_signals should not allow None input signals")));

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

    let mut component_tree = build_component_tree(
        circuit.main_template_id, &circuit.templates);

    init_signals(
        inputs_json, &circuit.field, &circuit.types, &circuit.input_infos,
        &mut component_tree)?;

    #[cfg(feature = "debug_vm2")]
    vm2_setup::debug_component_tree(&component_tree, &circuit.templates);

    let start = std::time::Instant::now();
    execute(circuit, &circuit.field, &mut component_tree)
        .map_err(|e| -> Box<dyn std::error::Error> { e })?;
    println!("VM2 executed in {:?}", start.elapsed());

    let witness_signals = witness_signals(&component_tree, &circuit.witness);
    let wtns_data = witness(witness_signals, circuit.field.prime)?;

    w.write_all(&wtns_data)?;
    w.flush()?;

    Ok(())
}

fn witness_signals<T: FieldOps>(
    component_tree: &vm2::Component<T>,
    witness_signals: &[usize]) -> Vec<T> {

    let start = std::time::Instant::now();
    let signals_num = component_tree.total_signals_len() + 1;
    let mut signals = Vec::with_capacity(signals_num);
    signals.push(Some(T::one()));
    component_tree.write_all_signals(&mut signals);

    let mut witness: Vec<T> = Vec::with_capacity(witness_signals.len());
    for idx in witness_signals {
        witness.push(signals[*idx].unwrap_or_else(T::zero));
    }

    println!(
        "Witness signals gathered in {:?}. Total signals: {}, witness signals: {}.",
        start.elapsed(), signals_num, witness.len());

    witness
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
    use crate::graph::{Node, Nodes, NodesInterface, Operation, VecNodes};
    use crate::storage::serialize_witnesscalc_graph;
    use crate::vm2;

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

    // Builds a small graph .wcd with inputs a, b, c. If `swap` is set, the
    // Mul and Add operations are swapped: the graph has the same number of
    // nodes and inputs but calculates different values.
    fn cache_test_wcd(swap: bool) -> Vec<u8> {
        cache_test_wcd_over(bn254_prime, "bn128", swap)
    }

    // The same graph over the field with the given prime.
    fn cache_test_wcd_over<T: crate::field::FieldOps + 'static>(
        prime: T, prime_name: &str, swap: bool) -> Vec<u8> {
        use crate::graph::{Node, Nodes, NodesInterface, Operation, TresOperation, UnoOperation, VecNodes};
        let (op1, op2) = if swap {
            (Operation::Add, Operation::Mul)
        } else {
            (Operation::Mul, Operation::Add)
        };
        let mut nodes = Nodes::new(prime, prime_name, VecNodes::new());
        let one = nodes.const_node_idx_from_value(T::one());
        let a = nodes.push_noopt(Node::Input(1)).0;
        let b = nodes.push_noopt(Node::Input(2)).0;
        let c = nodes.push_noopt(Node::Input(3)).0;
        let ab = nodes.push_noopt(Node::Op(op1, a, b)).0;
        let abc = nodes.push_noopt(Node::Op(op2, ab, c)).0;
        let neg_c = nodes.push_noopt(Node::UnoOp(UnoOperation::Neg, c)).0;
        let sq_b = nodes.push_noopt(Node::Op(Operation::Mul, b, b)).0;
        let tern = nodes.push_noopt(
            Node::TresOp(TresOperation::TernCond, a, abc, neg_c)).0;
        let witness_signals = vec![one, tern, sq_b, abc, a, b, c];
        let input_infos = ["a", "b", "c"].iter().enumerate()
            .map(|(i, name)| crate::vm2::InputInfo {
                name: name.to_string(),
                offset: i + 1,
                lengths: vec![],
                type_id: None,
            })
            .collect::<Vec<_>>();
        let mut wcd = Vec::new();
        crate::storage::serialize_witnesscalc_graph(
            &mut wcd, &nodes, &witness_signals, &input_infos, &[]).unwrap();
        wcd
    }

    fn cache_test_run(
        wcd: &[u8], inputs: &str, reuse_cache: Option<&[u8]>) -> super::CalcWitnessResult {
        super::calc_witness_with_cache(
            inputs, wcd,
            super::CalcWitnessOptions { reuse_cache, generate_cache: true }).unwrap()
    }

    fn cache_test_err(wcd: &[u8], inputs: &str, cache: &[u8]) -> String {
        match super::calc_witness_with_cache(
            inputs, wcd,
            super::CalcWitnessOptions { reuse_cache: Some(cache), generate_cache: false }) {
            Ok(_) => panic!("cache must be rejected"),
            Err(e) => e.to_string(),
        }
    }

    const CACHE_TEST_INPUTS: &str = r#"{"a": "3", "b": "5", "c": "7"}"#;

    #[test]
    fn test_witness_cache_round_trip() {
        let wcd = cache_test_wcd(false);
        let base = cache_test_run(&wcd, CACHE_TEST_INPUTS, None);
        assert_eq!(base.witness, super::calc_witness(CACHE_TEST_INPUTS, &wcd).unwrap());
        let cache = base.cache.as_deref().unwrap();

        let cases = [
            // no input changed
            CACHE_TEST_INPUTS,
            // one input changed
            r#"{"a": "3", "b": "11", "c": "7"}"#,
            r#"{"a": "0", "b": "5", "c": "7"}"#,
            // all inputs changed
            r#"{"a": "0", "b": "13", "c": "17"}"#,
            r#"{"a": "19", "b": "13", "c": "17"}"#,
        ];
        for inputs in cases {
            let cold = cache_test_run(&wcd, inputs, None);
            let cached = cache_test_run(&wcd, inputs, Some(cache));
            assert_eq!(cold.witness, cached.witness, "inputs: {}", inputs);
            // the cache generated from the cached run holds the same node
            // values as the one from the cold run
            assert_eq!(cold.cache, cached.cache, "inputs: {}", inputs);
        }
        // sanity: the test inputs do produce different witnesses
        assert_ne!(base.witness, cache_test_run(&wcd, cases[1], None).witness);
    }

    #[test]
    fn test_witness_cache_other_graph_rejected() {
        let wcd = cache_test_wcd(false);
        let wcd2 = cache_test_wcd(true);
        let res = cache_test_run(&wcd, CACHE_TEST_INPUTS, None);
        let res2 = cache_test_run(&wcd2, CACHE_TEST_INPUTS, None);
        let cache = res.cache.unwrap();
        // the graphs have equal node and input counts but are different
        assert_eq!(cache.len(), res2.cache.unwrap().len());
        assert_ne!(res.witness, res2.witness);

        let err = cache_test_err(&wcd2, CACHE_TEST_INPUTS, &cache);
        assert!(err.contains("different circuit graph"), "{}", err);
    }

    #[test]
    fn test_witness_cache_corrupt_rejected() {
        let wcd = cache_test_wcd(false);
        let cache = cache_test_run(&wcd, CACHE_TEST_INPUTS, None).cache.unwrap();

        // truncated at every possible length
        for len in 0..cache.len() {
            cache_test_err(&wcd, CACHE_TEST_INPUTS, &cache[..len]);
        }

        let mut c = cache.clone();
        c.push(0);
        let err = cache_test_err(&wcd, CACHE_TEST_INPUTS, &c);
        assert!(err.contains("truncated or has trailing data"), "{}", err);

        let mut c = cache.clone();
        c[0] ^= 1;
        let err = cache_test_err(&wcd, CACHE_TEST_INPUTS, &c);
        assert!(err.contains("Invalid witness cache file"), "{}", err);

        // previous format version
        let mut c = cache.clone();
        c[..14].copy_from_slice(b"wtns.cache.001");
        let err = cache_test_err(&wcd, CACHE_TEST_INPUTS, &c);
        assert!(err.contains("Unsupported witness cache version"), "{}", err);

        // header: magic (14), field size, prime size, nodes count, inputs count
        for (offset, msg) in [
            (14, "field size mismatch"), (18, "prime mismatch"),
            (22, "node count mismatch"), (26, "input count mismatch")] {
            let mut c = cache.clone();
            c[offset] ^= 1;
            let err = cache_test_err(&wcd, CACHE_TEST_INPUTS, &c);
            assert!(err.contains(msg), "{}", err);
            // a huge count must be rejected without allocating for it
            let mut c = cache.clone();
            c[offset..offset + 4].copy_from_slice(&[0xff; 4]);
            let err = cache_test_err(&wcd, CACHE_TEST_INPUTS, &c);
            assert!(err.contains(msg), "{}", err);
        }

        let mut c = cache.clone();
        c[30 + 32] ^= 1;
        let err = cache_test_err(&wcd, CACHE_TEST_INPUTS, &c);
        assert!(err.contains("prime mismatch"), "{}", err);

        // the first node value and the last input value are set to the prime
        let values_start = 30 + 32 + 32;
        for offset in [values_start, cache.len() - 32] {
            let mut c = cache.clone();
            c[offset..offset + 32].copy_from_slice(&bn254_prime.to_le_bytes_vec());
            let err = cache_test_err(&wcd, CACHE_TEST_INPUTS, &c);
            assert!(err.contains("not a field element"), "{}", err);
            let mut c = cache.clone();
            c[offset..offset + 32].copy_from_slice(&[0xff; 32]);
            cache_test_err(&wcd, CACHE_TEST_INPUTS, &c);
        }
    }

    // The cache over the other field types: U255 for bls12381 and U64 for
    // goldilocks. With a = 0 the first output is -c, a value close to the
    // prime: for bls12381 it does not fit the 254 bits of the bn128 type.
    fn cache_test_other_field<T: crate::field::FieldOps + 'static>(
        prime: T, prime_name: &str) {
        let field_bytes = T::BYTES;
        let prime_bytes = prime.to_le_bytes();
        assert_eq!(field_bytes, prime_bytes.len());

        let wcd = cache_test_wcd_over(prime, prime_name, false);
        let base = cache_test_run(&wcd, CACHE_TEST_INPUTS, None);
        assert_eq!(base.witness, super::calc_witness(CACHE_TEST_INPUTS, &wcd).unwrap());
        let cache = base.cache.as_deref().unwrap();
        // header: magic (14), field size, prime size, nodes count, inputs
        // count, graph hash (32), prime
        assert_eq!(field_bytes as u32, u32::from_le_bytes(cache[14..18].try_into().unwrap()));
        assert_eq!(field_bytes as u32, u32::from_le_bytes(cache[18..22].try_into().unwrap()));
        let values_start = 30 + 32 + field_bytes;
        assert_eq!(prime_bytes.as_slice(), &cache[30 + 32..values_start]);

        let cases = [
            CACHE_TEST_INPUTS,
            r#"{"a": "3", "b": "11", "c": "7"}"#,
            r#"{"a": "0", "b": "5", "c": "7"}"#,
            r#"{"a": "0", "b": "13", "c": "17"}"#,
            r#"{"a": "-1", "b": "-2", "c": "-3"}"#,
        ];
        for inputs in cases {
            let cold = cache_test_run(&wcd, inputs, None);
            let cached = cache_test_run(&wcd, inputs, Some(cache));
            assert_eq!(cold.witness, cached.witness, "{}, inputs: {}", prime_name, inputs);
            assert_eq!(cold.cache, cached.cache, "{}, inputs: {}", prime_name, inputs);
            // a cache that holds values close to the prime is reused too
            let cached = cache_test_run(
                &wcd, CACHE_TEST_INPUTS, Some(cold.cache.as_deref().unwrap()));
            assert_eq!(base.witness, cached.witness, "{}, inputs: {}", prime_name, inputs);
            assert_eq!(base.cache, cached.cache, "{}, inputs: {}", prime_name, inputs);
        }
        assert_ne!(base.witness, cache_test_run(&wcd, cases[1], None).witness);

        // the witness is over this field: -c is p - 7 for a = 0
        let wtns = cache_test_run(&wcd, cases[2], Some(cache)).witness;
        let mut want = prime_bytes.clone();
        let mut borrow = 7u8;
        for b in want.iter_mut() {
            let (v, overflow) = b.overflowing_sub(borrow);
            *b = v;
            borrow = overflow as u8;
        }
        assert_eq!(0, borrow);
        // .wtns: 12 bytes of file header, 12 of the section 1 header, field
        // size, prime, 4 for the witness length, 12 of the section 2 header,
        // then the witness: the constant one and the first output.
        let outputs_start = 12 + 12 + 4 + field_bytes + 4 + 12;
        assert_eq!(&wtns[28..28 + field_bytes], prime_bytes.as_slice());
        assert_eq!(
            &wtns[outputs_start + field_bytes..outputs_start + 2 * field_bytes],
            want.as_slice());

        // a value that is not less than the prime is rejected, also one that
        // does not fit the field type
        for offset in [values_start, cache.len() - field_bytes] {
            let mut c = cache.to_vec();
            c[offset..offset + field_bytes].copy_from_slice(&prime_bytes);
            let err = cache_test_err(&wcd, CACHE_TEST_INPUTS, &c);
            assert!(err.contains("not a field element"), "{}", err);
            let mut c = cache.to_vec();
            c[offset..offset + field_bytes].fill(0xff);
            let err = cache_test_err(&wcd, CACHE_TEST_INPUTS, &c);
            assert!(err.contains("not a field element"), "{}", err);
        }

        // the cache of the same circuit over another field is rejected
        let other = cache_test_run(&cache_test_wcd(false), CACHE_TEST_INPUTS, None);
        let err = cache_test_err(&wcd, CACHE_TEST_INPUTS, other.cache.as_deref().unwrap());
        assert!(
            err.contains("different circuit graph") || err.contains("field size mismatch"),
            "{}", err);
    }

    #[test]
    fn test_witness_cache_bls12381() {
        cache_test_other_field(bls12381_prime, "bls12381");
    }

    #[test]
    fn test_witness_cache_goldilocks() {
        // 2^64 - 2^32 + 1
        cache_test_other_field(
            crate::field::U64::new(0xffff_ffff_0000_0001), "goldilocks");
    }
}
