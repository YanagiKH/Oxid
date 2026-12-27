use alloc::bytes::ByteBuf;
use alloc::bytes::GrowStatus;
use alloc::bytes::new;
use alloc::bytes::len;
use alloc::bytes::allocation_id;
use alloc::bytes::try_resize;
use alloc::bytes::truncate;
use alloc::vec::Vec;
use alloc::vec::new as new_values;
use alloc::vec::len as value_len;
use alloc::vec::try_resize as resize_values;
use alloc::vec::try_reserve as reserve_views;
use alloc::vec::push_reserved;
use crate::view::Layout;
use crate::Tensor;
use crate::TensorResult;
use crate::Error;

pub struct Graph { nodes: ByteBuf, arena: Vec<f64>, views: Vec<Layout>, identity: i64, has_gradients: bool, tracking: bool }
// The arena may move as the graph grows. Offsets and shapes stay fixed.
pub struct Variable { index: i32, graph_identity: i64, rows: i32, columns: i32, start: i32, gradient_start: i32 }

pub fn create() -> Graph { return Graph { nodes: new(), arena: new_values::<f64>(), views: new_values::<Layout>(), identity: 0i64, has_gradients: false, tracking: true }; }
pub fn no_grad() -> Graph { return Graph { nodes: new(), arena: new_values::<f64>(), views: new_values::<Layout>(), identity: 0i64, has_gradients: false, tracking: false }; }
pub fn count(graph: &Graph) -> i32 {
    if graph.tracking { return len(&*graph.nodes) / 32; }
    return len(&*graph.nodes);
}

fn word(bytes: &[u8], index: i32) -> i32 {
    let mut bits = 0u32;
    for offset in 0..4 {
        let byte = bytes[index * 4 + offset];
        bits = bits | (byte.to_u32_checked() << (offset * 8));
    }
    return bits.to_i32_checked();
}

fn put_word(bytes: &mut [u8], index: i32, number: i32) -> () {
    let bits = number.to_u32_checked();
    for offset in 0..4 {
        let byte = (bits >> (offset * 8)) & 255u32;
        bytes[index * 4 + offset] = byte.to_u8_checked();
    }
    return;
}

fn node_field(nodes: &[u8], index: i32, field: i32) -> i32 {
    return word(&*nodes, (index - 1) * 8 + field);
}

fn live(graph: &Graph, variable: &Variable) -> bool {
    return variable.graph_identity == graph.identity && variable.index > 0 && variable.index <= count(&*graph);
}

fn write_node(bytes: &mut [u8], index: i32, operation: i32, left: i32, right: i32, rows: i32, columns: i32, value_start: i32, gradient_start: i32, bias: i32) -> () {
    let start = (index - 1) * 8;
    put_word(&mut *bytes, start, operation);
    put_word(&mut *bytes, start + 1, left);
    put_word(&mut *bytes, start + 2, right);
    put_word(&mut *bytes, start + 3, rows);
    put_word(&mut *bytes, start + 4, columns);
    put_word(&mut *bytes, start + 5, value_start);
    put_word(&mut *bytes, start + 6, gradient_start);
    put_word(&mut *bytes, start + 7, bias);
    return;
}

fn append(graph: &mut Graph, operation: i32, left: i32, right: i32, rows: i32, columns: i32) -> TensorResult<Variable>{
    return append_node(&mut *graph, operation, left, right, rows, columns, 0);
}

// Field 7 holds an optional bias node. The gradient follows the values
// immediately, so their offset difference gives the element count.
fn node_elements(nodes: &[u8], index: i32) -> i32 {
    return node_field(&*nodes, index, 6) - node_field(&*nodes, index, 5);
}

fn append_node(graph: &mut Graph, operation: i32, left: i32, right: i32, rows: i32, columns: i32, bias: i32) -> TensorResult<Variable>{
    return append_saved(&mut *graph, operation, left, right, rows, columns, bias, 0);
}

fn append_saved(graph: &mut Graph, operation: i32, left: i32, right: i32, rows: i32, columns: i32, bias: i32, saved: i32) -> TensorResult<Variable>{
    let node_bytes = len(&*graph.nodes);
    let arena_elements = value_len(&*graph.arena);
    if rows < 0 || columns < 0 { return TensorResult::<Variable>:: Err(Error::NegativeShape); }
    if rows != 0 {
        if columns > 268435455 / rows { return TensorResult::<Variable>:: Err(Error::SizeOverflow); }
    }
    let elements = rows * columns;
    let remaining = 268435455 - arena_elements;
    if elements > remaining || node_bytes > 2147483615 { return TensorResult::<Variable>::Err(Error::GraphCapacity); }
    let mut needed = elements;
    if graph.tracking {
        if saved > remaining || elements > (remaining - saved) / 2 { return TensorResult::<Variable>::Err(Error::GraphCapacity); }
        needed = elements * 2 + saved;
    }
    // Inference keeps one byte per live handle for identity and count.
    let index = count(&*graph) + 1;
    let mut record_bytes = 1;
    if graph.tracking { record_bytes = 32; }
    let grown_nodes = try_resize(&mut *graph.nodes, node_bytes + record_bytes, 0u8);
    match grown_nodes {
        GrowStatus::Ok => {},
        GrowStatus::CapacityOverflow => { return TensorResult::<Variable>:: Err(Error::GraphCapacity); },
        GrowStatus::AllocationFailed => { return TensorResult::<Variable>:: Err(Error::AllocationFailed); },
        GrowStatus::MemoryLimit => { return TensorResult::<Variable>:: Err(Error::MemoryLimit); }
    }
    let grown_arena = resize_values(&mut *graph.arena, arena_elements + needed, 0.0);
    match grown_arena {
        GrowStatus::Ok => {},
        GrowStatus::CapacityOverflow => {
            truncate(&mut *graph.nodes, node_bytes);
            return TensorResult::<Variable>:: Err(Error::GraphCapacity);
        },
        GrowStatus::AllocationFailed => {
            truncate(&mut *graph.nodes, node_bytes);
            return TensorResult::<Variable>:: Err(Error::AllocationFailed);
        },
        GrowStatus::MemoryLimit => {
            truncate(&mut *graph.nodes, node_bytes);
            return TensorResult::<Variable>:: Err(Error::MemoryLimit);
        }
    }
    if graph.tracking {
        write_node(&mut *graph.nodes, index, operation, left, right, rows, columns, arena_elements, arena_elements + elements, bias);
    }
    if graph.identity == 0i64 { graph.identity = allocation_id(&*graph.nodes); }
    return TensorResult::Ok(Variable { index: index, graph_identity: graph.identity, rows: rows, columns: columns, start: arena_elements, gradient_start: arena_elements + elements });
}

fn copy_into_graph(source: &[f64], arena: &mut [f64], start: i32, elements: i32) -> () {
    for element in 0..elements {
        arena[start + element] = source[element];
    }
    return;
}

fn copy_out_of_graph(arena: &[f64], target: &mut [f64], start: i32, elements: i32) -> () {
    for element in 0..elements {
        target[element] = arena[start + element];
    }
    return;
}

fn copy_within(arena: &mut [f64], source_start: i32, target_start: i32, elements: i32) -> () {
    for offset in 0..elements {
        arena[target_start + offset] = arena[source_start + offset];
    }
    return;
}

pub fn input(graph: &mut Graph, tensor: &Tensor) -> TensorResult<Variable>{
    if !crate::valid(&*tensor) { return TensorResult::<Variable>:: Err(Error::InvalidStorage); }
    let rows = tensor.rows;
    let columns = tensor.columns;
    let added = append(&mut *graph, 0, 0, 0, rows, columns);
    match added {
        TensorResult::Ok(variable) => {
            let start = variable.start;
            copy_into_graph(&*tensor.data, &mut *graph.arena, start, rows * columns);
            return TensorResult::Ok(variable);
        },
        TensorResult::Err(error) => { return TensorResult::<Variable>:: Err(error); }
    }
}

// Each row of the Jacobian describes one flattened output element.
pub fn custom(graph: &mut Graph, source: &Variable, output: &Tensor, jacobian: &Tensor) -> TensorResult<Variable> {
    return custom_node(&mut *graph, &*source, &*output, &*jacobian, false);
}

pub fn custom_elementwise(graph: &mut Graph, source: &Variable, output: &Tensor, derivative: &Tensor) -> TensorResult<Variable> {
    return custom_node(&mut *graph, &*source, &*output, &*derivative, true);
}

fn finite_values(numbers: &[f64]) -> bool {
    for index in 0..numbers.len() {
        if !finite(numbers[index]) { return false; }
    }
    return true;
}

fn custom_node(graph: &mut Graph, source: &Variable, output: &Tensor, derivative: &Tensor, diagonal: bool) -> TensorResult<Variable> {
    if !live(&*graph, &*source) { return TensorResult::<Variable>::Err(Error::InvalidNode); }
    if !crate::valid(&*output) || !crate::valid(&*derivative) { return TensorResult::<Variable>::Err(Error::InvalidStorage); }
    let elements = output.rows * output.columns;
    let mut operation = 16;
    if diagonal {
        if output.rows != source.rows || output.columns != source.columns || derivative.rows != source.rows || derivative.columns != source.columns {
            return TensorResult::<Variable>::Err(Error::ShapeMismatch);
        }
        operation = 17;
    } else {
        if derivative.rows != elements || derivative.columns != source.rows * source.columns {
            return TensorResult::<Variable>::Err(Error::ShapeMismatch);
        }
    }
    if !finite_values(&*output.data) || !finite_values(&*derivative.data) { return TensorResult::<Variable>::Err(Error::NonFinite); }
    let saved = derivative.rows * derivative.columns;
    let added = append_saved(&mut *graph, operation, source.index, 0, output.rows, output.columns, 0, saved);
    match added {
        TensorResult::Err(error) => { return TensorResult::<Variable>::Err(error); },
        TensorResult::Ok(variable) => {
            copy_into_graph(&*output.data, &mut *graph.arena, variable.start, elements);
            if graph.tracking {
                copy_into_graph(&*derivative.data, &mut *graph.arena, variable.gradient_start + elements, saved);
            }
            return TensorResult::Ok(variable);
        }
    }
}

pub fn detach(graph: &mut Graph, source: &Variable) -> TensorResult<Variable> {
    if !live(&*graph, &*source) { return TensorResult::<Variable>::Err(Error::InvalidNode); }
    let rows = source.rows;
    let columns = source.columns;
    let source_start = source.start;
    let added = append(&mut *graph, 0, 0, 0, rows, columns);
    match added {
        TensorResult::Ok(variable) => {
            let target_start = variable.start;
            copy_within(&mut *graph.arena, source_start, target_start, rows * columns);
            return TensorResult::Ok(variable);
        },
        TensorResult::Err(error) => { return TensorResult::<Variable>::Err(error); },
    }
}

pub fn values(graph: &Graph, variable: &Variable) -> TensorResult<Tensor>{
    return extract(&*graph, &*variable, false);
}

pub fn gradient(graph: &Graph, variable: &Variable) -> TensorResult<Tensor>{
    return extract(&*graph, &*variable, true);
}

fn extract(graph: &Graph, variable: &Variable, gradients: bool) -> TensorResult<Tensor>{
    if gradients && !graph.tracking { return TensorResult::<Tensor>::Err(Error::InvalidNode); }
    if !live(&*graph, &*variable) { return TensorResult::<Tensor>:: Err(Error::InvalidNode); }
    let rows = variable.rows;
    let columns = variable.columns;
    let mut start = variable.start;
    if gradients { start = variable.gradient_start; }
    let mut output = crate::empty();
    let made = crate::filled(rows, columns, 0.0);
    match made {
        TensorResult::Ok(tensor) => { output = tensor; },
        TensorResult::Err(error) => { return TensorResult::<Tensor>:: Err(error); }
    }
    copy_out_of_graph(&*graph.arena, &mut output.data, start, rows * columns);
    return TensorResult::Ok(output);
}

pub fn add(graph: &mut Graph, left: &Variable, right: &Variable) -> TensorResult<Variable>{
    return pair(&mut *graph, &*left, &*right, 1);
}

pub fn multiply(graph: &mut Graph, left: &Variable, right: &Variable) -> TensorResult<Variable>{
    return pair(&mut *graph, &*left, &*right, 6);
}

pub fn add_rows(graph: &mut Graph, left: &Variable, right: &Variable) -> TensorResult<Variable>{
    return pair(&mut *graph, &*left, &*right, 5);
}

pub fn matmul(graph: &mut Graph, left: &Variable, right: &Variable) -> TensorResult<Variable>{
    return pair(&mut *graph, &*left, &*right, 2);
}

pub fn linear(graph: &mut Graph, features: &Variable, weights: &Variable, bias: &Variable) -> TensorResult<Variable> {
    return dense(&mut *graph, &*features, &*weights, &*bias, false);
}

pub fn linear_relu(graph: &mut Graph, features: &Variable, weights: &Variable, bias: &Variable) -> TensorResult<Variable> {
    return dense(&mut *graph, &*features, &*weights, &*bias, true);
}

fn dense(graph: &mut Graph, features: &Variable, weights: &Variable, bias: &Variable, rectify: bool) -> TensorResult<Variable> {
    if !live(&*graph, &*features) || !live(&*graph, &*weights) || !live(&*graph, &*bias) {
        return TensorResult::<Variable>::Err(Error::InvalidNode);
    }
    if features.columns != weights.rows || bias.rows != 1 || bias.columns != weights.columns {
        return TensorResult::<Variable>::Err(Error::ShapeMismatch);
    }
    let mut operation = 13;
    if rectify { operation = 14; }
    let added = append_node(&mut *graph, operation, features.index, weights.index, features.rows, weights.columns, bias.index);
    match added {
        TensorResult::Ok(output) => {
            matrix_kernel(&mut *graph.arena, features.start, weights.start, output.start, features.rows, features.columns, weights.columns, bias.start, rectify);
            return TensorResult::Ok(output);
        },
        TensorResult::Err(error) => { return TensorResult::<Variable>::Err(error); },
    }
}

fn pair(graph: &mut Graph, left: &Variable, right: &Variable, operation: i32) -> TensorResult<Variable>{
    if !live(&*graph, &*left) || !live(&*graph, &*right) { return TensorResult::<Variable>:: Err(Error::InvalidNode); }
    let left_rows = left.rows;
    let left_columns = left.columns;
    let right_rows = right.rows;
    let right_columns = right.columns;
    let mut output_columns = left_columns;
    if operation == 2 {
        if left_columns != right_rows { return TensorResult::<Variable>:: Err(Error::ShapeMismatch); }
        output_columns = right_columns;
    } else {
        if operation == 5 {
            if right_rows != 1 || left_columns != right_columns { return TensorResult::<Variable>:: Err(Error::ShapeMismatch); }
        } else {
            if left_rows != right_rows || left_columns != right_columns { return TensorResult::<Variable>:: Err(Error::ShapeMismatch); }
        }
    }
    let added = append(&mut *graph, operation, left.index, right.index, left_rows, output_columns);
    match added {
        TensorResult::Ok(variable) => {
            let a = left.start;
            let b = right.start;
            let output_start = variable.start;
            if operation == 2 {
                matrix_kernel(&mut *graph.arena, a, b, output_start, left_rows, left_columns, right_columns, -1, false);
            } else {
                pair_kernel(&mut *graph.arena, a, b, output_start, left_rows * left_columns, left_columns, operation);
            }
            return TensorResult::Ok(variable);
        },
        TensorResult::Err(error) => { return TensorResult::<Variable>:: Err(error); }
    }
}

fn matrix_kernel(arena: &mut [f64], a: i32, b: i32, output_start: i32, rows: i32, inner: i32, columns: i32, bias: i32, rectify: bool) -> () {
    if columns == 0 { return; }
    for row in 0..rows {
        for column in 0..columns {
            let mut sum = 0.0;
            for index in 0..inner {
                let first = arena[a + row * inner + index];
                let second = arena[b + index * columns + column];
                sum = sum + first * second;
            }
            if bias >= 0 { sum = sum + arena[bias + column]; }
            if rectify && sum < 0.0 { sum = 0.0; }
            arena[output_start + row * columns + column] = sum;
        }
    }
    return;
}

fn pair_kernel(arena: &mut [f64], a: i32, b: i32, output_start: i32, elements: i32, columns: i32, operation: i32) -> () {
    for element in 0..elements {
        let first = arena[a + element];
        let mut second_index = element;
        if operation == 5 { second_index = element % columns; }
        let second = arena[b + second_index];
        let mut number = first + second;
        if operation == 6 { number = first * second; }
        arena[output_start + element] = number;
    }
    return;
}

pub fn relu(graph: &mut Graph, source: &Variable) -> TensorResult<Variable>{
    if !live(&*graph, &*source) { return TensorResult::<Variable>:: Err(Error::InvalidNode); }
    let rows = source.rows;
    let columns = source.columns;
    let added = append(&mut *graph, 3, source.index, 0, rows, columns);
    match added {
        TensorResult::Ok(variable) => {
            let a = source.start;
            let output_start = variable.start;
            rectifier_kernel(&mut *graph.arena, a, output_start, rows * columns);
            return TensorResult::Ok(variable);
        },
        TensorResult::Err(error) => { return TensorResult::<Variable>:: Err(error); }
    }
}

fn rectifier_kernel(arena: &mut [f64], a: i32, output_start: i32, elements: i32) -> () {
    for element in 0..elements {
        let mut number = arena[a + element];
        if number < 0.0 { number = 0.0; }
        arena[output_start + element] = number;
    }
    return;
}

pub fn mse(graph: &mut Graph, left: &Variable, right: &Variable) -> TensorResult<Variable>{
    if !live(&*graph, &*left) || !live(&*graph, &*right) { return TensorResult::<Variable>:: Err(Error::InvalidNode); }
    let rows = left.rows;
    let columns = left.columns;
    if rows != right.rows || columns != right.columns { return TensorResult::<Variable>:: Err(Error::ShapeMismatch); }
    if rows * columns == 0 { return TensorResult::<Variable>:: Err(Error::EmptyReduction); }
    let added = append(&mut *graph, 4, left.index, right.index, 1, 1);
    match added {
        TensorResult::Ok(variable) => {
            let a = left.start;
            let b = right.start;
            let output_start = variable.start;
            mse_kernel(&mut *graph.arena, a, b, output_start, rows * columns);
            return TensorResult::Ok(variable);
        },
        TensorResult::Err(error) => { return TensorResult::<Variable>:: Err(error); }
    }
}

fn mse_kernel(arena: &mut [f64], a: i32, b: i32, output_start: i32, elements: i32) -> () {
    let mut sum = 0.0;
    for element in 0..elements {
        let first = arena[a + element];
        let second = arena[b + element];
        let delta = first - second;
        sum = sum + delta * delta;
    }
    arena[output_start] = sum / elements.to_f64();
    return;
}

pub fn mean(graph: &mut Graph, source: &Variable) -> TensorResult<Variable>{
    if !live(&*graph, &*source) { return TensorResult::<Variable>:: Err(Error::InvalidNode); }
    let rows = source.rows;
    let columns = source.columns;
    if rows * columns == 0 { return TensorResult::<Variable>:: Err(Error::EmptyReduction); }
    let added = append(&mut *graph, 7, source.index, 0, 1, 1);
    match added {
        TensorResult::Ok(variable) => {
            let a = source.start;
            let output_start = variable.start;
            reduction_kernel(&mut *graph.arena, a, output_start, rows * columns);
            return TensorResult::Ok(variable);
        },
        TensorResult::Err(error) => { return TensorResult::<Variable>:: Err(error); }
    }
}

fn reduction_kernel(arena: &mut [f64], a: i32, output_start: i32, elements: i32) -> () {
    let mut sum = 0.0;
    for element in 0..elements { sum = sum + arena[a + element]; }
    arena[output_start] = sum / elements.to_f64();
    return;
}

pub fn sum_axis(graph: &mut Graph, source: &Variable, axis: i32) -> TensorResult<Variable> {
    if axis < 0 || axis > 1 { return TensorResult::<Variable>::Err(Error::Bounds); }
    if !live(&*graph, &*source) { return TensorResult::<Variable>::Err(Error::InvalidNode); }
    let source_index = source.index;
    let rows = source.rows;
    let columns = source.columns;
    let mut output_rows = rows;
    let mut output_columns = columns;
    if axis == 0 { output_rows = 1; } else { output_columns = 1; }
    let added = append(&mut *graph, 9 + axis, source_index, 0, output_rows, output_columns);
    match added {
        TensorResult::Ok(variable) => {
            let input_start = source.start;
            let output_start = variable.start;
            axis_sum_kernel(&mut *graph.arena, input_start, output_start, rows, columns, axis);
            return TensorResult::Ok(variable);
        },
        TensorResult::Err(error) => { return TensorResult::<Variable>::Err(error); },
    }
}

fn sum_strided(arena: &[f64], start: i32, stride: i32, length: i32) -> f64 {
    let mut sum = 0.0;
    for index in 0..length { sum = sum + arena[start + index * stride]; }
    return sum;
}

fn axis_sum_kernel(arena: &mut [f64], source_start: i32, output: i32, rows: i32, columns: i32, axis: i32) -> () {
    if axis == 0 {
        for column in 0..columns {
            let total = sum_strided(&*arena, source_start + column, columns, rows);
            arena[output + column] = total;
        }
    } else {
        for row in 0..rows {
            let total = sum_strided(&*arena, source_start + row * columns, 1, columns);
            arena[output + row] = total;
        }
    }
    return;
}

/// Gather through a checked layout and retain it for reverse-mode accumulation.
pub fn gather(graph: &mut Graph, source: &Variable, layout: Layout, rows: i32, columns: i32) -> TensorResult<Variable> {
    if !live(&*graph, &*source) { return TensorResult::<Variable>::Err(Error::InvalidNode); }
    if rows < 0 || columns < 0 { return TensorResult::<Variable>::Err(Error::NegativeShape); }
    if crate::view::storage_len(&layout) != source.rows * source.columns {
        return TensorResult::<Variable>::Err(Error::InvalidStorage);
    }
    let elements = crate::view::count(&layout);
    if rows.to_i64_checked() * columns.to_i64_checked() != elements.to_i64_checked() {
        return TensorResult::<Variable>::Err(Error::ShapeMismatch);
    }
    let slot = value_len(&*graph.views);
    if graph.tracking {
        let reserved = reserve_views(&mut *graph.views, 1);
        match reserved {
            GrowStatus::Ok => {},
            GrowStatus::CapacityOverflow => { return TensorResult::<Variable>::Err(Error::GraphCapacity); },
            GrowStatus::AllocationFailed => { return TensorResult::<Variable>::Err(Error::AllocationFailed); },
            GrowStatus::MemoryLimit => { return TensorResult::<Variable>::Err(Error::MemoryLimit); },
        }
    }
    let added = append(&mut *graph, 15, source.index, slot, rows, columns);
    match added {
        TensorResult::Err(error) => { return TensorResult::<Variable>::Err(error); },
        TensorResult::Ok(variable) => {
            let start = source.start;
            let output = variable.start;
            for index in 0..elements {
                let from = crate::view::storage_index(&layout, index);
                let value = graph.arena[start + from];
                graph.arena[output + index] = value;
            }
            if graph.tracking { push_reserved(&mut *graph.views, layout); }
            return TensorResult::Ok(variable);
        },
    }
}

pub fn slice_rows(graph: &mut Graph, source: &Variable, start: i32, end: i32) -> TensorResult<Variable> {
    if !live(&*graph, &*source) { return TensorResult::<Variable>::Err(Error::InvalidNode); }
    let source_index = source.index;
    let rows = source.rows;
    let columns = source.columns;
    if start < 0 || end < start || end > rows { return TensorResult::<Variable>::Err(Error::Bounds); }
    let length = end - start;
    let added = append(&mut *graph, 11, source_index, start, length, columns);
    match added {
        TensorResult::Ok(variable) => {
            let source_start = source.start + start * columns;
            let target_start = variable.start;
            copy_within(&mut *graph.arena, source_start, target_start, length * columns);
            return TensorResult::Ok(variable);
        },
        TensorResult::Err(error) => { return TensorResult::<Variable>::Err(error); },
    }
}

pub fn concat_rows(graph: &mut Graph, first: &Variable, second: &Variable) -> TensorResult<Variable> {
    if !live(&*graph, &*first) || !live(&*graph, &*second) { return TensorResult::<Variable>::Err(Error::InvalidNode); }
    let left = first.index;
    let right = second.index;
    let columns = first.columns;
    if columns != second.columns { return TensorResult::<Variable>::Err(Error::ShapeMismatch); }
    let left_rows = first.rows;
    let right_rows = second.rows;
    if left_rows > 2147483647 - right_rows { return TensorResult::<Variable>::Err(Error::SizeOverflow); }
    let added = append(&mut *graph, 12, left, right, left_rows + right_rows, columns);
    match added {
        TensorResult::Ok(variable) => {
            let left_start = first.start;
            let right_start = second.start;
            let target_start = variable.start;
            let split = left_rows * columns;
            copy_within(&mut *graph.arena, left_start, target_start, split);
            copy_within(&mut *graph.arena, right_start, target_start + split, right_rows * columns);
            return TensorResult::Ok(variable);
        },
        TensorResult::Err(error) => { return TensorResult::<Variable>::Err(error); },
    }
}

fn flag(flags: &[u8], index: i32) -> bool { return flags[index - 1] != 0u8; }

fn reachable(nodes: &[u8], flags: &mut [u8], root: i32) -> () {
    flags[root - 1] = 1u8;
    let total = flags.len();
    for offset in 0..total {
        let index = total - offset;
        if flags[index - 1] != 0u8 {
            let node = (index - 1) * 8;
            let left = word(&*nodes, node + 1);
            let right = word(&*nodes, node + 2);
            let bias = word(&*nodes, node + 7);
            if bias > 0 { flags[bias - 1] = 1u8; }
            if left > 0 { flags[left - 1] = 1u8; }
            // Slice and gather store a row or layout index in the right slot.
            let operation = word(&*nodes, node);
            if right > 0 && operation != 11 && operation != 15 { flags[right - 1] = 1u8; }
        }
    }
    return;
}

fn zero_region(arena: &mut [f64], start: i32, elements: i32) -> () {
    for element in 0..elements { arena[start + element] = 0.0; }
    return;
}

fn accumulate(arena: &mut [f64], index: i32, delta: f64) -> () {
    let previous = arena[index];
    arena[index] = previous + delta;
    return;
}

pub fn backward(graph: &mut Graph, root: &Variable) -> TensorResult<()> {
    if !graph.tracking { return TensorResult::<()>::Err(Error::InvalidNode); }
    if !live(&*graph, &*root) { return TensorResult::<()>:: Err(Error::InvalidNode); }
    if root.rows * root.columns != 1 { return TensorResult::<()>:: Err(Error::ShapeMismatch); }
    let prepared = prepare_backward(&mut *graph, root.index);
    match prepared {
        TensorResult::Ok(flags) => {
            let start = root.gradient_start;
            graph.arena[start] = 1.0;
            differentiate(&*graph.nodes, &mut *graph.arena, &flags, &*graph.views);
            return TensorResult::Ok(());
        },
        TensorResult::Err(error) => { return TensorResult::<()>::Err(error); },
    }
}

pub fn backward_with(graph: &mut Graph, root: &Variable, seed: &Tensor) -> TensorResult<()> {
    if !graph.tracking { return TensorResult::<()>::Err(Error::InvalidNode); }
    if !live(&*graph, &*root) { return TensorResult::<()>::Err(Error::InvalidNode); }
    if !crate::valid(&*seed) { return TensorResult::<()>::Err(Error::InvalidStorage); }
    if seed.rows != root.rows || seed.columns != root.columns {
        return TensorResult::<()>::Err(Error::ShapeMismatch);
    }
    let prepared = prepare_backward(&mut *graph, root.index);
    match prepared {
        TensorResult::Ok(flags) => {
            let start = root.gradient_start;
            copy_into_graph(&*seed.data, &mut *graph.arena, start, seed.rows * seed.columns);
            differentiate(&*graph.nodes, &mut *graph.arena, &flags, &*graph.views);
            return TensorResult::Ok(());
        },
        TensorResult::Err(error) => { return TensorResult::<()>::Err(error); },
    }
}

fn prepare_backward(graph: &mut Graph, root: i32) -> TensorResult<ByteBuf> {
    let total = count(&*graph);
    let mut flags = new();
    let allocated = try_resize(&mut flags, total, 0u8);
    match allocated {
        GrowStatus::Ok => {},
        GrowStatus::CapacityOverflow => { return TensorResult::<ByteBuf>::Err(Error::GraphCapacity); },
        GrowStatus::AllocationFailed => { return TensorResult::<ByteBuf>::Err(Error::AllocationFailed); },
        GrowStatus::MemoryLimit => { return TensorResult::<ByteBuf>::Err(Error::MemoryLimit); },
    }
    reachable(&*graph.nodes, &mut flags, root);
    // New gradient slots are zeroed when each node is appended.
    if !graph.has_gradients {
        graph.has_gradients = true;
        return TensorResult::Ok(flags);
    }
    for offset in 0..total {
        let index = offset + 1;
        let base = node_field(&*graph.nodes, index, 6);
        let elements = node_elements(&*graph.nodes, index);
        zero_region(&mut *graph.arena, base, elements);
    }
    return TensorResult::Ok(flags);
}

fn differentiate(nodes: &[u8], arena: &mut [f64], flags: &[u8], views: &Vec<Layout>) -> () {
    let total = flags.len();
    for offset in 0..total {
        let index = total - offset;
        if !flag(&*flags, index) { continue; }
        let operation = node_field(&*nodes, index, 0);
        if operation == 0 { continue; }
        let left = node_field(&*nodes, index, 1);
        let right = node_field(&*nodes, index, 2);
        let a = node_field(&*nodes, left, 5);
        let da = node_field(&*nodes, left, 6);
        let output_gradient = node_field(&*nodes, index, 6);
        let rows = node_field(&*nodes, left, 3);
        let columns = node_field(&*nodes, left, 4);
        if operation == 16 || operation == 17 {
            let outputs = node_elements(&*nodes, index);
            let saved = output_gradient + outputs;
            let inputs = rows * columns;
            for output in 0..outputs {
                let upstream = arena[output_gradient + output];
                if operation == 17 {
                    let derivative = arena[saved + output];
                    accumulate(&mut *arena, da + output, upstream * derivative);
                } else {
                    for column_index in 0..inputs {
                        let derivative = arena[saved + output * inputs + column_index];
                        accumulate(&mut *arena, da + column_index, upstream * derivative);
                    }
                }
            }
            continue;
        }
        if operation == 15 {
            let layout = &*views[right];
            let elements = crate::view::count(&*layout);
            for entry in 0..elements {
                let target = crate::view::storage_index(&*layout, entry);
                let delta = arena[output_gradient + entry];
                accumulate(&mut *arena, da + target, delta);
            }
            continue;
        }
        if operation == 13 || operation == 14 {
            let bias = node_field(&*nodes, index, 7);
            let bias_gradient = node_field(&*nodes, bias, 6);
            let output = node_field(&*nodes, index, 5);
            let weights = node_field(&*nodes, right, 5);
            let dw = node_field(&*nodes, right, 6);
            let width = node_field(&*nodes, right, 4);
            matrix_backward(&mut *arena, a, weights, da, dw, output_gradient, rows, columns, width, bias_gradient, output, operation == 14);
            continue;
        }
        if operation == 9 || operation == 10 {
            axis_sum_backward(&mut *arena, da, output_gradient, rows, columns, operation - 9);
            continue;
        }
        if operation == 11 {
            let selected = node_elements(&*nodes, index);
            range_backward(&mut *arena, da + right * columns, output_gradient, selected);
            continue;
        }
        if operation == 12 {
            let db = node_field(&*nodes, right, 6);
            let split = rows * columns;
            let rest = node_elements(&*nodes, right);
            range_backward(&mut *arena, da, output_gradient, split);
            range_backward(&mut *arena, db, output_gradient + split, rest);
            continue;
        }
        if operation == 3 {
            rectifier_backward(&mut *arena, a, da, output_gradient, rows * columns);
        } else {
            if operation == 7 {
                reduction_backward(&mut *arena, da, output_gradient, rows * columns);
            } else {
                let b = node_field(&*nodes, right, 5);
                let db = node_field(&*nodes, right, 6);
                if operation == 2 {
                    let output_columns = node_field(&*nodes, right, 4);
                    matrix_backward(&mut *arena, a, b, da, db, output_gradient, rows, columns, output_columns, -1, 0, false);
                } else {
                    if operation == 4 {
                        mse_backward(&mut *arena, a, b, da, db, output_gradient, rows * columns);
                    } else {
                        pair_backward(&mut *arena, a, b, da, db, output_gradient, rows * columns, columns, operation);
                    }
                }
            }
        }
    }
    return;
}

fn range_backward(arena: &mut [f64], input_gradient: i32, output_gradient: i32, length: i32) -> () {
    for offset in 0..length {
        let upstream = arena[output_gradient + offset];
        accumulate(&mut *arena, input_gradient + offset, upstream);
    }
    return;
}

fn relu_derivative(number: f64) -> f64 {
    if number > 0.0 { return 1.0; }
    if number != number { return number; }
    return 0.0;
}

fn rectifier_backward(arena: &mut [f64], a: i32, da: i32, output_gradient: i32, elements: i32) -> () {
    for element in 0..elements {
        let number = arena[a + element];
        let upstream = arena[output_gradient + element];
        accumulate(&mut *arena, da + element, upstream * relu_derivative(number));
    }
    return;
}

fn reduction_backward(arena: &mut [f64], da: i32, output_gradient: i32, elements: i32) -> () {
    let upstream = arena[output_gradient] / elements.to_f64();
    for element in 0..elements { accumulate(&mut *arena, da + element, upstream); }
    return;
}

fn axis_sum_backward(arena: &mut [f64], gradient_start: i32, output: i32, rows: i32, columns: i32, axis: i32) -> () {
    if rows == 0 || columns == 0 { return; }
    for row in 0..rows {
        for column in 0..columns {
            let mut seed_index = row;
            if axis == 0 { seed_index = column; }
            let upstream = arena[output + seed_index];
            accumulate(&mut *arena, gradient_start + row * columns + column, upstream);
        }
    }
    return;
}

fn matrix_backward(arena: &mut [f64], a: i32, b: i32, da: i32, db: i32, output_gradient: i32, rows: i32, inner: i32, columns: i32, bias_gradient: i32, output: i32, rectify: bool) -> () {
    if columns == 0 { return; }
    for row in 0..rows {
        let input_row = row * inner;
        let output_row = row * columns;
        for column in 0..columns {
            let position = output_row + column;
            let mut upstream = arena[output_gradient + position];
            if rectify {
                let number = arena[output + position];
                upstream = upstream * relu_derivative(number);
            }
            if bias_gradient >= 0 {
                let bias_slot = bias_gradient + column;
                let previous_bias = arena[bias_slot];
                arena[bias_slot] = previous_bias + upstream;
            }
            for index in 0..inner {
                let input_index = input_row + index;
                let weight_index = index * columns + column;
                let first = arena[a + input_index];
                let second = arena[b + weight_index];
                let dx = da + input_index;
                let dw = db + weight_index;
                let previous_x = arena[dx];
                arena[dx] = previous_x + upstream * second;
                // When both operands are the same variable the slots can coincide.
                let previous_w = arena[dw];
                arena[dw] = previous_w + first * upstream;
            }
        }
    }
    return;
}

fn mse_backward(arena: &mut [f64], a: i32, b: i32, da: i32, db: i32, output_gradient: i32, elements: i32) -> () {
    let upstream = arena[output_gradient];
    let scale = 2.0 * upstream / elements.to_f64();
    for element in 0..elements {
        let first = arena[a + element];
        let second = arena[b + element];
        let delta = scale * (first - second);
        let previous_a = arena[da + element];
        arena[da + element] = previous_a + delta;
        let previous_b = arena[db + element];
        arena[db + element] = previous_b + -delta;
    }
    return;
}

fn pair_backward(arena: &mut [f64], a: i32, b: i32, da: i32, db: i32, output_gradient: i32, elements: i32, columns: i32, operation: i32) -> () {
    for element in 0..elements {
        let mut second_index = element;
        if operation == 5 { second_index = element % columns; }
        let upstream = arena[output_gradient + element];
        let mut left_delta = upstream;
        let mut right_delta = upstream;
        if operation == 6 {
            let first = arena[a + element];
            let second = arena[b + second_index];
            left_delta = upstream * second;
            right_delta = upstream * first;
        }
        accumulate(&mut *arena, da + element, left_delta);
        accumulate(&mut *arena, db + second_index, right_delta);
    }
    return;
}

fn finite(number: f64) -> bool {
    let bits = number.to_bits();
    return ((bits >> 52) & 2047u64) != 2047u64;
}

pub fn validate_sgd_update(target: &Tensor, graph: &Graph, variable: &Variable, rate: f64) -> TensorResult<()>{
    if !graph.tracking { return TensorResult::<()>::Err(Error::InvalidNode); }
    if !live(&*graph, &*variable) { return TensorResult::<()>:: Err(Error::InvalidNode); }
    if !crate::valid(&*target) { return TensorResult::<()>:: Err(Error::InvalidStorage); }
    if target.rows != variable.rows || target.columns != variable.columns {
        return TensorResult::<()>:: Err(Error::ShapeMismatch);
    }
    if !finite(rate) || rate < 0.0 { return TensorResult::<()>:: Err(Error::InvalidRate); }
    let start = variable.gradient_start;
    let elements = target.rows * target.columns;
    if !step_valid(&*target.data, &*graph.arena, start, elements, rate) {
        return TensorResult::<()>:: Err(Error::NonFinite);
    }
    return TensorResult::Ok(());
}

pub fn sgd_update(target: &mut Tensor, graph: &Graph, variable: &Variable, rate: f64) -> TensorResult<()>{
    let checked = validate_sgd_update(&*target, &*graph, &*variable, rate);
    match checked { TensorResult::Ok(done) => {}, TensorResult::Err(error) => { return TensorResult::<()>:: Err(error); } }
    let start = variable.gradient_start;
    let elements = target.rows * target.columns;
    step_commit(&mut *target.data, &*graph.arena, start, elements, rate);
    return TensorResult::Ok(());
}

pub fn value_at(graph: &Graph, variable: &Variable, row: i32, column: i32) -> TensorResult<f64>{
    if !live(&*graph, &*variable) { return TensorResult::<f64>:: Err(Error::InvalidNode); }
    let rows = variable.rows;
    let columns = variable.columns;
    if row < 0 || column < 0 || row >= rows || column >= columns { return TensorResult::<f64>:: Err(Error::Bounds); }
    let start = variable.start;
    return TensorResult::Ok(graph.arena[start + row * columns + column]);
}

pub fn gradient_at(graph: &Graph, variable: &Variable, row: i32, column: i32) -> TensorResult<f64>{
    if !graph.tracking { return TensorResult::<f64>::Err(Error::InvalidNode); }
    if !live(&*graph, &*variable) { return TensorResult::<f64>:: Err(Error::InvalidNode); }
    let rows = variable.rows;
    let columns = variable.columns;
    if row < 0 || column < 0 || row >= rows || column >= columns { return TensorResult::<f64>:: Err(Error::Bounds); }
    let start = variable.gradient_start;
    return TensorResult::Ok(graph.arena[start + row * columns + column]);
}

fn step_valid(parameters: &[f64], gradients: &[f64], start: i32, elements: i32, rate: f64) -> bool {
    for element in 0..elements {
        let parameter = parameters[element];
        let derivative = gradients[start + element];
        let candidate = parameter - rate * derivative;
        if !finite(candidate) { return false; }
    }
    return true;
}

fn step_commit(parameters: &mut [f64], gradients: &[f64], start: i32, elements: i32, rate: f64) -> () {
    for element in 0..elements {
        let parameter = parameters[element];
        let derivative = gradients[start + element];
        parameters[element] = parameter - rate * derivative;
    }
    return;
}
