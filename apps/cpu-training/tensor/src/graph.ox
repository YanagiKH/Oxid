use alloc::bytes::ByteBuf;
use alloc::bytes::GrowStatus;
use alloc::bytes::new;
use alloc::bytes::len;
use alloc::bytes::allocation_id;
use alloc::bytes::try_resize;
use alloc::bytes::truncate;
use crate::Tensor;
use crate::TensorResult;
use crate::Error;

pub struct Graph { nodes: ByteBuf, arena: ByteBuf, identity: i64 }
pub struct Variable { index: i32, graph_identity: i64 }

pub fn create() -> Graph { return Graph { nodes: new(), arena: new(), identity: 0i64 }; }
pub fn count(graph: &Graph) -> i32 { return len(&*graph.nodes) / 32; }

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

fn meta(graph: &Graph, index: i32, field: i32) -> i32 {
    return word(&*graph.nodes, (index - 1) * 8 + field);
}

fn live(graph: &Graph, variable: &Variable) -> bool {
    return variable.graph_identity == graph.identity && variable.index > 0 && variable.index <= count(&*graph);
}

fn write_node(bytes: &mut [u8], index: i32, operation: i32, left: i32, right: i32, rows: i32, columns: i32, value_start: i32, gradient_start: i32) -> () {
    let start = (index - 1) * 8;
    put_word(&mut *bytes, start, operation);
    put_word(&mut *bytes, start + 1, left);
    put_word(&mut *bytes, start + 2, right);
    put_word(&mut *bytes, start + 3, rows);
    put_word(&mut *bytes, start + 4, columns);
    put_word(&mut *bytes, start + 5, value_start);
    put_word(&mut *bytes, start + 6, gradient_start);
    put_word(&mut *bytes, start + 7, rows * columns);
    return;
}

fn append(graph: &mut Graph, operation: i32, left: i32, right: i32, rows: i32, columns: i32) -> TensorResult<Variable>{
    let node_bytes = len(&*graph.nodes);
    let arena_elements = len(&*graph.arena) / 8;
    if rows < 0 || columns < 0 { return TensorResult::<Variable>:: Err(Error::NegativeShape); }
    if rows != 0 {
        if columns > 268435455 / rows { return TensorResult::<Variable>:: Err(Error::SizeOverflow); }
    }
    let elements = rows * columns;
    if elements > (268435455 - arena_elements) / 2 || node_bytes > 2147483615 {
        return TensorResult::<Variable>:: Err(Error::GraphCapacity);
    }
    let grown_nodes = try_resize(&mut *graph.nodes, node_bytes + 32, 0u8);
    match grown_nodes {
        GrowStatus::Ok => {},
        GrowStatus::CapacityOverflow => { return TensorResult::<Variable>:: Err(Error::GraphCapacity); },
        GrowStatus::AllocationFailed => { return TensorResult::<Variable>:: Err(Error::AllocationFailed); },
        GrowStatus::MemoryLimit => { return TensorResult::<Variable>:: Err(Error::MemoryLimit); }
    }
    let grown_arena = try_resize(&mut *graph.arena, (arena_elements + elements * 2) * 8, 0u8);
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
    let index = node_bytes / 32 + 1;
    write_node(&mut *graph.nodes, index, operation, left, right, rows, columns, arena_elements, arena_elements + elements);
    if graph.identity == 0i64 { graph.identity = allocation_id(&*graph.nodes); }
    return TensorResult::Ok(Variable { index: index, graph_identity: graph.identity });
}

fn copy_region(source: &[u8], target: &mut [u8], source_start: i32, target_start: i32, elements: i32) -> () {
    for element in 0..elements {
        let value = crate::codec::load(&*source, source_start + element);
        crate::codec::store(&mut *target, target_start + element, value);
    }
    return;
}

fn copy_within(arena: &mut [u8], source_start: i32, target_start: i32, elements: i32) -> () {
    let first_byte = source_start * 8;
    let target_byte = target_start * 8;
    for offset in 0..elements * 8 {
        arena[target_byte + offset] = arena[first_byte + offset];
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
            let start = meta(&*graph, variable.index, 5);
            copy_region(&*tensor.data, &mut *graph.arena, 0, start, rows * columns);
            return TensorResult::Ok(variable);
        },
        TensorResult::Err(error) => { return TensorResult::<Variable>:: Err(error); }
    }
}

pub fn detach(graph: &mut Graph, source: &Variable) -> TensorResult<Variable> {
    if !live(&*graph, &*source) { return TensorResult::<Variable>::Err(Error::InvalidNode); }
    let rows = meta(&*graph, source.index, 3);
    let columns = meta(&*graph, source.index, 4);
    let source_start = meta(&*graph, source.index, 5);
    let added = append(&mut *graph, 0, 0, 0, rows, columns);
    match added {
        TensorResult::Ok(variable) => {
            let target_start = meta(&*graph, variable.index, 5);
            copy_within(&mut *graph.arena, source_start, target_start, rows * columns);
            return TensorResult::Ok(variable);
        },
        TensorResult::Err(error) => { return TensorResult::<Variable>::Err(error); },
    }
}

pub fn values(graph: &Graph, variable: &Variable) -> TensorResult<Tensor>{
    return extract(&*graph, &*variable, 5);
}

pub fn gradient(graph: &Graph, variable: &Variable) -> TensorResult<Tensor>{
    return extract(&*graph, &*variable, 6);
}

fn extract(graph: &Graph, variable: &Variable, field: i32) -> TensorResult<Tensor>{
    if !live(&*graph, &*variable) { return TensorResult::<Tensor>:: Err(Error::InvalidNode); }
    let rows = meta(&*graph, variable.index, 3);
    let columns = meta(&*graph, variable.index, 4);
    let start = meta(&*graph, variable.index, field);
    let mut output = crate::empty();
    let made = crate::filled(rows, columns, 0.0);
    match made {
        TensorResult::Ok(tensor) => { output = tensor; },
        TensorResult::Err(error) => { return TensorResult::<Tensor>:: Err(error); }
    }
    copy_region(&*graph.arena, &mut output.data, start, 0, rows * columns);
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

fn pair(graph: &mut Graph, left: &Variable, right: &Variable, operation: i32) -> TensorResult<Variable>{
    if !live(&*graph, &*left) || !live(&*graph, &*right) { return TensorResult::<Variable>:: Err(Error::InvalidNode); }
    let left_rows = meta(&*graph, left.index, 3);
    let left_columns = meta(&*graph, left.index, 4);
    let right_rows = meta(&*graph, right.index, 3);
    let right_columns = meta(&*graph, right.index, 4);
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
            let a = meta(&*graph, left.index, 5);
            let b = meta(&*graph, right.index, 5);
            let output_start = meta(&*graph, variable.index, 5);
            if operation == 2 {
                matrix_kernel(&mut *graph.arena, a, b, output_start, left_rows, left_columns, right_columns);
            } else {
                pair_kernel(&mut *graph.arena, a, b, output_start, left_rows * left_columns, left_columns, operation);
            }
            return TensorResult::Ok(variable);
        },
        TensorResult::Err(error) => { return TensorResult::<Variable>:: Err(error); }
    }
}

fn matrix_kernel(arena: &mut [u8], a: i32, b: i32, output_start: i32, rows: i32, inner: i32, columns: i32) -> () {
    for row in 0..rows {
        for column in 0..columns {
            let mut sum = 0.0;
            for index in 0..inner {
                let first = crate::codec::load(&*arena, a + row * inner + index);
                let second = crate::codec::load(&*arena, b + index * columns + column);
                sum = sum + first * second;
            }
            crate::codec::store(&mut *arena, output_start + row * columns + column, sum);
        }
    }
    return;
}

fn pair_kernel(arena: &mut [u8], a: i32, b: i32, output_start: i32, elements: i32, columns: i32, operation: i32) -> () {
    for element in 0..elements {
        let first = crate::codec::load(&*arena, a + element);
        let mut second_index = element;
        if operation == 5 { second_index = element % columns; }
        let second = crate::codec::load(&*arena, b + second_index);
        let mut number = first + second;
        if operation == 6 { number = first * second; }
        crate::codec::store(&mut *arena, output_start + element, number);
    }
    return;
}

pub fn relu(graph: &mut Graph, source: &Variable) -> TensorResult<Variable>{
    if !live(&*graph, &*source) { return TensorResult::<Variable>:: Err(Error::InvalidNode); }
    let rows = meta(&*graph, source.index, 3);
    let columns = meta(&*graph, source.index, 4);
    let added = append(&mut *graph, 3, source.index, 0, rows, columns);
    match added {
        TensorResult::Ok(variable) => {
            let a = meta(&*graph, source.index, 5);
            let output_start = meta(&*graph, variable.index, 5);
            rectifier_kernel(&mut *graph.arena, a, output_start, rows * columns);
            return TensorResult::Ok(variable);
        },
        TensorResult::Err(error) => { return TensorResult::<Variable>:: Err(error); }
    }
}

fn rectifier_kernel(arena: &mut [u8], a: i32, output_start: i32, elements: i32) -> () {
    for element in 0..elements {
        let mut number = crate::codec::load(&*arena, a + element);
        if number < 0.0 { number = 0.0; }
        crate::codec::store(&mut *arena, output_start + element, number);
    }
    return;
}

pub fn mse(graph: &mut Graph, left: &Variable, right: &Variable) -> TensorResult<Variable>{
    if !live(&*graph, &*left) || !live(&*graph, &*right) { return TensorResult::<Variable>:: Err(Error::InvalidNode); }
    let rows = meta(&*graph, left.index, 3);
    let columns = meta(&*graph, left.index, 4);
    if rows != meta(&*graph, right.index, 3) || columns != meta(&*graph, right.index, 4) { return TensorResult::<Variable>:: Err(Error::ShapeMismatch); }
    if rows * columns == 0 { return TensorResult::<Variable>:: Err(Error::EmptyReduction); }
    let added = append(&mut *graph, 4, left.index, right.index, 1, 1);
    match added {
        TensorResult::Ok(variable) => {
            let a = meta(&*graph, left.index, 5);
            let b = meta(&*graph, right.index, 5);
            let output_start = meta(&*graph, variable.index, 5);
            mse_kernel(&mut *graph.arena, a, b, output_start, rows * columns);
            return TensorResult::Ok(variable);
        },
        TensorResult::Err(error) => { return TensorResult::<Variable>:: Err(error); }
    }
}

fn mse_kernel(arena: &mut [u8], a: i32, b: i32, output_start: i32, elements: i32) -> () {
    let mut sum = 0.0;
    for element in 0..elements {
        let first = crate::codec::load(&*arena, a + element);
        let second = crate::codec::load(&*arena, b + element);
        let delta = first - second;
        sum = sum + delta * delta;
    }
    crate::codec::store(&mut *arena, output_start, sum / elements.to_f64());
    return;
}

pub fn mean(graph: &mut Graph, source: &Variable) -> TensorResult<Variable>{
    if !live(&*graph, &*source) { return TensorResult::<Variable>:: Err(Error::InvalidNode); }
    let rows = meta(&*graph, source.index, 3);
    let columns = meta(&*graph, source.index, 4);
    if rows * columns == 0 { return TensorResult::<Variable>:: Err(Error::EmptyReduction); }
    let added = append(&mut *graph, 7, source.index, 0, 1, 1);
    match added {
        TensorResult::Ok(variable) => {
            let a = meta(&*graph, source.index, 5);
            let output_start = meta(&*graph, variable.index, 5);
            reduction_kernel(&mut *graph.arena, a, output_start, rows * columns);
            return TensorResult::Ok(variable);
        },
        TensorResult::Err(error) => { return TensorResult::<Variable>:: Err(error); }
    }
}

fn reduction_kernel(arena: &mut [u8], a: i32, output_start: i32, elements: i32) -> () {
    let mut sum = 0.0;
    for element in 0..elements { sum = sum + crate::codec::load(&*arena, a + element); }
    crate::codec::store(&mut *arena, output_start, sum / elements.to_f64());
    return;
}

pub fn sum_axis(graph: &mut Graph, source: &Variable, axis: i32) -> TensorResult<Variable> {
    if axis < 0 || axis > 1 { return TensorResult::<Variable>::Err(Error::Bounds); }
    if !live(&*graph, &*source) { return TensorResult::<Variable>::Err(Error::InvalidNode); }
    let source_index = source.index;
    let rows = meta(&*graph, source_index, 3);
    let columns = meta(&*graph, source_index, 4);
    let mut output_rows = rows;
    let mut output_columns = columns;
    if axis == 0 { output_rows = 1; } else { output_columns = 1; }
    let added = append(&mut *graph, 9 + axis, source_index, 0, output_rows, output_columns);
    match added {
        TensorResult::Ok(variable) => {
            let input_start = meta(&*graph, source_index, 5);
            let output_start = meta(&*graph, variable.index, 5);
            axis_sum_kernel(&mut *graph.arena, input_start, output_start, rows, columns, axis);
            return TensorResult::Ok(variable);
        },
        TensorResult::Err(error) => { return TensorResult::<Variable>::Err(error); },
    }
}

fn axis_sum_kernel(arena: &mut [u8], source_start: i32, output: i32, rows: i32, columns: i32, axis: i32) -> () {
    if axis == 0 {
        for column in 0..columns {
            let total = crate::sum_strided(&*arena, source_start + column, columns, rows);
            crate::codec::store(&mut *arena, output + column, total);
        }
    } else {
        for row in 0..rows {
            let total = crate::sum_strided(&*arena, source_start + row * columns, 1, columns);
            crate::codec::store(&mut *arena, output + row, total);
        }
    }
    return;
}

pub fn slice_rows(graph: &mut Graph, source: &Variable, start: i32, end: i32) -> TensorResult<Variable> {
    if !live(&*graph, &*source) { return TensorResult::<Variable>::Err(Error::InvalidNode); }
    let source_index = source.index;
    let rows = meta(&*graph, source_index, 3);
    let columns = meta(&*graph, source_index, 4);
    if start < 0 || end < start || end > rows { return TensorResult::<Variable>::Err(Error::Bounds); }
    let length = end - start;
    let added = append(&mut *graph, 11, source_index, start, length, columns);
    match added {
        TensorResult::Ok(variable) => {
            let source_start = meta(&*graph, source_index, 5) + start * columns;
            let target_start = meta(&*graph, variable.index, 5);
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
    let columns = meta(&*graph, left, 4);
    if columns != meta(&*graph, right, 4) { return TensorResult::<Variable>::Err(Error::ShapeMismatch); }
    let left_rows = meta(&*graph, left, 3);
    let right_rows = meta(&*graph, right, 3);
    if left_rows > 2147483647 - right_rows { return TensorResult::<Variable>::Err(Error::SizeOverflow); }
    let added = append(&mut *graph, 12, left, right, left_rows + right_rows, columns);
    match added {
        TensorResult::Ok(variable) => {
            let left_start = meta(&*graph, left, 5);
            let right_start = meta(&*graph, right, 5);
            let target_start = meta(&*graph, variable.index, 5);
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
            if left > 0 { flags[left - 1] = 1u8; }
            // A row slice stores its starting row in the second operand slot.
            if right > 0 && word(&*nodes, node) != 11 { flags[right - 1] = 1u8; }
        }
    }
    return;
}

fn zero_region(arena: &mut [u8], start: i32, elements: i32) -> () {
    for element in 0..elements { crate::codec::store(&mut *arena, start + element, 0.0); }
    return;
}

fn accumulate(arena: &mut [u8], index: i32, delta: f64) -> () {
    let previous = crate::codec::load(&*arena, index);
    crate::codec::store(&mut *arena, index, previous + delta);
    return;
}

pub fn backward(graph: &mut Graph, root: &Variable) -> TensorResult<()> {
    if !live(&*graph, &*root) { return TensorResult::<()>:: Err(Error::InvalidNode); }
    if meta(&*graph, root.index, 7) != 1 { return TensorResult::<()>:: Err(Error::ShapeMismatch); }
    let prepared = prepare_backward(&mut *graph, root.index);
    match prepared {
        TensorResult::Ok(flags) => {
            let start = meta(&*graph, root.index, 6);
            crate::codec::store(&mut *graph.arena, start, 1.0);
            differentiate(&mut *graph, &flags);
            return TensorResult::Ok(());
        },
        TensorResult::Err(error) => { return TensorResult::<()>::Err(error); },
    }
}

pub fn backward_with(graph: &mut Graph, root: &Variable, seed: &Tensor) -> TensorResult<()> {
    if !live(&*graph, &*root) { return TensorResult::<()>::Err(Error::InvalidNode); }
    if !crate::valid(&*seed) { return TensorResult::<()>::Err(Error::InvalidStorage); }
    if seed.rows != meta(&*graph, root.index, 3) || seed.columns != meta(&*graph, root.index, 4) {
        return TensorResult::<()>::Err(Error::ShapeMismatch);
    }
    let prepared = prepare_backward(&mut *graph, root.index);
    match prepared {
        TensorResult::Ok(flags) => {
            let start = meta(&*graph, root.index, 6);
            copy_region(&*seed.data, &mut *graph.arena, 0, start, seed.rows * seed.columns);
            differentiate(&mut *graph, &flags);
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
    for offset in 0..total {
        let index = offset + 1;
        let base = meta(&*graph, index, 6);
        let elements = meta(&*graph, index, 7);
        zero_region(&mut *graph.arena, base, elements);
    }
    return TensorResult::Ok(flags);
}

fn differentiate(graph: &mut Graph, flags: &[u8]) -> () {
    let total = flags.len();
    for offset in 0..total {
        let index = total - offset;
        if !flag(&*flags, index) { continue; }
        let operation = meta(&*graph, index, 0);
        if operation == 0 { continue; }
        let left = meta(&*graph, index, 1);
        let right = meta(&*graph, index, 2);
        let a = meta(&*graph, left, 5);
        let da = meta(&*graph, left, 6);
        let output_gradient = meta(&*graph, index, 6);
        let rows = meta(&*graph, left, 3);
        let columns = meta(&*graph, left, 4);
        if operation == 9 || operation == 10 {
            axis_sum_backward(&mut *graph.arena, da, output_gradient, rows, columns, operation - 9);
            continue;
        }
        if operation == 11 {
            let selected = meta(&*graph, index, 7);
            range_backward(&mut *graph.arena, da + right * columns, output_gradient, selected);
            continue;
        }
        if operation == 12 {
            let db = meta(&*graph, right, 6);
            let split = rows * columns;
            let rest = meta(&*graph, right, 7);
            range_backward(&mut *graph.arena, da, output_gradient, split);
            range_backward(&mut *graph.arena, db, output_gradient + split, rest);
            continue;
        }
        if operation == 3 {
            rectifier_backward(&mut *graph.arena, a, da, output_gradient, rows * columns);
        } else {
            if operation == 7 {
                reduction_backward(&mut *graph.arena, da, output_gradient, rows * columns);
            } else {
                let b = meta(&*graph, right, 5);
                let db = meta(&*graph, right, 6);
                if operation == 2 {
                    let output_columns = meta(&*graph, right, 4);
                    matrix_backward(&mut *graph.arena, a, b, da, db, output_gradient, rows, columns, output_columns);
                } else {
                    if operation == 4 {
                        mse_backward(&mut *graph.arena, a, b, da, db, output_gradient, rows * columns);
                    } else {
                        pair_backward(&mut *graph.arena, a, b, da, db, output_gradient, rows * columns, columns, operation);
                    }
                }
            }
        }
    }
    return;
}

fn range_backward(arena: &mut [u8], input_gradient: i32, output_gradient: i32, length: i32) -> () {
    for offset in 0..length {
        let upstream = crate::codec::load(&*arena, output_gradient + offset);
        accumulate(&mut *arena, input_gradient + offset, upstream);
    }
    return;
}

fn rectifier_backward(arena: &mut [u8], a: i32, da: i32, output_gradient: i32, elements: i32) -> () {
    for element in 0..elements {
        let number = crate::codec::load(&*arena, a + element);
        let upstream = crate::codec::load(&*arena, output_gradient + element);
        let mut derivative = 0.0;
        if number > 0.0 { derivative = 1.0; }
        if number != number { derivative = number; }
        accumulate(&mut *arena, da + element, upstream * derivative);
    }
    return;
}

fn reduction_backward(arena: &mut [u8], da: i32, output_gradient: i32, elements: i32) -> () {
    let upstream = crate::codec::load(&*arena, output_gradient) / elements.to_f64();
    for element in 0..elements { accumulate(&mut *arena, da + element, upstream); }
    return;
}

fn axis_sum_backward(arena: &mut [u8], gradient_start: i32, output: i32, rows: i32, columns: i32, axis: i32) -> () {
    if rows == 0 || columns == 0 { return; }
    for row in 0..rows {
        for column in 0..columns {
            let mut seed_index = row;
            if axis == 0 { seed_index = column; }
            let upstream = crate::codec::load(&*arena, output + seed_index);
            accumulate(&mut *arena, gradient_start + row * columns + column, upstream);
        }
    }
    return;
}

fn matrix_backward(arena: &mut [u8], a: i32, b: i32, da: i32, db: i32, output_gradient: i32, rows: i32, inner: i32, columns: i32) -> () {
    for row in 0..rows {
        for column in 0..columns {
            let upstream = crate::codec::load(&*arena, output_gradient + row * columns + column);
            for index in 0..inner {
                let first = crate::codec::load(&*arena, a + row * inner + index);
                let second = crate::codec::load(&*arena, b + index * columns + column);
                accumulate(&mut *arena, da + row * inner + index, upstream * second);
                accumulate(&mut *arena, db + index * columns + column, first * upstream);
            }
        }
    }
    return;
}

fn mse_backward(arena: &mut [u8], a: i32, b: i32, da: i32, db: i32, output_gradient: i32, elements: i32) -> () {
    let upstream = crate::codec::load(&*arena, output_gradient);
    let scale = 2.0 * upstream / elements.to_f64();
    for element in 0..elements {
        let first = crate::codec::load(&*arena, a + element);
        let second = crate::codec::load(&*arena, b + element);
        let delta = scale * (first - second);
        accumulate(&mut *arena, da + element, delta);
        accumulate(&mut *arena, db + element, -delta);
    }
    return;
}

fn pair_backward(arena: &mut [u8], a: i32, b: i32, da: i32, db: i32, output_gradient: i32, elements: i32, columns: i32, operation: i32) -> () {
    for element in 0..elements {
        let mut second_index = element;
        if operation == 5 { second_index = element % columns; }
        let upstream = crate::codec::load(&*arena, output_gradient + element);
        let mut left_delta = upstream;
        let mut right_delta = upstream;
        if operation == 6 {
            let first = crate::codec::load(&*arena, a + element);
            let second = crate::codec::load(&*arena, b + second_index);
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
    if !live(&*graph, &*variable) { return TensorResult::<()>:: Err(Error::InvalidNode); }
    if !crate::valid(&*target) { return TensorResult::<()>:: Err(Error::InvalidStorage); }
    if target.rows != meta(&*graph, variable.index, 3) || target.columns != meta(&*graph, variable.index, 4) {
        return TensorResult::<()>:: Err(Error::ShapeMismatch);
    }
    if !finite(rate) || rate < 0.0 { return TensorResult::<()>:: Err(Error::InvalidRate); }
    let start = meta(&*graph, variable.index, 6);
    let elements = target.rows * target.columns;
    if !step_valid(&*target.data, &*graph.arena, start, elements, rate) {
        return TensorResult::<()>:: Err(Error::NonFinite);
    }
    return TensorResult::Ok(());
}

pub fn sgd_update(target: &mut Tensor, graph: &Graph, variable: &Variable, rate: f64) -> TensorResult<()>{
    let checked = validate_sgd_update(&*target, &*graph, &*variable, rate);
    match checked { TensorResult::Ok(done) => {}, TensorResult::Err(error) => { return TensorResult::<()>:: Err(error); } }
    let start = meta(&*graph, variable.index, 6);
    let elements = target.rows * target.columns;
    step_commit(&mut *target.data, &*graph.arena, start, elements, rate);
    return TensorResult::Ok(());
}

pub fn value_at(graph: &Graph, variable: &Variable, row: i32, column: i32) -> TensorResult<f64>{
    if !live(&*graph, &*variable) { return TensorResult::<f64>:: Err(Error::InvalidNode); }
    let rows = meta(&*graph, variable.index, 3);
    let columns = meta(&*graph, variable.index, 4);
    if row < 0 || column < 0 || row >= rows || column >= columns { return TensorResult::<f64>:: Err(Error::Bounds); }
    let start = meta(&*graph, variable.index, 5);
    return TensorResult::Ok(crate::codec::load(&*graph.arena, start + row * columns + column));
}

pub fn gradient_at(graph: &Graph, variable: &Variable, row: i32, column: i32) -> TensorResult<f64>{
    if !live(&*graph, &*variable) { return TensorResult::<f64>:: Err(Error::InvalidNode); }
    let rows = meta(&*graph, variable.index, 3);
    let columns = meta(&*graph, variable.index, 4);
    if row < 0 || column < 0 || row >= rows || column >= columns { return TensorResult::<f64>:: Err(Error::Bounds); }
    let start = meta(&*graph, variable.index, 6);
    return TensorResult::Ok(crate::codec::load(&*graph.arena, start + row * columns + column));
}

fn step_valid(parameters: &[u8], gradients: &[u8], start: i32, elements: i32, rate: f64) -> bool {
    for element in 0..elements {
        let parameter = crate::codec::load(&*parameters, element);
        let derivative = crate::codec::load(&*gradients, start + element);
        let candidate = parameter - rate * derivative;
        if !finite(candidate) { return false; }
    }
    return true;
}

fn step_commit(parameters: &mut [u8], gradients: &[u8], start: i32, elements: i32, rate: f64) -> () {
    for element in 0..elements {
        let parameter = crate::codec::load(&*parameters, element);
        let derivative = crate::codec::load(&*gradients, start + element);
        crate::codec::store(&mut *parameters, element, parameter - rate * derivative);
    }
    return;
}
