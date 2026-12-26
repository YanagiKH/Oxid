pub mod codec;
pub mod graph;
pub mod model;
pub mod optimizer;
pub mod data;
pub mod view;

use alloc::vec::Vec;
use alloc::bytes::GrowStatus;
use alloc::vec::new as new_values;
use alloc::vec::len;
use alloc::vec::try_resize;

pub enum Error {
    NegativeShape,
    SizeOverflow,
    ShapeMismatch,
    Bounds,
    AllocationFailed,
    MemoryLimit,
    InvalidStorage,
    EmptyReduction,
    InvalidNode,
    GraphCapacity,
    NonFinite,
    InvalidRate,
    InvalidOptimizer,
    StepOverflow,
    InvalidCheckpoint,
    IoError(i32),
    WriteZero
}

pub enum TensorResult<T> { Ok(T), Err(Error) }

pub struct Tensor { rows: i32, columns: i32, data: Vec<f64> }

pub fn empty() -> Tensor { return Tensor { rows: 0, columns: 0, data: new_values::<f64>() }; }
pub fn row_count(value: &Tensor) -> i32 { return value.rows; }
pub fn column_count(value: &Tensor) -> i32 { return value.columns; }

pub fn reshape(value: &mut Tensor, rows: i32, columns: i32) -> TensorResult<()> {
    if rows < 0 || columns < 0 { return TensorResult::<()>::Err(Error::NegativeShape); }
    if rows != 0 && columns > 268435455 / rows { return TensorResult::<()>::Err(Error::SizeOverflow); }
    if !valid(&*value) { return TensorResult::<()>::Err(Error::InvalidStorage); }
    if rows * columns != value.rows * value.columns { return TensorResult::<()>::Err(Error::ShapeMismatch); }
    value.rows = rows;
    value.columns = columns;
    return TensorResult::Ok(());
}

/// Copy a rectangular region. Offsets and strides count elements.
/// A negative stride reverses an axis. Zero repeats the same value.
/// ```oxid,test
/// fn main() -> i32 {
///     let source = [1.0, 2.0, 3.0, 4.0];
///     let made = from_strided_slice(2, 2, &source, 1, 2, -1);
///     match made {
///         TensorResult::Ok(matrix) => {
///             let last = get(&matrix, 1, 1);
///             match last {
///                 TensorResult::Ok(number) => { if number == 3.0 { return 0; } return 1; },
///                 TensorResult::Err(error) => { return 2; },
///             }
///         },
///         TensorResult::Err(error) => { return 3; },
///     }
/// }
/// ```
pub fn from_strided_slice(rows: i32, columns: i32, values: &[f64], offset: i32, row_stride: i32, column_stride: i32) -> TensorResult<Tensor> {
    if rows < 0 || columns < 0 { return TensorResult::<Tensor>::Err(Error::NegativeShape); }
    if rows != 0 && columns > 268435455 / rows { return TensorResult::<Tensor>::Err(Error::SizeOverflow); }
    if offset < 0 || offset > values.len() { return TensorResult::<Tensor>::Err(Error::Bounds); }
    if rows == 0 || columns == 0 { return filled(rows, columns, 0.0); }

    // Every reachable index lies between the minimum and maximum corners.
    // Check those in i64 before allocating or multiplying strides in i32.
    let origin = offset.to_i64_checked();
    let limit = values.len();
    let length = limit.to_i64_checked();
    let down = rows.to_i64_checked() - 1i64;
    let across = columns.to_i64_checked() - 1i64;
    let last_row = origin + down * row_stride.to_i64_checked();
    let step = across * column_stride.to_i64_checked();
    let last_column = origin + step;
    let end = last_row + step;
    if origin >= length || last_row < 0i64 || last_row >= length || last_column < 0i64 || last_column >= length || end < 0i64 || end >= length {
        return TensorResult::<Tensor>::Err(Error::Bounds);
    }
    let made = filled(rows, columns, 0.0);
    match made {
        TensorResult::Ok(tensor) => {
            let mut output = tensor;
            for row in 0..rows {
                let start = offset + row * row_stride;
                for column in 0..columns {
                    output.data[row * columns + column] = values[start + column * column_stride];
                }
            }
            return TensorResult::Ok(output);
        },
        TensorResult::Err(error) => { return TensorResult::<Tensor>::Err(error); },
    }
}

pub fn transpose(value: &Tensor) -> TensorResult<Tensor> {
    if !valid(&*value) { return TensorResult::<Tensor>::Err(Error::InvalidStorage); }
    let rows = value.rows;
    let columns = value.columns;
    return from_strided_slice(columns, rows, &*value.data, 0, 1, columns);
}

pub fn broadcast_to(value: &Tensor, rows: i32, columns: i32) -> TensorResult<Tensor> {
    if rows < 0 || columns < 0 { return TensorResult::<Tensor>::Err(Error::NegativeShape); }
    if !valid(&*value) { return TensorResult::<Tensor>::Err(Error::InvalidStorage); }
    let source_rows = value.rows;
    let source_columns = value.columns;
    if (source_rows != rows && source_rows != 1) || (source_columns != columns && source_columns != 1) {
        return TensorResult::<Tensor>::Err(Error::ShapeMismatch);
    }
    let mut row_stride = source_columns;
    let mut column_stride = 1;
    if source_rows == 1 { row_stride = 0; }
    if source_columns == 1 { column_stride = 0; }
    return from_strided_slice(rows, columns, &*value.data, 0, row_stride, column_stride);
}

pub fn slice_rows(value: &Tensor, start: i32, end: i32) -> TensorResult<Tensor> {
    if !valid(&*value) { return TensorResult::<Tensor>::Err(Error::InvalidStorage); }
    if start < 0 || end < start || end > value.rows { return TensorResult::<Tensor>::Err(Error::Bounds); }
    let columns = value.columns;
    let made = filled(end - start, columns, 0.0);
    match made {
        TensorResult::Ok(tensor) => {
            let mut output = tensor;
            let first_element = start * columns;
            let end_element = end * columns;
            copy_elements(&*value.data[first_element..end_element], &mut output.data);
            return TensorResult::Ok(output);
        },
        TensorResult::Err(error) => { return TensorResult::<Tensor>::Err(error); },
    }
}

pub fn concat_rows(first: &Tensor, second: &Tensor) -> TensorResult<Tensor> {
    if !valid(&*first) || !valid(&*second) { return TensorResult::<Tensor>::Err(Error::InvalidStorage); }
    if first.columns != second.columns { return TensorResult::<Tensor>::Err(Error::ShapeMismatch); }
    if first.rows > 2147483647 - second.rows { return TensorResult::<Tensor>::Err(Error::SizeOverflow); }
    let made = filled(first.rows + second.rows, first.columns, 0.0);
    match made {
        TensorResult::Ok(tensor) => {
            let mut output = tensor;
            let split = len(&*first.data);
            let values = len(&output.data);
            copy_elements(&*first.data, &mut output.data[0..split]);
            copy_elements(&*second.data, &mut output.data[split..values]);
            return TensorResult::Ok(output);
        },
        TensorResult::Err(error) => { return TensorResult::<Tensor>::Err(error); },
    }
}

fn sum_strided(values: &[f64], start: i32, stride: i32, count: i32) -> f64 {
    let mut sum = 0.0;
    for element in 0..count { sum = sum + values[start + element * stride]; }
    return sum;
}

pub fn sum_axis(value: &Tensor, axis: i32) -> TensorResult<Tensor> {
    if axis < 0 || axis > 1 { return TensorResult::<Tensor>::Err(Error::Bounds); }
    if !valid(&*value) { return TensorResult::<Tensor>::Err(Error::InvalidStorage); }
    let rows = value.rows;
    let columns = value.columns;
    let mut output_rows = rows;
    let mut output_columns = columns;
    if axis == 0 { output_rows = 1; } else { output_columns = 1; }
    let made = filled(output_rows, output_columns, 0.0);
    match made {
        TensorResult::Ok(tensor) => {
            let mut output = tensor;
            if axis == 0 {
                for column in 0..columns {
                    let total = sum_strided(&*value.data, column, columns, rows);
                    output.data[column] = total;
                }
            } else {
                for row in 0..rows {
                    let total = sum_strided(&*value.data, row * columns, 1, columns);
                    output.data[row] = total;
                }
            }
            return TensorResult::Ok(output);
        },
        TensorResult::Err(error) => { return TensorResult::<Tensor>::Err(error); },
    }
}

pub fn from_slice(rows: i32, columns: i32, values: &[f64]) -> TensorResult<Tensor>{
    if rows < 0 || columns < 0 { return TensorResult::<Tensor>:: Err(Error::NegativeShape); }
    if rows != 0 {
        if columns > 268435455 / rows { return TensorResult::<Tensor>:: Err(Error::SizeOverflow); }
    }
    if values.len() != rows * columns { return TensorResult::<Tensor>:: Err(Error::ShapeMismatch); }
    let mut output = empty();
    let made = filled(rows, columns, 0.0);
    match made {
        TensorResult::Ok(value) => { output = value; },
        TensorResult::Err(error) => { return TensorResult::<Tensor>:: Err(error); }
    }
    copy_elements(&*values, &mut output.data);
    return TensorResult::Ok(output);
}

pub fn copy_values(value: &Tensor, target: &mut [f64]) -> TensorResult<()>{
    if !valid(&*value) { return TensorResult::<()>:: Err(Error::InvalidStorage); }
    if target.len() != value.rows * value.columns { return TensorResult::<()>:: Err(Error::ShapeMismatch); }
    copy_elements(&*value.data, &mut *target);
    return TensorResult::Ok(());
}

pub fn duplicate(value: &Tensor) -> TensorResult<Tensor>{
    if !valid(&*value) { return TensorResult::<Tensor>:: Err(Error::InvalidStorage); }
    let mut output = empty();
    let made = filled(value.rows, value.columns, 0.0);
    match made {
        TensorResult::Ok(tensor) => { output = tensor; },
        TensorResult::Err(error) => { return TensorResult::<Tensor>:: Err(error); }
    }
    copy_elements(&*value.data, &mut output.data);
    return TensorResult::Ok(output);
}

fn copy_elements(source: &[f64], target: &mut [f64]) -> () {
    for index in 0..source.len() { target[index] = source[index]; }
    return;
}

pub fn matmul(left: &Tensor, right: &Tensor) -> TensorResult<Tensor>{
    if !valid(&*left) || !valid(&*right) { return TensorResult::<Tensor>:: Err(Error::InvalidStorage); }
    if left.columns != right.rows { return TensorResult::<Tensor>:: Err(Error::ShapeMismatch); }
    let mut output = empty();
    let made = filled(left.rows, right.columns, 0.0);
    match made {
        TensorResult::Ok(tensor) => { output = tensor; },
        TensorResult::Err(error) => { return TensorResult::<Tensor>:: Err(error); }
    }
    let rows = left.rows;
    let inner = left.columns;
    let columns = right.columns;
    matmul_into(&*left.data, &*right.data, &mut output.data, rows, inner, columns);
    return TensorResult::Ok(output);
}

fn matmul_into(left: &[f64], right: &[f64], output: &mut [f64], rows: i32, inner: i32, columns: i32) -> () {
    for row in 0..rows {
        for column in 0..columns {
            let mut sum = 0.0;
            for index in 0..inner {
                let a = left[row * inner + index];
                let b = right[index * columns + column];
                sum = sum + a * b;
            }
            output[row * columns + column] = sum;
        }
    }
    return;
}

pub fn add(left: &Tensor, right: &Tensor) -> TensorResult<Tensor>{
    return pairwise(&*left, &*right, 0);
}

pub fn multiply(left: &Tensor, right: &Tensor) -> TensorResult<Tensor>{
    return pairwise(&*left, &*right, 1);
}

fn pairwise(left: &Tensor, right: &Tensor, operation: i32) -> TensorResult<Tensor>{
    if !valid(&*left) || !valid(&*right) { return TensorResult::<Tensor>:: Err(Error::InvalidStorage); }
    if left.rows != right.rows || left.columns != right.columns { return TensorResult::<Tensor>:: Err(Error::ShapeMismatch); }
    let mut output = empty();
    let made = filled(left.rows, left.columns, 0.0);
    match made {
        TensorResult::Ok(tensor) => { output = tensor; },
        TensorResult::Err(error) => { return TensorResult::<Tensor>:: Err(error); }
    }
    let elements = left.rows * left.columns;
    pairwise_into(&*left.data, &*right.data, &mut output.data, elements, operation);
    return TensorResult::Ok(output);
}

fn pairwise_into(left: &[f64], right: &[f64], output: &mut [f64], elements: i32, operation: i32) -> () {
    for element in 0..elements {
        let a = left[element];
        let b = right[element];
        let mut result = a + b;
        if operation == 1 { result = a * b; }
        output[element] = result;
    }
    return;
}

pub fn relu(value: &Tensor) -> TensorResult<Tensor>{
    let mut output = empty();
    let made = duplicate(&*value);
    match made {
        TensorResult::Ok(tensor) => { output = tensor; },
        TensorResult::Err(error) => { return TensorResult::<Tensor>:: Err(error); }
    }
    let elements = output.rows * output.columns;
    relu_into(&mut output.data, elements);
    return TensorResult::Ok(output);
}

fn relu_into(values: &mut [f64], elements: i32) -> () {
    for element in 0..elements {
        let value = values[element];
        if value < 0.0 { values[element] = 0.0; }
    }
    return;
}

pub fn mean(value: &Tensor) -> TensorResult<f64>{
    if !valid(&*value) { return TensorResult::<f64>:: Err(Error::InvalidStorage); }
    let elements = value.rows * value.columns;
    if elements == 0 { return TensorResult::<f64>:: Err(Error::EmptyReduction); }
    return TensorResult::Ok(mean_values(&*value.data, elements));
}

fn mean_values(values: &[f64], elements: i32) -> f64 {
    let mut sum = 0.0;
    for element in 0..elements { sum = sum + values[element]; }
    return sum / elements.to_f64();
}

pub fn filled(rows: i32, columns: i32, value: f64) -> TensorResult<Tensor>{
    if rows < 0 || columns < 0 { return TensorResult::<Tensor>:: Err(Error::NegativeShape); }
    if rows != 0 {
        if columns > 268435455 / rows { return TensorResult::<Tensor>:: Err(Error::SizeOverflow); }
    }
    let elements = rows * columns;
    let mut data = new_values::<f64>();
    let grown = try_resize(&mut data, elements, value);
    match grown {
        GrowStatus::Ok => {},
        GrowStatus::CapacityOverflow => { return TensorResult::<Tensor>:: Err(Error::SizeOverflow); },
        GrowStatus::AllocationFailed => { return TensorResult::<Tensor>:: Err(Error::AllocationFailed); },
        GrowStatus::MemoryLimit => { return TensorResult::<Tensor>:: Err(Error::MemoryLimit); }
    }
    return TensorResult::Ok(Tensor { rows: rows, columns: columns, data: data });
}

pub fn valid(value: &Tensor) -> bool {
    if value.rows < 0 || value.columns < 0 { return false; }
    if value.rows != 0 {
        if value.columns > 268435455 / value.rows { return false; }
    }
    return len(&*value.data) == value.rows * value.columns;
}

pub fn get(value: &Tensor, row: i32, column: i32) -> TensorResult<f64>{
    if !valid(&*value) { return TensorResult::<f64>:: Err(Error::InvalidStorage); }
    if row < 0 || row >= value.rows || column < 0 || column >= value.columns {
        return TensorResult::<f64>:: Err(Error::Bounds);
    }
    return TensorResult::Ok(value.data[row * value.columns + column]);
}

pub fn set(value: &mut Tensor, row: i32, column: i32, number: f64) -> TensorResult<()>{
    if !valid(&*value) { return TensorResult::<()>:: Err(Error::InvalidStorage); }
    if row < 0 || row >= value.rows || column < 0 || column >= value.columns {
        return TensorResult::<()>:: Err(Error::Bounds);
    }
    let element = row * value.columns + column;
    value.data[element] = number;
    return TensorResult::Ok(());
}

pub fn set_row_from_le_bytes(value: &mut Tensor, row: i32, bytes: &[u8]) -> TensorResult<()> {
    if !valid(&*value) { return TensorResult::<()>::Err(Error::InvalidStorage); }
    if row < 0 || row >= value.rows { return TensorResult::<()>::Err(Error::Bounds); }
    let width = value.columns * 8;
    if bytes.len() != width { return TensorResult::<()>::Err(Error::ShapeMismatch); }
    for column in 0..value.columns {
        let start = column * 8;
        // An all-ones exponent identifies NaN and infinity.
        if (bytes[start + 6] & 240u8) == 240u8 && (bytes[start + 7] & 127u8) == 127u8 {
            return TensorResult::<()>::Err(Error::NonFinite);
        }
    }
    let offset = row * value.columns;
    crate::codec::decode_values(&*bytes, 0, &mut *value.data[offset..offset + value.columns]);
    return TensorResult::Ok(());
}

pub fn add_rows(left: &Tensor, bias: &Tensor) -> TensorResult<Tensor>{
    if !valid(&*left) || !valid(&*bias) { return TensorResult::<Tensor>:: Err(Error::InvalidStorage); }
    if bias.rows != 1 || left.columns != bias.columns { return TensorResult::<Tensor>:: Err(Error::ShapeMismatch); }
    let made = duplicate(&*left);
    match made {
        TensorResult::Ok(tensor) => {
            let mut output = tensor;
            let elements = left.rows * left.columns;
            let columns = left.columns;
            add_rows_into(&mut output.data, &*bias.data, elements, columns);
            return TensorResult::Ok(output);
        },
        TensorResult::Err(error) => { return TensorResult::<Tensor>:: Err(error); }
    }
}

fn add_rows_into(target: &mut [f64], bias: &[f64], elements: i32, columns: i32) -> () {
    for element in 0..elements {
        let previous = target[element];
        let offset = bias[element % columns];
        target[element] = previous + offset;
    }
    return;
}

pub fn mean_squared_error(left: &Tensor, right: &Tensor) -> TensorResult<f64>{
    if !valid(&*left) || !valid(&*right) { return TensorResult::<f64>:: Err(Error::InvalidStorage); }
    if left.rows != right.rows || left.columns != right.columns { return TensorResult::<f64>:: Err(Error::ShapeMismatch); }
    let elements = left.rows * left.columns;
    if elements == 0 { return TensorResult::<f64>:: Err(Error::EmptyReduction); }
    return TensorResult::Ok(mse_values(&*left.data, &*right.data, elements));
}

fn mse_values(left: &[f64], right: &[f64], elements: i32) -> f64 {
    let mut sum = 0.0;
    for element in 0..elements {
        let delta = left[element] - right[element];
        sum = sum + delta * delta;
    }
    return sum / elements.to_f64();
}
