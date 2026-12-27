use crate::tensor::Tensor;
use crate::tensor::Error;
use crate::tensor::TensorResult;
use crate::tensor::graph::Graph;
use crate::tensor::graph::Variable;
use crate::tensor::graph::input;
use crate::tensor::graph::matmul;
use crate::tensor::graph::slice_rows;

pub fn initial() -> TensorResult<Tensor> {
    let weights = [0.50, 0.24, 0.035, 0.015, 0.35, 0.09, 0.05, 0.55, 0.9, 0.04, 0.03, 0.8];
    return crate::tensor::from_slice(6, 2, &weights);
}

// One row per sequence. The second feature supplies a constant bias.
fn observations(graph: &mut Graph, time: i32, series: &[f64]) -> TensorResult<Variable> {
    if series.len() == 4 {
        let features = [series[time], 1.0];
        let single = crate::tensor::from_slice(1, 2, &features);
        match single {
            TensorResult::Ok(data) => { return input(&mut *graph, &data); },
            TensorResult::Err(error) => { return TensorResult::<Variable>::Err(error); },
        }
    }
    let mut rows = [0.0, 1.0, 0.0, 1.0, 0.0, 1.0, 0.0, 1.0,
                    0.0, 1.0, 0.0, 1.0, 0.0, 1.0, 0.0, 1.0,
                    0.0, 1.0, 0.0, 1.0, 0.0, 1.0, 0.0, 1.0,
                    0.0, 1.0, 0.0, 1.0, 0.0, 1.0, 0.0, 1.0];
    for row in 0..16 {
        let bit = (row >> time) & 1;
        rows[row * 2] = bit.to_f64();
    }
    let made = crate::tensor::from_slice(16, 2, &rows);
    match made {
        TensorResult::Ok(data) => { return input(&mut *graph, &data); },
        TensorResult::Err(error) => { return TensorResult::<Variable>::Err(error); },
    }
}

fn targets(graph: &mut Graph) -> TensorResult<Variable> {
    let made = crate::tensor::filled(16, 2, 0.0);
    match made {
        TensorResult::Ok(value) => {
            let mut data = value;
            for row in 0..16 {
                let mut fast = 0.0;
                let mut slow = 0.0;
                for time in 0..4 {
                    let bit = (row >> time) & 1;
                    fast = 0.25 * fast + 0.75 * bit.to_f64();
                    slow = 0.75 * slow + 0.25 * bit.to_f64();
                }
                let first = crate::tensor::set(&mut data, row, 0, fast);
                match first { TensorResult::Ok(done) => {}, TensorResult::Err(error) => { return TensorResult::<Variable>::Err(error); } }
                let second = crate::tensor::set(&mut data, row, 1, slow);
                match second { TensorResult::Ok(done) => {}, TensorResult::Err(error) => { return TensorResult::<Variable>::Err(error); } }
            }
            return input(&mut *graph, &data);
        },
        TensorResult::Err(error) => { return TensorResult::<Variable>::Err(error); },
    }
}

fn cell(graph: &mut Graph, x: &Variable, previous: &Variable, encoder: &Variable, recurrent: &Variable) -> TensorResult<Variable> {
    let encoded = matmul(&mut *graph, &*x, &*encoder);
    match encoded {
        TensorResult::Err(error) => { return TensorResult::<Variable>::Err(error); },
        TensorResult::Ok(features) => {
            let transition = matmul(&mut *graph, &*previous, &*recurrent);
            match transition {
                TensorResult::Err(error) => { return TensorResult::<Variable>::Err(error); },
                TensorResult::Ok(memory) => {
                    let combined = crate::tensor::graph::add(&mut *graph, &features, &memory);
                    match combined {
                        TensorResult::Err(error) => { return TensorResult::<Variable>::Err(error); },
                        TensorResult::Ok(sum) => { return crate::tensor::graph::relu(&mut *graph, &sum); },
                    }
                },
            }
        },
    }
}

fn unroll(graph: &mut Graph, encoder: &Variable, recurrent: &Variable, decoder: &Variable, start: Variable, series: &[f64]) -> TensorResult<Variable> {
    let mut state = start;
    for time in 0..4 {
        let sample = observations(&mut *graph, time, &*series);
        match sample {
            TensorResult::Err(error) => { return TensorResult::<Variable>::Err(error); },
            TensorResult::Ok(x) => {
                let advanced = cell(&mut *graph, &x, &state, &*encoder, &*recurrent);
                match advanced {
                    TensorResult::Err(error) => { return TensorResult::<Variable>::Err(error); },
                    TensorResult::Ok(next) => { state = next; },
                }
            },
        }
    }
    return matmul(&mut *graph, &state, &*decoder);
}

fn zero_state(graph: &mut Graph, rows: i32) -> TensorResult<Variable> {
    let made = crate::tensor::filled(rows, 2, 0.0);
    match made {
        TensorResult::Ok(zeros) => { return input(&mut *graph, &zeros); },
        TensorResult::Err(error) => { return TensorResult::<Variable>::Err(error); },
    }
}

// All four time steps share the same two parameter slices.
fn predict(graph: &mut Graph, weights: &Variable, series: &[f64]) -> TensorResult<Variable> {
    let mut rows = 16;
    if series.len() == 4 { rows = 1; }
    let first = slice_rows(&mut *graph, &*weights, 0, 2);
    match first {
        TensorResult::Err(error) => { return TensorResult::<Variable>::Err(error); },
        TensorResult::Ok(encoder) => {
            let middle = slice_rows(&mut *graph, &*weights, 2, 4);
            match middle {
                TensorResult::Err(error) => { return TensorResult::<Variable>::Err(error); },
                TensorResult::Ok(recurrent) => {
                    let last = slice_rows(&mut *graph, &*weights, 4, 6);
                    match last {
                        TensorResult::Err(error) => { return TensorResult::<Variable>::Err(error); },
                        TensorResult::Ok(decoder) => {
                            let initial_state = zero_state(&mut *graph, rows);
                            match initial_state {
                                TensorResult::Err(error) => { return TensorResult::<Variable>::Err(error); },
                                TensorResult::Ok(start) => { return unroll(&mut *graph, &encoder, &recurrent, &decoder, start, &*series); },
                            }
                        },
                    }
                },
            }
        },
    }
}

fn objective(graph: &mut Graph, parameters: &Variable) -> TensorResult<Variable> {
    let batch: [f64; 0] = [];
    let calculated = predict(&mut *graph, &*parameters, &batch);
    match calculated {
        TensorResult::Err(error) => { return TensorResult::<Variable>::Err(error); },
        TensorResult::Ok(prediction) => {
            let expected = targets(&mut *graph);
            match expected {
                TensorResult::Err(error) => { return TensorResult::<Variable>::Err(error); },
                TensorResult::Ok(labels) => { return crate::tensor::graph::mse(&mut *graph, &prediction, &labels); },
            }
        },
    }
}

fn step_graph(update: bool) -> Graph {
    if update { return crate::tensor::graph::create(); }
    return crate::tensor::graph::no_grad();
}

fn step(weights: &mut Tensor, update: bool) -> TensorResult<f64> {
    let mut graph = step_graph(update);
    let made = input(&mut graph, &*weights);
    match made {
        TensorResult::Err(error) => { return TensorResult::<f64>::Err(error); },
        TensorResult::Ok(parameters) => {
            let measured = objective(&mut graph, &parameters);
            match measured {
                TensorResult::Err(error) => { return TensorResult::<f64>::Err(error); },
                TensorResult::Ok(loss) => {
                    if update {
                        let gradients = crate::tensor::graph::backward(&mut graph, &loss);
                        match gradients { TensorResult::Ok(done) => {}, TensorResult::Err(error) => { return TensorResult::<f64>::Err(error); } }
                        let applied = crate::tensor::graph::sgd_update(&mut *weights, &graph, &parameters, 0.2);
                        match applied { TensorResult::Ok(done) => {}, TensorResult::Err(error) => { return TensorResult::<f64>::Err(error); } }
                    }
                    return crate::tensor::graph::value_at(&graph, &loss, 0, 0);
                },
            }
        },
    }
}

pub fn train(weights: &mut Tensor, steps: i32) -> TensorResult<f64> {
    for index in 0..steps {
        let updated = step(&mut *weights, true);
        match updated { TensorResult::Ok(number) => {}, TensorResult::Err(error) => { return TensorResult::<f64>::Err(error); } }
    }
    return step(&mut *weights, false);
}

pub fn estimate(weights: &Tensor, series: &[f64]) -> TensorResult<Tensor> {
    if series.len() != 4 { return TensorResult::<Tensor>::Err(Error::ShapeMismatch); }
    let mut graph = crate::tensor::graph::no_grad();
    let loaded = input(&mut graph, &*weights);
    match loaded {
        TensorResult::Err(error) => { return TensorResult::<Tensor>::Err(error); },
        TensorResult::Ok(parameters) => {
            let calculated = predict(&mut graph, &parameters, &*series);
            match calculated {
                TensorResult::Err(error) => { return TensorResult::<Tensor>::Err(error); },
                TensorResult::Ok(variable) => { return crate::tensor::graph::values(&graph, &variable); },
            }
        },
    }
}
