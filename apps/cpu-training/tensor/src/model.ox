use crate::Tensor;
use crate::TensorResult;
use crate::Error;
use crate::graph::Graph;
use crate::graph::Variable;
pub mod checkpoint;
pub mod session;

pub struct Model {
    weights1: Tensor,
    bias1: Tensor,
    weights2: Tensor,
    bias2: Tensor,
    rng: u32,
    updates: u64
}

pub struct Random { state: u32 }

struct Layer { weights: Variable, bias: Variable, output: Variable }
struct TrainingTape { first: Layer, second: Layer, loss: Variable }
struct Gradients { values: Tensor, loss: f64 }

pub fn update_count(model: &Model) -> u64 { return model.updates; }
pub fn input_count(model: &Model) -> i32 { return model.weights1.rows; }
pub fn output_count(model: &Model) -> i32 { return model.weights2.columns; }

pub fn parameter_elements(model: &Model) -> i32 {
    if !crate::valid(&*model.weights1) || !crate::valid(&*model.bias1) || !crate::valid(&*model.weights2) || !crate::valid(&*model.bias2) { return -1; }
    let first = model.weights1.rows * model.weights1.columns;
    let second = model.bias1.rows * model.bias1.columns;
    let third = model.weights2.rows * model.weights2.columns;
    let fourth = model.bias2.rows * model.bias2.columns;
    if second > 268435455 - first { return -1; }
    let subtotal = first + second;
    if third > 268435455 - subtotal { return -1; }
    let almost = subtotal + third;
    if fourth > 268435455 - almost { return -1; }
    return almost + fourth;
}

fn copy_parameter(source: &[f64], target: &mut [f64], start: i32) -> () {
    for index in 0..source.len() { target[start + index] = source[index]; }
    return;
}

pub fn parameters(model: &Model) -> TensorResult<Tensor>{
    let elements = parameter_elements(&*model);
    if elements < 0 { return TensorResult::<Tensor>:: Err(Error::InvalidStorage); }
    let allocated = crate::filled(1, elements, 0.0);
    match allocated {
        TensorResult::Ok(value) => {
            let mut output = value;
            let first = model.weights1.rows * model.weights1.columns;
            let second = model.bias1.rows * model.bias1.columns;
            let third = model.weights2.rows * model.weights2.columns;
            copy_parameter(&*model.weights1.data, &mut output.data, 0);
            copy_parameter(&*model.bias1.data, &mut output.data, first);
            copy_parameter(&*model.weights2.data, &mut output.data, first + second);
            copy_parameter(&*model.bias2.data, &mut output.data, first + second + third);
            return TensorResult::Ok(output);
        },
        TensorResult::Err(error) => { return TensorResult::<Tensor>:: Err(error); }
    }
}

fn restore_parameter(source: &[f64], target: &mut [f64], start: i32) -> () {
    for index in 0..target.len() { target[index] = source[start + index]; }
    return;
}

fn commit_parameters(model: &mut Model, source: &Tensor) -> () {
    let first = model.weights1.rows * model.weights1.columns;
    let second = model.bias1.rows * model.bias1.columns;
    let third = model.weights2.rows * model.weights2.columns;
    restore_parameter(&*source.data, &mut *model.weights1.data, 0);
    restore_parameter(&*source.data, &mut *model.bias1.data, first);
    restore_parameter(&*source.data, &mut *model.weights2.data, first + second);
    restore_parameter(&*source.data, &mut *model.bias2.data, first + second + third);
    return;
}

pub fn set_parameters(model: &mut Model, source: &Tensor) -> TensorResult<()>{
    let elements = parameter_elements(&*model);
    if elements < 0 || !crate::valid(&*source) { return TensorResult::<()>:: Err(Error::InvalidStorage); }
    if source.rows != 1 || source.columns != elements { return TensorResult::<()>:: Err(Error::ShapeMismatch); }
    for index in 0..elements { if !finite(source.data[index]) { return TensorResult::<()>:: Err(Error::NonFinite); } }
    commit_parameters(&mut *model, &*source);
    return TensorResult::Ok(());
}

fn copy_gradient(graph: &Graph, variable: &Variable, rows: i32, columns: i32, output: &mut Tensor, start: i32) -> TensorResult<()>{
    for row in 0..rows {
        for column in 0..columns {
            let read = crate::graph::gradient_at(&*graph, &*variable, row, column);
            match read {
                TensorResult::Ok(value) => { output.data[start + row * columns + column] = value; },
                TensorResult::Err(error) => { return TensorResult::<()>:: Err(error); }
            }
        }
    }
    return TensorResult::Ok(());
}

fn packed_gradients(graph: &Graph, tape: &TrainingTape, model: &Model) -> TensorResult<Tensor>{
    let elements = parameter_elements(&*model);
    if elements < 0 { return TensorResult::<Tensor>:: Err(Error::InvalidStorage); }
    let allocated = crate::filled(1, elements, 0.0);
    match allocated {
        TensorResult::Ok(value) => {
            let mut output = value;
            let first = model.weights1.rows * model.weights1.columns;
            let second = model.bias1.rows * model.bias1.columns;
            let third = model.weights2.rows * model.weights2.columns;
            let copied1 = copy_gradient(&*graph, &*tape.first.weights, model.weights1.rows, model.weights1.columns, &mut output, 0);
            match copied1 { TensorResult::Ok(done) => {}, TensorResult::Err(error) => { return TensorResult::<Tensor>:: Err(error); } }
            let copied2 = copy_gradient(&*graph, &*tape.first.bias, model.bias1.rows, model.bias1.columns, &mut output, first);
            match copied2 { TensorResult::Ok(done) => {}, TensorResult::Err(error) => { return TensorResult::<Tensor>:: Err(error); } }
            let copied3 = copy_gradient(&*graph, &*tape.second.weights, model.weights2.rows, model.weights2.columns, &mut output, first + second);
            match copied3 { TensorResult::Ok(done) => {}, TensorResult::Err(error) => { return TensorResult::<Tensor>:: Err(error); } }
            let copied4 = copy_gradient(&*graph, &*tape.second.bias, model.bias2.rows, model.bias2.columns, &mut output, first + second + third);
            match copied4 { TensorResult::Ok(done) => {}, TensorResult::Err(error) => { return TensorResult::<Tensor>:: Err(error); } }
            return TensorResult::Ok(output);
        },
        TensorResult::Err(error) => { return TensorResult::<Tensor>:: Err(error); }
    }
}

fn differentiated_loss(graph: &mut Graph, tape: &TrainingTape) -> TensorResult<f64> {
    let backward = crate::graph::backward(&mut *graph, &*tape.loss);
    match backward {
        TensorResult::Ok(done) => {},
        TensorResult::Err(error) => { return TensorResult::<f64>::Err(error); },
    }
    let read = crate::graph::value_at(&*graph, &*tape.loss, 0, 0);
    match read {
        TensorResult::Ok(number) => {
            if !finite(number) { return TensorResult::<f64>::Err(Error::NonFinite); }
            return TensorResult::Ok(number);
        },
        TensorResult::Err(error) => { return TensorResult::<f64>::Err(error); },
    }
}

fn gradients(model: &Model, input: &Tensor, expected: &Tensor) -> TensorResult<Gradients>{
    let mut graph = crate::graph::create();
    let made = training_tape(&mut graph, &*model, &*input, &*expected);
    match made {
        TensorResult::Ok(tape) => {
            let mut objective_value = 0.0;
            let read = differentiated_loss(&mut graph, &tape);
            match read { TensorResult::Ok(value) => { objective_value = value; }, TensorResult::Err(error) => { return TensorResult::<Gradients>:: Err(error); } }
            let packed = packed_gradients(&graph, &tape, &*model);
            match packed {
                TensorResult::Ok(values) => { return TensorResult::Ok(Gradients { values: values, loss: objective_value }); },
                TensorResult::Err(error) => { return TensorResult::<Gradients>:: Err(error); }
            }
        },
        TensorResult::Err(error) => { return TensorResult::<Gradients>:: Err(error); }
    }
}

pub fn train_with_optimizer(model: &mut Model, state: &mut crate::optimizer::State, input: &Tensor, expected: &Tensor) -> TensorResult<f64>{
    if model.updates == 18446744073709551615u64 { return TensorResult::<f64>:: Err(Error::StepOverflow); }
    let elements = parameter_elements(&*model);
    if elements < 0 { return TensorResult::<f64>:: Err(Error::InvalidStorage); }
    if crate::optimizer::row_count(&*state) != 1 || crate::optimizer::column_count(&*state) != elements { return TensorResult::<f64>:: Err(Error::ShapeMismatch); }
    let computed = gradients(&*model, &*input, &*expected);
    match computed {
        TensorResult::Ok(gradient) => {
            let copied = parameters(&*model);
            match copied {
                TensorResult::Ok(value) => {
                    let mut target = value;
                    let applied = crate::optimizer::step(&mut *state, &mut target, &gradient.values);
                    match applied { TensorResult::Ok(done) => {}, TensorResult::Err(error) => { return TensorResult::<f64>:: Err(error); } }
                    commit_parameters(&mut *model, &target);
                    model.updates = model.updates + 1u64;
                    return TensorResult::Ok(gradient.loss);
                },
                TensorResult::Err(error) => { return TensorResult::<f64>:: Err(error); }
            }
        },
        TensorResult::Err(error) => { return TensorResult::<f64>:: Err(error); }
    }
}

pub fn parameter(model: &Model, index: i32) -> TensorResult<Tensor>{
    if index == 0 { return crate::duplicate(&*model.weights1); }
    if index == 1 { return crate::duplicate(&*model.bias1); }
    if index == 2 { return crate::duplicate(&*model.weights2); }
    if index == 3 { return crate::duplicate(&*model.bias2); }
    return TensorResult::<Tensor>:: Err(Error::Bounds);
}

fn finite(number: f64) -> bool { return ((number.to_bits() >> 52) & 2047u64) != 2047u64; }

pub fn random(seed: u32) -> Random {
    let mut state = seed;
    if state == 0u32 { state = 1831565813u32; }
    return Random { state: state };
}

pub fn random_state(generator: &Random) -> u32 { return generator.state; }

pub fn next_random(state: &mut Random) -> u32 {
    let mut bits = state.state;
    bits = bits ^ (bits << 13);
    bits = bits ^ (bits >> 17);
    bits = bits ^ (bits << 5);
    state.state = bits;
    return bits;
}

fn root(number: f64) -> f64 {
    return number.sqrt();
}

fn initialize_values(values: &mut [f64], state: &mut Random, fan_in: i32) -> () {
    let scale = root(6.0 / fan_in.to_f64());
    for element in 0..values.len() {
        let draw = next_random(&mut *state) >> 8;
        let number = (draw.to_f64() / 16777216.0 * 2.0 - 1.0) * scale;
        values[element] = number;
    }
    return;
}

pub fn initialize(inputs: i32, hidden: i32, outputs: i32, seed: u32) -> TensorResult<Model>{
    if inputs <= 0 || hidden <= 0 || outputs <= 0 { return TensorResult::<Model>:: Err(Error::NegativeShape); }
    let mut state = random(seed);
    let mut weights1 = crate::empty();
    let mut bias1 = crate::empty();
    let mut weights2 = crate::empty();
    let mut bias2 = crate::empty();
    let first = crate::filled(inputs, hidden, 0.0);
    match first { TensorResult::Ok(tensor) => { weights1 = tensor; }, TensorResult::Err(error) => { return TensorResult::<Model>:: Err(error); } }
    let second = crate::filled(1, hidden, 0.0);
    match second { TensorResult::Ok(tensor) => { bias1 = tensor; }, TensorResult::Err(error) => { return TensorResult::<Model>:: Err(error); } }
    let third = crate::filled(hidden, outputs, 0.0);
    match third { TensorResult::Ok(tensor) => { weights2 = tensor; }, TensorResult::Err(error) => { return TensorResult::<Model>:: Err(error); } }
    let fourth = crate::filled(1, outputs, 0.0);
    match fourth { TensorResult::Ok(tensor) => { bias2 = tensor; }, TensorResult::Err(error) => { return TensorResult::<Model>:: Err(error); } }
    initialize_values(&mut weights1.data, &mut state, inputs);
    initialize_values(&mut weights2.data, &mut state, hidden);
    return TensorResult::Ok(Model { weights1: weights1, bias1: bias1, weights2: weights2, bias2: bias2, rng: state.state, updates: 0u64 });
}

fn dense_into(inputs: &[f64], weights: &[f64], bias: &[f64], output: &mut [f64], rows: i32, inner: i32, columns: i32, rectify: bool) -> () {
    for row in 0..rows {
        for column in 0..columns {
            let mut sum = 0.0;
            for index in 0..inner {
                sum = sum + inputs[row * inner + index] * weights[index * columns + column];
            }
            let mut value = sum + bias[column];
            if rectify && value < 0.0 { value = 0.0; }
            output[row * columns + column] = value;
        }
    }
    return;
}

fn dense(input: &Tensor, weights: &Tensor, bias: &Tensor, rectify: bool) -> TensorResult<Tensor>{
    if !crate::valid(&*input) || !crate::valid(&*weights) || !crate::valid(&*bias) {
        return TensorResult::<Tensor>::Err(Error::InvalidStorage);
    }
    if input.columns != weights.rows || bias.rows != 1 || bias.columns != weights.columns {
        return TensorResult::<Tensor>::Err(Error::ShapeMismatch);
    }
    let made = crate::filled(input.rows, weights.columns, 0.0);
    match made {
        TensorResult::Ok(tensor) => {
            let mut output = tensor;
            dense_into(&*input.data, &*weights.data, &*bias.data, &mut output.data, input.rows, input.columns, weights.columns, rectify);
            return TensorResult::Ok(output);
        },
        TensorResult::Err(error) => { return TensorResult::<Tensor>::Err(error); },
    }
}

pub fn predict(model: &Model, input: &Tensor) -> TensorResult<Tensor>{
    let first = dense(&*input, &*model.weights1, &*model.bias1, true);
    match first {
        TensorResult::Ok(hidden) => { return dense(&hidden, &*model.weights2, &*model.bias2, false); },
        TensorResult::Err(error) => { return TensorResult::<Tensor>::Err(error); },
    }
}

pub fn loss(model: &Model, input: &Tensor, expected: &Tensor) -> TensorResult<f64>{
    let predicted = predict(&*model, &*input);
    match predicted {
        TensorResult::Ok(tensor) => { return crate::mean_squared_error(&tensor, &*expected); },
        TensorResult::Err(error) => { return TensorResult::<f64>:: Err(error); }
    }
}

// For two input channels, keep both samples in registers for the whole row.
// The leading zero and the order of the two products match the dense layer,
// including the sign of a zero sum.
fn paired_regression_mse(inputs: &[f64], targets: &[f64], first: &[f64], offsets: &[f64],
                  second: &[f64], bias: &[f64], storage: &mut [f64],
                  rows: i32, hidden: i32, training: bool) -> f64 {
    let first_bias = 2 * hidden;
    let second_weights = first_bias + hidden;
    let second_bias = second_weights + hidden;
    let activations = second_bias + 1;
    let scale = 2.0 / rows.to_f64();
    let intercept = bias[0];
    let mut squared = 0.0;
    for row in 0..rows {
        let left = inputs[row * 2];
        let right = inputs[row * 2 + 1];
        let mut total = 0.0;
        for unit in 0..hidden {
            let projection = 0.0 + left * first[unit] + right * first[hidden + unit];
            let mut value = projection + offsets[unit];
            if value < 0.0 { value = 0.0; }
            if training { storage[activations + unit] = value; }
            total = total + value * second[unit];
        }
        let residual = total + intercept - targets[row];
        squared = squared + residual * residual;
        if !training { continue; }
        let delta = scale * residual;
        let previous_bias = storage[second_bias];
        storage[second_bias] = previous_bias + delta;
        for unit in 0..hidden {
            let value = storage[activations + unit];
            let previous = storage[second_weights + unit];
            storage[second_weights + unit] = previous + value * delta;
            let mut derivative = 0.0;
            if value > 0.0 { derivative = 1.0; }
            let upstream = (0.0 + delta * second[unit]) * derivative;
            let previous_unit = storage[first_bias + unit];
            storage[first_bias + unit] = previous_unit + upstream;
            let previous_left = storage[unit];
            storage[unit] = previous_left + left * upstream;
            let previous_right = storage[hidden + unit];
            storage[hidden + unit] = previous_right + right * upstream;
        }
    }
    return squared / rows.to_f64();
}

// With one output each unit has exactly one upstream contribution. Accumulate
// it directly, keeping the same reduction order as the general matrix path.
fn regression_mse(inputs: &[f64], targets: &[f64], first: &[f64], offsets: &[f64],
                  second: &[f64], bias: &[f64], storage: &mut [f64],
                  rows: i32, features: i32, hidden: i32, training: bool) -> f64 {
    let first_bias = features * hidden;
    let second_weights = first_bias + hidden;
    let second_bias = second_weights + hidden;
    let activations = second_bias + 1;
    let scale = 2.0 / rows.to_f64();
    let intercept = bias[0];
    let mut squared = 0.0;
    for row in 0..rows {
        let x = row * features;
        let mut total = 0.0;
        for unit in 0..hidden {
            let mut projection = 0.0;
            for column in 0..features {
                projection = projection + inputs[x + column] * first[column * hidden + unit];
            }
            let mut value = projection + offsets[unit];
            if value < 0.0 { value = 0.0; }
            if training { storage[activations + unit] = value; }
            total = total + value * second[unit];
        }
        let residual = total + intercept - targets[row];
        squared = squared + residual * residual;
        if !training { continue; }
        let delta = scale * residual;
        let previous_bias = storage[second_bias];
        storage[second_bias] = previous_bias + delta;
        for unit in 0..hidden {
            let value = storage[activations + unit];
            let previous = storage[second_weights + unit];
            storage[second_weights + unit] = previous + value * delta;
            let mut derivative = 0.0;
            if value > 0.0 { derivative = 1.0; }
            let upstream = (0.0 + delta * second[unit]) * derivative;
            let previous_unit = storage[first_bias + unit];
            storage[first_bias + unit] = previous_unit + upstream;
            for column in 0..features {
                let slot = column * hidden + unit;
                let old = storage[slot];
                storage[slot] = old + inputs[x + column] * upstream;
            }
        }
    }
    return squared / rows.to_f64();
}

// Accumulate a row at a time in the same order as the two linear layers
// and the MSE node. Only the current row's activations and adjoints are live.
fn batch_mse(inputs: &[f64], targets: &[f64], first: &[f64], offsets: &[f64],
                   second: &[f64], bias: &[f64], storage: &mut [f64],
                   rows: i32, features: i32, hidden: i32, outputs: i32, training: bool) -> f64 {
    if outputs == 1 {
        if features == 2 {
            return paired_regression_mse(&*inputs, &*targets, &*first, &*offsets, &*second, &*bias,
                &mut *storage, rows, hidden, training);
        }
        return regression_mse(&*inputs, &*targets, &*first, &*offsets, &*second, &*bias,
            &mut *storage, rows, features, hidden, training);
    }
    let first_bias = features * hidden;
    let second_weights = first_bias + hidden;
    let second_bias = second_weights + hidden * outputs;
    let mut activations = 0;
    if training { activations = second_bias + outputs; }
    let adjoints = activations + hidden;
    let count = rows * outputs;
    let scale = 2.0 / count.to_f64();
    let mut squared = 0.0;
    for row in 0..rows {
        let x = row * features;
        for unit in 0..hidden {
            let mut projection = 0.0;
            for column in 0..features {
                projection = projection + inputs[x + column] * first[column * hidden + unit];
            }
            let mut value = projection + offsets[unit];
            if value < 0.0 { value = 0.0; }
            storage[activations + unit] = value;
            if training { storage[adjoints + unit] = 0.0; }
        }
        for output in 0..outputs {
            let mut total = 0.0;
            for unit in 0..hidden {
                total = total + storage[activations + unit] * second[unit * outputs + output];
            }
            let residual = total + bias[output] - targets[row * outputs + output];
            squared = squared + residual * residual;
            if !training { continue; }
            let delta = scale * residual;
            let previous_bias = storage[second_bias + output];
            storage[second_bias + output] = previous_bias + delta;
            for unit in 0..hidden {
                let weight = unit * outputs + output;
                let previous = storage[second_weights + weight];
                let value = storage[activations + unit];
                storage[second_weights + weight] = previous + value * delta;
                let upstream = storage[adjoints + unit];
                storage[adjoints + unit] = upstream + delta * second[weight];
            }
        }
        if !training { continue; }
        for unit in 0..hidden {
            let mut derivative = 0.0;
            if storage[activations + unit] > 0.0 { derivative = 1.0; }
            let delta = storage[adjoints + unit] * derivative;
            let previous_bias = storage[first_bias + unit];
            storage[first_bias + unit] = previous_bias + delta;
            for column in 0..features {
                let slot = column * hidden + unit;
                let previous = storage[slot];
                storage[slot] = previous + inputs[x + column] * delta;
            }
        }
    }
    return squared / count.to_f64();
}

fn prepare_step(values: &[f64], storage: &mut [f64], start: i32, rate: f64) -> bool {
    for index in 0..values.len() {
        let derivative = storage[start + index];
        let candidate = values[index] - rate * derivative;
        if !finite(candidate) { return false; }
        storage[start + index] = candidate;
    }
    return true;
}

fn batch_size_check(model: &Model, input: &Tensor, expected: &Tensor) -> TensorResult<i32> {
    let total_parameters = parameter_elements(&*model);
    if total_parameters < 0 || !crate::valid(&*input) || !crate::valid(&*expected) {
        return TensorResult::<i32>::Err(Error::InvalidStorage);
    }
    let outputs = model.weights2.columns;
    if input.columns != model.weights1.rows || input.rows != expected.rows || expected.columns != outputs {
        return TensorResult::<i32>::Err(Error::ShapeMismatch);
    }
    if input.rows == 0 { return TensorResult::<i32>::Err(Error::EmptyReduction); }
    return TensorResult::Ok(total_parameters);
}

/// Measure mean squared error without keeping a batch of hidden activations.
pub fn streaming_loss(model: &Model, input: &Tensor, expected: &Tensor) -> TensorResult<f64> {
    let checked = batch_size_check(&*model, &*input, &*expected);
    match checked {
        TensorResult::Err(error) => { return TensorResult::<f64>::Err(error); },
        TensorResult::Ok(count) => {},
    }
    let hidden = model.weights1.columns;
    let mut scratch = hidden;
    if expected.columns == 1 { scratch = 0; }
    let allocated = crate::filled(1, scratch, 0.0);
    match allocated {
        TensorResult::Err(error) => { return TensorResult::<f64>::Err(error); },
        TensorResult::Ok(buffer) => {
            let mut storage = buffer;
            let loss_value = batch_mse(&*input.data, &*expected.data, &*model.weights1.data,
                &*model.bias1.data, &*model.weights2.data, &*model.bias2.data, &mut storage.data,
                input.rows, input.columns, hidden, expected.columns, false);
            if !finite(loss_value) { return TensorResult::<f64>::Err(Error::NonFinite); }
            return TensorResult::Ok(loss_value);
        },
    }
}

/// Train one batch of a two-layer ReLU model with a row of temporary activations.
pub fn train_streaming_step(model: &mut Model, input: &Tensor, expected: &Tensor, rate: f64) -> TensorResult<f64> {
    if model.updates == 18446744073709551615u64 { return TensorResult::<f64>::Err(Error::StepOverflow); }
    if !finite(rate) || rate < 0.0 { return TensorResult::<f64>::Err(Error::InvalidRate); }
    let checked = batch_size_check(&*model, &*input, &*expected);
    let mut total_parameters = 0;
    match checked {
        TensorResult::Err(error) => { return TensorResult::<f64>::Err(error); },
        TensorResult::Ok(count) => { total_parameters = count; },
    }
    let hidden = model.weights1.columns;
    let outputs = model.weights2.columns;
    let mut buffers = 2;
    if outputs == 1 { buffers = 1; }
    if hidden > (268435455 - total_parameters) / buffers { return TensorResult::<f64>::Err(Error::SizeOverflow); }
    let allocated = crate::filled(1, total_parameters + buffers * hidden, 0.0);
    match allocated {
        TensorResult::Err(error) => { return TensorResult::<f64>::Err(error); },
        TensorResult::Ok(buffer) => {
            let mut storage = buffer;
            let loss_value = batch_mse(&*input.data, &*expected.data, &*model.weights1.data,
                &*model.bias1.data, &*model.weights2.data, &*model.bias2.data, &mut storage.data,
                input.rows, input.columns, hidden, outputs, true);
            let first_bias = input.columns * hidden;
            let second_weights = first_bias + hidden;
            let second_bias = second_weights + hidden * outputs;
            if !finite(loss_value)
                || !prepare_step(&*model.weights1.data, &mut storage.data, 0, rate)
                || !prepare_step(&*model.bias1.data, &mut storage.data, first_bias, rate)
                || !prepare_step(&*model.weights2.data, &mut storage.data, second_weights, rate)
                || !prepare_step(&*model.bias2.data, &mut storage.data, second_bias, rate) {
                return TensorResult::<f64>::Err(Error::NonFinite);
            }
            // No model fields change until all four candidate tensors are finite.
            commit_parameters(&mut *model, &storage);
            model.updates = model.updates + 1u64;
            return TensorResult::Ok(loss_value);
        },
    }
}

pub fn train_step(model: &mut Model, input: &Tensor, expected: &Tensor, rate: f64) -> TensorResult<f64>{
    if model.updates == 18446744073709551615u64 { return TensorResult::<f64>:: Err(Error::StepOverflow); }
    if !finite(rate) || rate < 0.0 { return TensorResult::<f64>:: Err(Error::InvalidRate); }
    if parameter_elements(&*model) < 0 { return TensorResult::<f64>::Err(Error::NegativeShape); }
    let mut graph = crate::graph::create();
    let made = training_tape(&mut graph, &*model, &*input, &*expected);
    match made {
        TensorResult::Ok(tape) => {
            let objective = differentiated_loss(&mut graph, &tape);
            match objective {
                TensorResult::Ok(number) => {
                    let updated = apply_sgd(&mut *model, &graph, &tape, rate);
                    match updated {
                        TensorResult::Ok(done) => {
                            model.updates = model.updates + 1u64;
                            return TensorResult::Ok(number);
                        },
                        TensorResult::Err(error) => { return TensorResult::<f64>::Err(error); },
                    }
                },
                TensorResult::Err(error) => { return TensorResult::<f64>::Err(error); },
            }
        },
        TensorResult::Err(error) => { return TensorResult::<f64>::Err(error); },
    }
}

fn apply_sgd(model: &mut Model, graph: &Graph, tape: &TrainingTape, rate: f64) -> TensorResult<()> {
    // Check all four disjoint parameter tensors before committing any change.
    let first = crate::graph::validate_sgd_update(&*model.weights1, &*graph, &*tape.first.weights, rate);
    match first { TensorResult::Ok(done) => {}, TensorResult::Err(error) => { return TensorResult::<()>::Err(error); } }
    let first_bias = crate::graph::validate_sgd_update(&*model.bias1, &*graph, &*tape.first.bias, rate);
    match first_bias { TensorResult::Ok(done) => {}, TensorResult::Err(error) => { return TensorResult::<()>::Err(error); } }
    let second = crate::graph::validate_sgd_update(&*model.weights2, &*graph, &*tape.second.weights, rate);
    match second { TensorResult::Ok(done) => {}, TensorResult::Err(error) => { return TensorResult::<()>::Err(error); } }
    let second_bias = crate::graph::validate_sgd_update(&*model.bias2, &*graph, &*tape.second.bias, rate);
    match second_bias { TensorResult::Ok(done) => {}, TensorResult::Err(error) => { return TensorResult::<()>::Err(error); } }

    let updated1 = crate::graph::sgd_update(&mut *model.weights1, &*graph, &*tape.first.weights, rate);
    match updated1 { TensorResult::Ok(done) => {}, TensorResult::Err(error) => { return TensorResult::<()>::Err(error); } }
    let updated_bias1 = crate::graph::sgd_update(&mut *model.bias1, &*graph, &*tape.first.bias, rate);
    match updated_bias1 { TensorResult::Ok(done) => {}, TensorResult::Err(error) => { return TensorResult::<()>::Err(error); } }
    let updated2 = crate::graph::sgd_update(&mut *model.weights2, &*graph, &*tape.second.weights, rate);
    match updated2 { TensorResult::Ok(done) => {}, TensorResult::Err(error) => { return TensorResult::<()>::Err(error); } }
    return crate::graph::sgd_update(&mut *model.bias2, &*graph, &*tape.second.bias, rate);
}

fn layer_output(graph: &mut Graph, features: &Variable, weights: &Variable, bias: &Variable, rectify: bool) -> TensorResult<Variable> {
    if rectify { return crate::graph::linear_relu(&mut *graph, &*features, &*weights, &*bias); }
    return crate::graph::linear(&mut *graph, &*features, &*weights, &*bias);
}

fn record_layer(graph: &mut Graph, features: &Variable, weights: &Tensor, bias: &Tensor, rectify: bool) -> TensorResult<Layer> {
    let matrix = crate::graph::input(&mut *graph, &*weights);
    match matrix {
        TensorResult::Err(error) => { return TensorResult::<Layer>::Err(error); },
        TensorResult::Ok(w) => {
            let offsets = crate::graph::input(&mut *graph, &*bias);
            match offsets {
                TensorResult::Err(error) => { return TensorResult::<Layer>::Err(error); },
                TensorResult::Ok(b) => {
                    let projected = layer_output(&mut *graph, &*features, &w, &b, rectify);
                    match projected {
                        TensorResult::Err(error) => { return TensorResult::<Layer>::Err(error); },
                        TensorResult::Ok(output) => { return TensorResult::Ok(Layer { weights: w, bias: b, output: output }); },
                    }
                },
            }
        },
    }
}

fn record_loss(graph: &mut Graph, first: Layer, second: Layer, expected: &Tensor) -> TensorResult<TrainingTape> {
    let targets = crate::graph::input(&mut *graph, &*expected);
    match targets {
        TensorResult::Err(error) => { return TensorResult::<TrainingTape>::Err(error); },
        TensorResult::Ok(target) => {
            let measured = crate::graph::mse(&mut *graph, &second.output, &target);
            match measured {
                TensorResult::Err(error) => { return TensorResult::<TrainingTape>::Err(error); },
                TensorResult::Ok(objective) => { return TensorResult::Ok(TrainingTape { first: first, second: second, loss: objective }); },
            }
        },
    }
}

fn training_tape(graph: &mut Graph, model: &Model, input: &Tensor, expected: &Tensor) -> TensorResult<TrainingTape> {
    let features = crate::graph::input(&mut *graph, &*input);
    match features {
        TensorResult::Err(error) => { return TensorResult::<TrainingTape>::Err(error); },
        TensorResult::Ok(x) => {
            let hidden = record_layer(&mut *graph, &x, &*model.weights1, &*model.bias1, true);
            match hidden {
                TensorResult::Err(error) => { return TensorResult::<TrainingTape>::Err(error); },
                TensorResult::Ok(first) => {
                    let prediction = record_layer(&mut *graph, &first.output, &*model.weights2, &*model.bias2, false);
                    match prediction {
                        TensorResult::Err(error) => { return TensorResult::<TrainingTape>::Err(error); },
                        TensorResult::Ok(second) => { return record_loss(&mut *graph, first, second, &*expected); },
                    }
                },
            }
        },
    }
}
