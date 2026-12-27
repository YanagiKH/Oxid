use crate::tensor::view::Layout;
use crate::tensor::TensorResult;
use crate::tensor::Tensor;
use crate::tensor::Error;
use crate::tensor::graph::Graph;
use crate::tensor::graph::Variable;
use crate::tensor::graph::backward_with;
use crate::tensor::graph::detach;

fn expected_error(error: Error, memory_limit: bool) -> bool {
    match error {
        Error::MemoryLimit => { return memory_limit; },
        Error::NegativeShape => { return false; }, Error::SizeOverflow => { return false; },
        Error::ShapeMismatch => { return !memory_limit; }, Error::Bounds => { return false; },
        Error::AllocationFailed => { return false; }, Error::InvalidStorage => { return false; },
        Error::EmptyReduction => { return false; }, Error::InvalidNode => { return false; },
        Error::GraphCapacity => { return false; }, Error::NonFinite => { return false; },
        Error::InvalidRate => { return false; }, Error::InvalidOptimizer => { return false; }, Error::StepOverflow => { return false; },
        Error::InvalidCheckpoint => { return false; }, Error::IoError(code) => { return false; },
        Error::WriteZero => { return false; }
    }
}

fn same_values(tensor: &Tensor, expected: &[f64]) -> bool {
    let columns = crate::tensor::column_count(&*tensor);
    if crate::tensor::row_count(&*tensor) * columns != expected.len() { return false; }
    for index in 0..expected.len() {
        let read = crate::tensor::get(&*tensor, index / columns, index % columns);
        match read { TensorResult::Ok(number) => { if number != expected[index] { return false; } }, TensorResult::Err(error) => { return false; } }
    }
    return true;
}

fn matrix_product(left: &Tensor) -> i32 {
    let numbers = [7.0, 8.0, 9.0, 10.0, 11.0, 12.0];
    let right = crate::tensor::from_slice(3, 2, &numbers);
    match right {
        TensorResult::Ok(rhs) => {
            let product = crate::tensor::matmul(&*left, &rhs);
            match product { TensorResult::Ok(tensor) => { let expected = [58.0, 64.0, 139.0, 154.0]; if !same_values(&tensor, &expected) { return 3; } return 0; }, TensorResult::Err(error) => { return 2; } }
        },
        TensorResult::Err(error) => { return 1; }
    }
}

fn matrices() -> i32 {
    let numbers = [1.0, 2.0, 3.0, 4.0, 5.0, 6.0];
    let left = crate::tensor::from_slice(2, 3, &numbers);
    match left { TensorResult::Ok(tensor) => { return matrix_product(&tensor); }, TensorResult::Err(error) => { return 4; } }
}

fn rejected_shape(result: TensorResult<()>) -> bool {
    match result { TensorResult::Ok(done) => { return false; }, TensorResult::Err(error) => { return true; } }
}

fn empty_shapes() -> bool {
    let mut matrix = crate::tensor::empty();
    let reshaped = crate::tensor::reshape(&mut matrix, 2147483647, 0);
    match reshaped { TensorResult::Ok(done) => {}, TensorResult::Err(error) => { return false; } }
    let transposed = crate::tensor::transpose(&matrix);
    match transposed {
        TensorResult::Ok(result) => { return crate::tensor::row_count(&result) == 0 && crate::tensor::column_count(&result) == 2147483647; },
        TensorResult::Err(error) => { return false; },
    }
}

fn matrix_layout(tensor: Tensor, numbers: &[f64]) -> i32 {
    let mut matrix = tensor;
    let reshaped = crate::tensor::reshape(&mut matrix, 3, 2);
    match reshaped { TensorResult::Ok(done) => {}, TensorResult::Err(error) => { return 31; } }
    if crate::tensor::row_count(&matrix) != 3 || crate::tensor::column_count(&matrix) != 2 { return 32; }
    if !same_values(&matrix, &*numbers) { return 33; }
    if !rejected_shape(crate::tensor::reshape(&mut matrix, 2, 4)) { return 34; }
    if !rejected_shape(crate::tensor::reshape(&mut matrix, -1, 0)) { return 35; }
    if !rejected_shape(crate::tensor::reshape(&mut matrix, 2147483647, 2)) { return 36; }
    if crate::tensor::row_count(&matrix) != 3 || crate::tensor::column_count(&matrix) != 2 { return 37; }
    if !same_values(&matrix, &*numbers) { return 38; }
    let transposed = crate::tensor::transpose(&matrix);
    match transposed {
        TensorResult::Ok(result) => {
            let expected = [1.0, 3.0, 5.0, 2.0, 4.0, 6.0];
            if crate::tensor::row_count(&result) != 2 || crate::tensor::column_count(&result) != 3 { return 39; }
            if !same_values(&result, &expected) || !same_values(&matrix, &*numbers) { return 40; }
            if !empty_shapes() { return 41; }
            return 0;
        },
        TensorResult::Err(error) => { return 42; },
    }
}

fn matrix_layouts() -> i32 {
    let numbers = [1.0, 2.0, 3.0, 4.0, 5.0, 6.0];
    let made = crate::tensor::from_slice(2, 3, &numbers);
    match made { TensorResult::Ok(tensor) => { return matrix_layout(tensor, &numbers); }, TensorResult::Err(error) => { return 43; } }
}

fn repeats(matrix: &Tensor, rows: i32, columns: i32, expected: &[f64]) -> bool {
    let expanded = crate::tensor::broadcast_to(&*matrix, rows, columns);
    match expanded {
        TensorResult::Ok(result) => {
            return crate::tensor::row_count(&result) == rows && crate::tensor::column_count(&result) == columns && same_values(&result, &*expected);
        },
        TensorResult::Err(error) => { return false; },
    }
}

fn repeated_axes(row: &Tensor) -> i32 {
    let expected_row = [1.0, 2.0, 3.0, 1.0, 2.0, 3.0];
    if !repeats(&*row, 2, 3, &expected_row) { return 44; }
    let invalid = crate::tensor::broadcast_to(&*row, 2, 2);
    match invalid {
        TensorResult::Ok(result) => { return 45; },
        TensorResult::Err(error) => { if !expected_error(error, false) { return 46; } },
    }
    let column = crate::tensor::transpose(&*row);
    match column {
        TensorResult::Ok(result) => {
            let expected_column = [1.0, 1.0, 2.0, 2.0, 3.0, 3.0];
            if !repeats(&result, 3, 2, &expected_column) { return 47; }
            return 0;
        },
        TensorResult::Err(error) => { return 48; },
    }
}

fn broadcasts() -> i32 {
    let numbers = [1.0, 2.0, 3.0];
    let row = crate::tensor::from_slice(1, 3, &numbers);
    match row {
        TensorResult::Ok(value) => { let status = repeated_axes(&value); if status != 0 { return status; } },
        TensorResult::Err(error) => { return 49; },
    }
    let scalar = crate::tensor::filled(1, 1, 7.0);
    match scalar {
        TensorResult::Ok(value) => { let expected = [7.0, 7.0, 7.0, 7.0]; if !repeats(&value, 2, 2, &expected) { return 50; } return 0; },
        TensorResult::Err(error) => { return 51; },
    }
}

fn axis_values(matrix: &Tensor, axis: i32, rows: i32, columns: i32, expected: &[f64]) -> bool {
    let reduced = crate::tensor::sum_axis(&*matrix, axis);
    match reduced {
        TensorResult::Ok(value) => {
            return crate::tensor::row_count(&value) == rows && crate::tensor::column_count(&value) == columns && same_values(&value, &*expected);
        },
        TensorResult::Err(error) => { return false; },
    }
}

fn axis_gradient(graph: &mut Graph, input: &Variable, axis: i32, seed: &Tensor, values: &[f64], gradient: &[f64]) -> bool {
    let reduced = crate::tensor::graph::sum_axis(&mut *graph, &*input, axis);
    match reduced {
        TensorResult::Ok(root) => {
            let output = crate::tensor::graph::values(&*graph, &root);
            match output { TensorResult::Ok(value) => { if !same_values(&value, &*values) { return false; } }, TensorResult::Err(error) => { return false; } }
            let result = backward_with(&mut *graph, &root, &*seed);
            match result { TensorResult::Ok(done) => {}, TensorResult::Err(error) => { return false; } }
            let observed = crate::tensor::graph::gradient(&*graph, &*input);
            match observed { TensorResult::Ok(value) => { return same_values(&value, &*gradient); }, TensorResult::Err(error) => { return false; } }
        },
        TensorResult::Err(error) => { return false; },
    }
}

fn axis_gradients(matrix: &Tensor, first_seed: &Tensor, second_seed: &Tensor) -> bool {
    let mut graph = crate::tensor::graph::create();
    let made = crate::tensor::graph::input(&mut graph, &*matrix);
    match made {
        TensorResult::Ok(input) => {
            let count = crate::tensor::graph::count(&graph);
            let invalid = crate::tensor::graph::sum_axis(&mut graph, &input, 2);
            match invalid { TensorResult::Ok(node) => { return false; }, TensorResult::Err(error) => {} }
            if crate::tensor::graph::count(&graph) != count { return false; }
            let first = [5.0, 7.0, 9.0]; let first_gradient = [2.0, -3.0, 4.0, 2.0, -3.0, 4.0];
            let second = [6.0, 15.0]; let second_gradient = [1.0, 1.0, 1.0, -2.0, -2.0, -2.0];
            if !axis_values(&*matrix, 0, 1, 3, &first) || !axis_values(&*matrix, 1, 2, 1, &second) { return false; }
            if !axis_gradient(&mut graph, &input, 0, &*first_seed, &first, &first_gradient) { return false; }
            return axis_gradient(&mut graph, &input, 1, &*second_seed, &second, &second_gradient);
        },
        TensorResult::Err(error) => { return false; },
    }
}

fn axis_cases(matrix: &Tensor) -> i32 {
    let first = [2.0, -3.0, 4.0]; let second = [1.0, -2.0];
    let made = crate::tensor::from_slice(1, 3, &first);
    match made {
        TensorResult::Ok(first_seed) => {
            let other = crate::tensor::from_slice(2, 1, &second);
            match other { TensorResult::Ok(second_seed) => { if axis_gradients(&*matrix, &first_seed, &second_seed) { return 0; } return 52; }, TensorResult::Err(error) => { return 53; } }
        },
        TensorResult::Err(error) => { return 54; },
    }
}

fn axis_sums() -> i32 {
    let empty = crate::tensor::filled(0, 3, 0.0);
    match empty {
        TensorResult::Ok(matrix) => { let zeros = [0.0, 0.0, 0.0]; if !axis_values(&matrix, 0, 1, 3, &zeros) { return 56; } },
        TensorResult::Err(error) => { return 57; },
    }
    let numbers = [1.0, 2.0, 3.0, 4.0, 5.0, 6.0];
    let made = crate::tensor::from_slice(2, 3, &numbers);
    match made { TensorResult::Ok(matrix) => { return axis_cases(&matrix); }, TensorResult::Err(error) => { return 55; } }
}

fn repeat_backward(tape: &mut crate::tensor::graph::Graph, variable: &crate::tensor::graph::Variable, root: &crate::tensor::graph::Variable) -> i32 {
    for iteration in 0..2 {
        let result = crate::tensor::graph::backward(&mut *tape, &*root);
        match result { TensorResult::Ok(done) => {}, TensorResult::Err(error) => { return 5; } }
        let read = crate::tensor::graph::gradient(&*tape, &*variable);
        match read { TensorResult::Ok(tensor) => { let expected = [1.5, -2.0]; if !same_values(&tensor, &expected) { return 6; } }, TensorResult::Err(error) => { return 7; } }
    }
    return 0;
}

fn square_graph(tensor: &Tensor) -> i32 {
    let mut tape = crate::tensor::graph::create();
    let input = crate::tensor::graph::input(&mut tape, &*tensor);
    match input {
        TensorResult::Ok(variable) => {
            let product = crate::tensor::graph::multiply(&mut tape, &variable, &variable);
            match product {
                TensorResult::Ok(squared) => {
                    let reduced = crate::tensor::graph::mean(&mut tape, &squared);
                    match reduced { TensorResult::Ok(root) => { return repeat_backward(&mut tape, &variable, &root); }, TensorResult::Err(error) => { return 8; } }
                },
                TensorResult::Err(error) => { return 9; }
            }
        },
        TensorResult::Err(error) => { return 10; }
    }
}

fn gradients() -> i32 {
    let numbers = [1.5, -2.0];
    let made = crate::tensor::from_slice(1, 2, &numbers);
    match made { TensorResult::Ok(tensor) => { return square_graph(&tensor); }, TensorResult::Err(error) => { return 11; } }
}

fn matches_gradient(tape: &Graph, variable: &Variable, expected: &[f64]) -> bool {
    let gradient = crate::tensor::graph::gradient(&*tape, &*variable);
    match gradient {
        TensorResult::Ok(values) => { return same_values(&values, &*expected); },
        TensorResult::Err(error) => { return false; },
    }
}

fn reject_wrong_seed(tape: &mut Graph, root: &Variable) -> bool {
    let made = crate::tensor::filled(2, 1, 1.0);
    match made {
        TensorResult::Ok(seed) => {
            let rejected = backward_with(&mut *tape, &*root, &seed);
            match rejected {
                TensorResult::Ok(done) => { return false; },
                TensorResult::Err(error) => { return expected_error(error, false); },
            }
        },
        TensorResult::Err(error) => { return false; },
    }
}

fn seeded_product(tape: &mut Graph, source: &Variable, other: &Variable, seed: &Tensor, expected: &[f64]) -> i32 {
    let product = crate::tensor::graph::multiply(&mut *tape, &*source, &*other);
    match product {
        TensorResult::Ok(root) => {
            let output = crate::tensor::graph::values(&*tape, &root);
            match output {
                TensorResult::Ok(values) => {
                    let squares = [2.25, 4.0];
                    if !same_values(&values, &squares) { return 22; }
                },
                TensorResult::Err(error) => { return 23; },
            }
            let result = backward_with(&mut *tape, &root, &*seed);
            match result {
                TensorResult::Ok(done) => {},
                TensorResult::Err(error) => { return 24; },
            }
            let weights = [2.0, -3.0];
            if !matches_gradient(&*tape, &root, &weights) { return 25; }
            if !matches_gradient(&*tape, &*source, &*expected) { return 26; }
            if !reject_wrong_seed(&mut *tape, &root) { return 27; }
            if !matches_gradient(&*tape, &*source, &*expected) { return 28; }
            return 0;
        },
        TensorResult::Err(error) => { return 21; },
    }
}

fn compare_detached(tape: &mut Graph, source: &Variable, seed: &Tensor) -> i32 {
    let doubled = [6.0, 12.0];
    let first = seeded_product(&mut *tape, &*source, &*source, &*seed, &doubled);
    if first != 0 { return first; }
    let copied = detach(&mut *tape, &*source);
    match copied {
        TensorResult::Ok(leaf) => {
            let expected = [3.0, 6.0];
            let second = seeded_product(&mut *tape, &*source, &leaf, &*seed, &expected);
            if second != 0 { return second + 10; }
            if !matches_gradient(&*tape, &leaf, &expected) { return 39; }
            return 0;
        },
        TensorResult::Err(error) => { return 29; },
    }
}

fn seeded_gradients(tensor: &Tensor) -> i32 {
    let weights = [2.0, -3.0];
    let seed = crate::tensor::from_slice(1, 2, &weights);
    match seed {
        TensorResult::Ok(weights_tensor) => {
            let mut tape = crate::tensor::graph::create();
            let input = crate::tensor::graph::input(&mut tape, &*tensor);
            match input {
                TensorResult::Ok(variable) => { return compare_detached(&mut tape, &variable, &weights_tensor); },
                TensorResult::Err(error) => { return 40; },
            }
        },
        TensorResult::Err(error) => { return 41; },
    }
}

fn vector_seed() -> i32 {
    let numbers = [1.5, -2.0];
    let made = crate::tensor::from_slice(1, 2, &numbers);
    match made {
        TensorResult::Ok(tensor) => { return seeded_gradients(&tensor); },
        TensorResult::Err(error) => { return 42; },
    }
}

fn failed_graph_input(tape: &mut crate::tensor::graph::Graph) -> i32 {
    let made = crate::tensor::filled(1100000, 1, 0.0);
    match made {
        TensorResult::Ok(tensor) => {
            let added = crate::tensor::graph::input(&mut *tape, &tensor);
            match added { TensorResult::Ok(variable) => { return 12; }, TensorResult::Err(error) => { if !expected_error(error, true) { return 13; } } }
            return 0;
        },
        TensorResult::Err(error) => { return 14; }
    }
}

fn allocation_rollback() -> i32 {
    let mut tape = crate::tensor::graph::create();
    let status = failed_graph_input(&mut tape);
    if status != 0 { return status; }
    if crate::tensor::graph::count(&tape) != 0 { return 15; }
    let made = crate::tensor::filled(1, 1, 42.0);
    match made {
        TensorResult::Ok(tensor) => {
            let added = crate::tensor::graph::input(&mut tape, &tensor);
            match added {
                TensorResult::Ok(variable) => {
                    if crate::tensor::graph::count(&tape) != 1 { return 16; }
                    let read = crate::tensor::graph::value_at(&tape, &variable, 0, 0);
                    match read { TensorResult::Ok(number) => { if number != 42.0 { return 17; } return 0; }, TensorResult::Err(error) => { return 18; } }
                },
                TensorResult::Err(error) => { return 19; }
            }
        },
        TensorResult::Err(error) => { return 20; }
    }
}

fn invalid_node(error: Error) -> bool {
    match error {
        Error::InvalidNode => { return true; },
        Error::MemoryLimit => { return false; }, Error::NegativeShape => { return false; },
        Error::SizeOverflow => { return false; }, Error::ShapeMismatch => { return false; },
        Error::Bounds => { return false; }, Error::AllocationFailed => { return false; },
        Error::InvalidStorage => { return false; }, Error::EmptyReduction => { return false; },
        Error::GraphCapacity => { return false; }, Error::NonFinite => { return false; },
        Error::InvalidRate => { return false; }, Error::InvalidOptimizer => { return false; },
        Error::StepOverflow => { return false; }, Error::InvalidCheckpoint => { return false; },
        Error::IoError(code) => { return false; }, Error::WriteZero => { return false; }
    }
}

fn rejects_foreign(graph: &mut Graph, own: &Variable, foreign: &Variable, sample: &Tensor) -> bool {
    let read = crate::tensor::graph::value_at(&*graph, &*foreign, 0, 0);
    match read {
        TensorResult::Ok(number) => { return false; },
        TensorResult::Err(error) => { if !invalid_node(error) { return false; } }
    }
    let joined = crate::tensor::graph::add(&mut *graph, &*own, &*foreign);
    match joined {
        TensorResult::Ok(node) => { return false; },
        TensorResult::Err(error) => { if !invalid_node(error) { return false; } }
    }
    let projected = crate::tensor::graph::linear(&mut *graph, &*own, &*own, &*foreign);
    match projected {
        TensorResult::Ok(node) => { return false; },
        TensorResult::Err(error) => { if !invalid_node(error) { return false; } }
    }
    let update = crate::tensor::graph::validate_sgd_update(&*sample, &*graph, &*foreign, 0.1);
    match update {
        TensorResult::Ok(done) => { return false; },
        TensorResult::Err(error) => { return invalid_node(error); }
    }
}

fn dropped_graph_handle(sample: &Tensor) -> TensorResult<Variable> {
    let mut retired = crate::tensor::graph::create();
    return crate::tensor::graph::input(&mut retired, &*sample);
}

fn owns_handles(graph: &mut Graph, own: &Variable, sample: &Tensor) -> i32 {
    let mut other = crate::tensor::graph::create();
    let added = crate::tensor::graph::input(&mut other, &*sample);
    match added {
        TensorResult::Ok(foreign) => {
            if !rejects_foreign(&mut *graph, &*own, &foreign, &*sample) { return 131; }
            if !rejects_foreign(&mut other, &foreign, &*own, &*sample) { return 132; }
        },
        TensorResult::Err(error) => { return 133; }
    }
    let stale = dropped_graph_handle(&*sample);
    match stale {
        TensorResult::Ok(retired) => {
            let mut replacement = crate::tensor::graph::create();
            let found = crate::tensor::graph::input(&mut replacement, &*sample);
            match found {
                TensorResult::Ok(current) => {
                    if !rejects_foreign(&mut replacement, &current, &retired, &*sample) { return 134; }
                },
                TensorResult::Err(error) => { return 142; }
            }
        },
        TensorResult::Err(error) => { return 135; }
    }
    if crate::tensor::graph::count(&*graph) != 1 { return 136; }
    for ordinal in 0..40 {
        let next = crate::tensor::graph::input(&mut *graph, &*sample);
        match next { TensorResult::Ok(node) => {}, TensorResult::Err(error) => { return 137; } }
    }
    let value = crate::tensor::graph::value_at(&*graph, &*own, 0, 0);
    match value {
        TensorResult::Ok(number) => {
            if number == 42.0 && crate::tensor::graph::count(&*graph) == 41 { return 0; }
            return 138;
        },
        TensorResult::Err(error) => { return 139; }
    }
}

fn graph_handles() -> i32 {
    let tensor = crate::tensor::filled(1, 1, 42.0);
    match tensor {
        TensorResult::Ok(sample) => {
            let mut graph = crate::tensor::graph::create();
            let result = crate::tensor::graph::input(&mut graph, &sample);
            match result {
                TensorResult::Ok(own) => { return owns_handles(&mut graph, &own, &sample); },
                TensorResult::Err(error) => { return 140; }
            }
        },
        TensorResult::Err(error) => { return 141; }
    }
}

fn sliced_values(source: &Tensor) -> i32 {
    let selected = crate::tensor::slice_rows(&*source, 5, 7);
    match selected {
        TensorResult::Ok(tail) => {
            let expected = [11.0, 12.0, 13.0, 14.0];
            if crate::tensor::row_count(&tail) != 2 || !same_values(&tail, &expected) { return 143; }
            let concatenated = crate::tensor::concat_rows(&tail, &tail);
            match concatenated {
                TensorResult::Ok(joined) => {
                    let both = [11.0, 12.0, 13.0, 14.0, 11.0, 12.0, 13.0, 14.0];
                    if crate::tensor::row_count(&joined) != 4 || !same_values(&joined, &both) { return 144; }
                },
                TensorResult::Err(error) => { return 145; },
            }
        },
        TensorResult::Err(error) => { return 146; },
    }
    let skipped = crate::tensor::slice_rows(&*source, 3, 3);
    match skipped {
        TensorResult::Ok(none) => {
            if crate::tensor::row_count(&none) != 0 || crate::tensor::column_count(&none) != 2 { return 147; }
        },
        TensorResult::Err(error) => { return 148; },
    }
    let invalid = crate::tensor::slice_rows(&*source, 5, 8);
    match invalid { TensorResult::Ok(unexpected) => { return 149; }, TensorResult::Err(error) => {} }
    return 0;
}

fn empty_row_extents() -> i32 {
    let wide = crate::tensor::filled(0, 2147483647, 0.0);
    match wide {
        TensorResult::Ok(empty_tensor) => {
            let sliced = crate::tensor::slice_rows(&empty_tensor, 0, 0);
            match sliced {
                TensorResult::Ok(none) => {
                    if crate::tensor::row_count(&none) != 0 || crate::tensor::column_count(&none) != 2147483647 { return 150; }
                },
                TensorResult::Err(error) => { return 151; },
            }
        },
        TensorResult::Err(error) => { return 152; },
    }
    let tall = crate::tensor::filled(2147483647, 0, 0.0);
    match tall {
        TensorResult::Ok(no_columns) => {
            let too_tall = crate::tensor::concat_rows(&no_columns, &no_columns);
            match too_tall { TensorResult::Ok(unexpected) => { return 153; }, TensorResult::Err(error) => { return 0; } }
        },
        TensorResult::Err(error) => { return 154; },
    }
}

fn sliced_gradient(graph: &mut Graph, source: &Variable, target: &Variable) -> i32 {
    let upstream = [1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0];
    let seed = crate::tensor::from_slice(4, 2, &upstream);
    match seed {
        TensorResult::Ok(weights) => {
            let propagated = backward_with(&mut *graph, &*target, &weights);
            match propagated { TensorResult::Ok(done) => {}, TensorResult::Err(error) => { return 155; } }
        },
        TensorResult::Err(error) => { return 156; },
    }
    let derived = crate::tensor::graph::gradient(&*graph, &*source);
    match derived {
        TensorResult::Ok(gradient) => {
            let expected = [0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 6.0, 8.0, 10.0, 12.0];
            if same_values(&gradient, &expected) { return 0; }
            return 157;
        },
        TensorResult::Err(error) => { return 158; },
    }
}

fn sliced_graph(graph: &mut Graph, source: &Variable) -> i32 {
    let invalid = crate::tensor::graph::slice_rows(&mut *graph, &*source, 6, 5);
    match invalid { TensorResult::Ok(unexpected) => { return 159; }, TensorResult::Err(error) => {} }
    if crate::tensor::graph::count(&*graph) != 1 { return 160; }
    let picked = crate::tensor::graph::slice_rows(&mut *graph, &*source, 5, 7);
    match picked {
        TensorResult::Ok(tail) => {
            let joined = crate::tensor::graph::concat_rows(&mut *graph, &tail, &tail);
            match joined {
                TensorResult::Ok(target) => {
                    let values = crate::tensor::graph::values(&*graph, &target);
                    match values {
                        TensorResult::Ok(output) => {
                            let both = [11.0, 12.0, 13.0, 14.0, 11.0, 12.0, 13.0, 14.0];
                            if !same_values(&output, &both) { return 161; }
                        },
                        TensorResult::Err(error) => { return 162; },
                    }
                    return sliced_gradient(&mut *graph, &*source, &target);
                },
                TensorResult::Err(error) => { return 163; },
            }
        },
        TensorResult::Err(error) => { return 164; },
    }
}

fn row_slices() -> i32 {
    let rows = [1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0, 9.0, 10.0, 11.0, 12.0, 13.0, 14.0];
    let made = crate::tensor::from_slice(7, 2, &rows);
    match made {
        TensorResult::Ok(sample) => {
            let forward = sliced_values(&sample);
            if forward != 0 { return forward; }
            let border = empty_row_extents();
            if border != 0 { return border; }
            let mut graph = crate::tensor::graph::create();
            let added = crate::tensor::graph::input(&mut graph, &sample);
            match added {
                TensorResult::Ok(source) => { return sliced_graph(&mut graph, &source); },
                TensorResult::Err(error) => { return 165; },
            }
        },
        TensorResult::Err(error) => { return 166; },
    }
}

fn graph_value_bits(tensor: &Tensor, column: i32, expected: u64) -> bool {
    let result = crate::tensor::get(&*tensor, 0, column);
    match result {
        TensorResult::Ok(value) => { return value.to_bits() == expected; },
        TensorResult::Err(error) => { return false; },
    }
}

fn check_detached_bits(graph: &mut Graph, source: &Variable, zero: u64, nan: u64) -> i32 {
    let detached = detach(&mut *graph, &*source);
    match detached {
        TensorResult::Ok(copy) => {
            let extracted = crate::tensor::graph::values(&*graph, &copy);
            match extracted {
                TensorResult::Ok(output) => {
                    if !graph_value_bits(&output, 0, zero) || !graph_value_bits(&output, 1, nan) { return 167; }
                    return 0;
                },
                TensorResult::Err(error) => { return 168; },
            }
        },
        TensorResult::Err(error) => { return 169; },
    }
}

fn graph_payloads() -> i32 {
    let zero_bits = 9223372036854775808u64;
    let nan_bits = 9221120237041090626u64;
    let values = [f64::from_bits(zero_bits), f64::from_bits(nan_bits)];
    let sample = crate::tensor::from_slice(1, 2, &values);
    match sample {
        TensorResult::Ok(tensor) => {
            let mut graph = crate::tensor::graph::create();
            let input = crate::tensor::graph::input(&mut graph, &tensor);
            match input {
                TensorResult::Ok(source) => { return check_detached_bits(&mut graph, &source, zero_bits, nan_bits); },
                TensorResult::Err(error) => { return 170; },
            }
        },
        TensorResult::Err(error) => { return 171; },
    }
}

fn check_strided(result: TensorResult<Tensor>, expected: &[f64]) -> bool {
    match result {
        TensorResult::Ok(matrix) => { return same_values(&matrix, &*expected); },
        TensorResult::Err(error) => { return false; },
    }
}

fn rejected_stride(result: TensorResult<Tensor>) -> bool {
    match result {
        TensorResult::Ok(matrix) => { return false; },
        TensorResult::Err(error) => { return true; },
    }
}

fn strided_inputs() -> i32 {
    let source = [99.0, 1.0, 2.0, 3.0, 99.0, 4.0, 5.0, 6.0];
    let reversed = [6.0, 5.0, 4.0, 3.0, 2.0, 1.0];
    let backward = crate::tensor::from_strided_slice(2, 3, &source, 7, -4, -1);
    if !check_strided(backward, &reversed) { return 172; }
    let transposed = [4.0, 1.0, 5.0, 2.0, 6.0, 3.0];
    let rotated = crate::tensor::from_strided_slice(3, 2, &source, 5, 1, -4);
    if !check_strided(rotated, &transposed) { return 173; }
    let repeated = [2.0, 2.0, 2.0, 2.0];
    let same = crate::tensor::from_strided_slice(2, 2, &source, 2, 0, 0);
    if !check_strided(same, &repeated) { return 174; }
    // The two single-axis corners fit. Their combination does not.
    if !rejected_stride(crate::tensor::from_strided_slice(2, 2, &source, 1, 4, 3)) { return 175; }
    if !rejected_stride(crate::tensor::from_strided_slice(2, 2, &source, 6, -4, -3)) { return 176; }
    if !rejected_stride(crate::tensor::from_strided_slice(3, 1, &source, 1, 2147483647, 0)) { return 177; }
    if !rejected_stride(crate::tensor::from_strided_slice(1, 3, &source, 1, 0, -2147483647)) { return 178; }
    if !rejected_stride(crate::tensor::from_strided_slice(1, 1, &source, 8, 0, 0)) { return 179; }
    if !rejected_stride(crate::tensor::from_strided_slice(0, 1, &source, -1, 0, 0)) { return 180; }
    if !rejected_stride(crate::tensor::from_strided_slice(2147483647, 2, &source, 0, 0, 0)) { return 181; }
    let empty = crate::tensor::from_strided_slice(2147483647, 0, &source, 8, -1, 1);
    match empty {
        TensorResult::Ok(matrix) => {
            if crate::tensor::row_count(&matrix) != 2147483647 || crate::tensor::column_count(&matrix) != 0 { return 182; }
        },
        TensorResult::Err(error) => { return 183; },
    }
    let bits = 9223372036854775808u64;
    let filled = crate::tensor::filled(1, 2, f64::from_bits(bits));
    match filled {
        TensorResult::Ok(matrix) => {
            if !graph_value_bits(&matrix, 0, bits) || !graph_value_bits(&matrix, 1, bits) { return 184; }
        },
        TensorResult::Err(error) => { return 185; },
    }
    return 0;
}

fn shared_layer(tape: &mut Graph, source: &Variable) -> i32 {
    // Reuse x for all three inputs. At x = -1, x*x+x is exactly zero.
    let plain = crate::tensor::graph::linear(&mut *tape, &*source, &*source, &*source);
    match plain {
        TensorResult::Ok(output) => {
            let derived = crate::tensor::graph::backward(&mut *tape, &output);
            if rejected_shape(derived) { return 188; }
            let slope = [-1.0];
            if !matches_gradient(&*tape, &*source, &slope) { return 189; }
        },
        TensorResult::Err(error) => { return 190; },
    }
    let positive = crate::tensor::graph::linear_relu(&mut *tape, &*source, &*source, &*source);
    match positive {
        TensorResult::Ok(output) => {
            if crate::tensor::graph::count(&*tape) != 3 { return 191; }
            let derived = crate::tensor::graph::backward(&mut *tape, &output);
            if rejected_shape(derived) { return 192; }
            let slope = [0.0];
            if !matches_gradient(&*tape, &*source, &slope) { return 193; }
            let wrong = crate::tensor::graph::concat_rows(&mut *tape, &*source, &*source);
            match wrong {
                TensorResult::Ok(two_rows) => {
                    let invalid = crate::tensor::graph::linear(&mut *tape, &*source, &*source, &two_rows);
                    match invalid {
                        TensorResult::Ok(node) => { return 194; },
                        TensorResult::Err(error) => { if !expected_error(error, false) { return 195; } },
                    }
                    if crate::tensor::graph::count(&*tape) != 4 { return 196; }
                },
                TensorResult::Err(error) => { return 197; },
            }
        },
        TensorResult::Err(error) => { return 198; },
    }
    return 0;
}

fn dense_layers() -> i32 {
    let made = crate::tensor::filled(1, 1, -1.0);
    match made {
        TensorResult::Ok(value) => {
            let mut tape = crate::tensor::graph::create();
            let added = crate::tensor::graph::input(&mut tape, &value);
            match added {
                TensorResult::Ok(source) => { return shared_layer(&mut tape, &source); },
                TensorResult::Err(error) => { return 187; },
            }
        },
        TensorResult::Err(error) => { return 186; },
    }
}

fn value_is(result: TensorResult<f64>, expected: f64) -> bool {
    match result {
        TensorResult::Ok(value) => { return value.to_bits() == expected.to_bits(); },
        TensorResult::Err(error) => { return false; },
    }
}

fn axis_is(result: TensorResult<i32>, expected: i32) -> bool {
    match result {
        TensorResult::Ok(value) => { return value == expected; },
        TensorResult::Err(error) => { return false; },
    }
}

fn bad_layout(result: TensorResult<Layout>) -> bool {
    match result {
        TensorResult::Ok(value) => { return false; },
        TensorResult::Err(error) => { return true; },
    }
}

fn bad_coordinate(result: TensorResult<f64>) -> bool {
    match result {
        TensorResult::Ok(value) => { return false; },
        TensorResult::Err(error) => { return true; },
    }
}

fn expanded_view(source: &Tensor, layout: &Layout) -> i32 {
    let shape = [2, 3, 2, 2];
    let made = crate::tensor::view::broadcast(&*layout, &shape);
    match made {
        TensorResult::Err(error) => { return 214; },
        TensorResult::Ok(full) => {
            if crate::tensor::view::rank(&full) != 4 || crate::tensor::view::count(&full) != 24 { return 215; }
            if !axis_is(crate::tensor::view::stride(&full, 0), 0) { return 216; }
            if !axis_is(crate::tensor::view::stride(&full, 1), 0) { return 217; }
            if !value_is(crate::tensor::view::sum(&full, &*source), 102.0) { return 218; }
            let expected = [5.0, 2.0, 9.0, 1.0];
            for index in 0..24 {
                if !value_is(crate::tensor::view::read_flat(&full, &*source, index), expected[index % 4]) { return 219; }
            }
            if !bad_coordinate(crate::tensor::view::read_flat(&full, &*source, 24)) { return 220; }
            let other = crate::tensor::empty();
            if !bad_coordinate(crate::tensor::view::read_flat(&full, &other, 0)) { return 221; }
            let wrong = [3, 2, 3];
            if !bad_layout(crate::tensor::view::broadcast(&*layout, &wrong)) { return 222; }
            return 0;
        },
    }
}

fn transformed_view(input: Tensor, initial: Layout) -> i32 {
    let mut source = input;
    let mut layout = initial;
    let ok = crate::tensor::view::swap_axes(&mut layout, 1, 2);
    if rejected_shape(ok) { return 200; }
    if rejected_shape(crate::tensor::view::reverse(&mut layout, 1)) { return 201; }
    if rejected_shape(crate::tensor::view::narrow(&mut layout, 1, 1, 3)) { return 202; }
    if !axis_is(crate::tensor::view::extent(&layout, 1), 2) { return 203; }
    if !axis_is(crate::tensor::view::stride(&layout, 1), -1) { return 204; }
    let coordinates = [0, 1, 1];
    if !value_is(crate::tensor::view::read(&layout, &source, &coordinates), 4.0) { return 205; }
    let copied = crate::tensor::view::materialize(&layout, &source, 2, 2);
    match copied {
        TensorResult::Ok(matrix) => {
            if rejected_shape(crate::tensor::set(&mut source, 1, 0, 9.0)) { return 206; }
            if !value_is(crate::tensor::view::read(&layout, &source, &coordinates), 9.0) { return 207; }
            let old = [2.0, 5.0, 1.0, 4.0];
            if !same_values(&matrix, &old) { return 208; }
        },
        TensorResult::Err(error) => { return 209; },
    }
    if !rejected_shape(crate::tensor::view::narrow(&mut layout, 2, 0, 3)) { return 210; }
    if !rejected_shape(crate::tensor::view::swap_axes(&mut layout, -1, 1)) { return 211; }
    if !rejected_shape(crate::tensor::view::reverse(&mut layout, 3)) { return 212; }
    if rejected_shape(crate::tensor::view::reverse(&mut layout, 2)) { return 213; }
    return expanded_view(&source, &layout);
}

fn strided_views(source: &Tensor) -> i32 {
    let shape = [2, 2, 2];
    let steps = [-3, 0, 2];
    let made = crate::tensor::view::strided(&*source, &shape, &steps, 3);
    match made {
        TensorResult::Err(error) => { return 223; },
        TensorResult::Ok(layout) => {
            let expected = [4.0, 6.0, 4.0, 6.0, 1.0, 3.0, 1.0, 3.0];
            for index in 0..8 {
                if !value_is(crate::tensor::view::read_flat(&layout, &*source, index), expected[index]) { return 224; }
            }
            let outside = [0, 2, 0];
            if !bad_coordinate(crate::tensor::view::read(&layout, &*source, &outside)) { return 225; }
            if !bad_coordinate(crate::tensor::view::read(&layout, &*source, &outside[0..2])) { return 226; }
        },
    }
    if !bad_layout(crate::tensor::view::strided(&*source, &shape, &steps, 2)) { return 227; }
    if !bad_layout(crate::tensor::view::strided(&*source, &shape, &steps, 4)) { return 228; }
    if !bad_layout(crate::tensor::view::strided(&*source, &shape, &steps[0..2], 0)) { return 229; }
    if !bad_layout(crate::tensor::view::contiguous(&*source, &shape)) { return 230; }
    let huge = [2147483647, 2147483647, 0];
    if !bad_layout(crate::tensor::view::strided(&*source, &huge[0..2], &steps[0..2], 0)) { return 231; }
    let empty = crate::tensor::view::strided(&*source, &huge, &huge, 6);
    match empty {
        TensorResult::Err(error) => { return 232; },
        TensorResult::Ok(layout) => {
            if !value_is(crate::tensor::view::sum(&layout, &*source), 0.0) { return 233; }
            if !bad_coordinate(crate::tensor::view::read_flat(&layout, &*source, 0)) { return 234; }
        },
    }
    let scalar = crate::tensor::view::strided(&*source, &shape[0..0], &steps[0..0], 5);
    match scalar {
        TensorResult::Err(error) => { return 235; },
        TensorResult::Ok(layout) => {
            if crate::tensor::view::rank(&layout) != 0 || crate::tensor::view::count(&layout) != 1 { return 236; }
            if !value_is(crate::tensor::view::read(&layout, &*source, &shape[0..0]), 6.0) { return 237; }
        },
    }
    return 0;
}

fn view_product(source: &Tensor, matrix: &Layout, transpose: Layout) -> i32 {
    let mut left = transpose;
    if rejected_shape(crate::tensor::view::swap_axes(&mut left, 0, 1)) { return 240; }
    let product = crate::tensor::view::matmul(&left, &*source, &*matrix, &*source);
    match product {
        TensorResult::Err(error) => { return 241; },
        TensorResult::Ok(output) => {
            let expected = [17.0, 22.0, 27.0, 22.0, 29.0, 36.0, 27.0, 36.0, 45.0];
            if !same_values(&output, &expected) { return 242; }
        },
    }
    if rejected_shape(crate::tensor::view::reverse(&mut left, 1)) { return 243; }
    let reversed = crate::tensor::view::matmul(&left, &*source, &*matrix, &*source);
    match reversed {
        TensorResult::Err(error) => { return 244; },
        TensorResult::Ok(output) => {
            let expected = [8.0, 13.0, 18.0, 13.0, 20.0, 27.0, 18.0, 27.0, 36.0];
            if !same_values(&output, &expected) { return 245; }
        },
    }
    let invalid = crate::tensor::view::matmul(&left, &*source, &left, &*source);
    match invalid {
        TensorResult::Err(error) => { if !expected_error(error, false) { return 246; } },
        TensorResult::Ok(value) => { return 247; },
    }
    return 0;
}

fn view_products(source: &Tensor) -> i32 {
    let shape = [2, 3];
    let first = crate::tensor::view::contiguous(&*source, &shape);
    match first {
        TensorResult::Ok(matrix) => {
            let second = crate::tensor::view::contiguous(&*source, &shape);
            match second {
                TensorResult::Ok(other) => { return view_product(&*source, &matrix, other); },
                TensorResult::Err(error) => { return 248; },
            }
        },
        TensorResult::Err(error) => { return 249; },
    }
}

fn seeded_gather(tape: &mut Graph, input: &Variable, selected: &Variable, seed: &Tensor) -> bool {
    let output = crate::tensor::graph::values(&*tape, &*selected);
    match output {
        TensorResult::Err(error) => { return false; },
        TensorResult::Ok(matrix) => {
            let expected = [4.0, 6.0, 4.0, 6.0, 1.0, 3.0, 1.0, 3.0];
            if !same_values(&matrix, &expected) { return false; }
        },
    }
    let squared = crate::tensor::graph::multiply(&mut *tape, &*selected, &*selected);
    match squared {
        TensorResult::Err(error) => { return false; },
        TensorResult::Ok(root) => {
            for iteration in 0..2 {
                let done = backward_with(&mut *tape, &root, &*seed);
                if rejected_shape(done) { return false; }
                let expected = [24.0, 0.0, 84.0, 32.0, 0.0, 72.0];
                if !matches_gradient(&*tape, &*input, &expected) { return false; }
            }
        },
    }
    if rejected_shape(backward_with(&mut *tape, &*selected, &*seed)) { return false; }
    let direct = [12.0, 0.0, 14.0, 4.0, 0.0, 6.0];
    return matches_gradient(&*tape, &*input, &direct);
}

fn gather_once(tape: &mut Graph, input: &Variable, source: &Tensor, rows: i32) -> TensorResult<Variable> {
    let shape = [2, 2, 2];
    let steps = [-3, 0, 2];
    let mapped = crate::tensor::view::strided(&*source, &shape, &steps, 3);
    match mapped {
        TensorResult::Err(error) => { return TensorResult::<Variable>::Err(error); },
        TensorResult::Ok(layout) => {
            return crate::tensor::graph::gather(&mut *tape, &*input, layout, rows, 4);
        },
    }
}

fn gather_checks(tape: &mut Graph, input: &Variable, source: &Tensor) -> bool {
    let invalid = gather_once(&mut *tape, &*input, &*source, 3);
    match invalid {
        TensorResult::Ok(node) => { return false; },
        TensorResult::Err(error) => { if !expected_error(error, false) { return false; } },
    }
    let mut foreign = crate::tensor::graph::create();
    let rejected = gather_once(&mut foreign, &*input, &*source, 2);
    match rejected {
        TensorResult::Ok(node) => { return false; },
        TensorResult::Err(error) => {},
    }
    if crate::tensor::graph::count(&foreign) != 0 || crate::tensor::graph::count(&*tape) != 1 { return false; }
    // Grow the layout table and leave the earlier views disconnected.
    for iteration in 0..3 {
        let unused = gather_once(&mut *tape, &*input, &*source, 2);
        match unused {
            TensorResult::Ok(node) => {},
            TensorResult::Err(error) => { return false; },
        }
    }
    let selected = gather_once(&mut *tape, &*input, &*source, 2);
    match selected {
        TensorResult::Err(error) => { return false; },
        TensorResult::Ok(variable) => {
            let weights = [1.0, 2.0, 3.0, 4.0, 5.0, 6.0, 7.0, 8.0];
            let made = crate::tensor::from_slice(2, 4, &weights);
            match made {
                TensorResult::Err(error) => { return false; },
                TensorResult::Ok(seed) => { return seeded_gather(&mut *tape, &*input, &variable, &seed); },
            }
        },
    }
}

fn gather_gradient(source: &Tensor) -> bool {
    let mut tape = crate::tensor::graph::create();
    let added = crate::tensor::graph::input(&mut tape, &*source);
    match added {
        TensorResult::Err(error) => { return false; },
        TensorResult::Ok(variable) => { return gather_checks(&mut tape, &variable, &*source); },
    }
}

fn tensor_views() -> i32 {
    let numbers = [1.0, 2.0, 3.0, 4.0, 5.0, 6.0];
    let made = crate::tensor::from_slice(2, 3, &numbers);
    match made {
        TensorResult::Err(error) => { return 238; },
        TensorResult::Ok(source) => {
            if !gather_gradient(&source) { return 250; }
            let products = view_products(&source);
            if products != 0 { return products; }
            let checked = strided_views(&source);
            if checked != 0 { return checked; }
            let shape = [1, 2, 3];
            let view = crate::tensor::view::contiguous(&source, &shape);
            match view {
                TensorResult::Err(error) => { return 239; },
                TensorResult::Ok(layout) => { return transformed_view(source, layout); },
            }
        },
    }
}

fn no_grad_checks(tape: &mut Graph, input: &Variable, source: &Tensor, jacobian: &Tensor) -> bool {
    let produced = crate::tensor::graph::custom(&mut *tape, &*input, &*source, &*jacobian);
    match produced {
        TensorResult::Err(error) => { return false; },
        TensorResult::Ok(variable) => {
            let combined = crate::tensor::graph::multiply(&mut *tape, &variable, &*input);
            match combined {
                TensorResult::Err(error) => { return false; },
                TensorResult::Ok(product) => {
                    if !value_is(crate::tensor::graph::value_at(&*tape, &product, 0, 1), 4.0) { return false; }
                    let blocked = backward_with(&mut *tape, &product, &*source);
                    match blocked {
                        TensorResult::Ok(done) => { return false; },
                        TensorResult::Err(error) => { if !invalid_node(error) { return false; } },
                    }
                    let scalar = crate::tensor::graph::gradient_at(&*tape, &variable, 0, 1);
                    match scalar {
                        TensorResult::Ok(num) => { return false; },
                        TensorResult::Err(error) => { if !invalid_node(error) { return false; } },
                    }
                    let gradient = crate::tensor::graph::gradient(&*tape, &*input);
                    match gradient {
                        TensorResult::Ok(matrix) => { return false; },
                        TensorResult::Err(error) => { if !invalid_node(error) { return false; } },
                    }
                    let checked = crate::tensor::graph::validate_sgd_update(&*source, &*tape, &product, 0.5);
                    match checked {
                        TensorResult::Ok(done) => { return false; },
                        TensorResult::Err(error) => { if !invalid_node(error) { return false; } },
                    }
                },
            }
        },
    }
    return crate::tensor::graph::count(&*tape) == 3;
}

fn custom_checks(tape: &mut Graph, input: &Variable, source: &Tensor, jacobian: &mut Tensor) -> bool {
    let mut inference = crate::tensor::graph::no_grad();
    let foreign = crate::tensor::graph::custom(&mut inference, &*input, &*source, &*jacobian);
    match foreign {
        TensorResult::Ok(value) => { return false; },
        TensorResult::Err(error) => { if !invalid_node(error) { return false; } },
    }
    let added = crate::tensor::graph::input(&mut inference, &*source);
    match added {
        TensorResult::Err(error) => { return false; },
        TensorResult::Ok(leaf) => { if !no_grad_checks(&mut inference, &leaf, &*source, &*jacobian) { return false; } },
    }
    let wrong = crate::tensor::graph::custom(&mut *tape, &*input, &*source, &*source);
    match wrong {
        TensorResult::Ok(value) => { return false; },
        TensorResult::Err(error) => { if !expected_error(error, false) { return false; } },
    }
    let bad_shape = crate::tensor::graph::custom_elementwise(&mut *tape, &*input, &*source, &*jacobian);
    match bad_shape {
        TensorResult::Ok(value) => { return false; },
        TensorResult::Err(error) => { if !expected_error(error, false) { return false; } },
    }
    if crate::tensor::graph::count(&*tape) != 1 { return false; }
    let recorded = crate::tensor::graph::custom(&mut *tape, &*input, &*source, &*jacobian);
    match recorded {
        TensorResult::Err(error) => { return false; },
        TensorResult::Ok(root) => {
            // Editing caller storage cannot change the saved derivative.
            let nan_bits = 9221120237041090560u64;
            let nan = f64::from_bits(nan_bits);
            if rejected_shape(crate::tensor::set(&mut *jacobian, 0, 0, nan)) { return false; }
            let bad = crate::tensor::graph::custom(&mut *tape, &*input, &*source, &*jacobian);
            match bad { TensorResult::Ok(value) => { return false; }, TensorResult::Err(error) => {} }
            if crate::tensor::graph::count(&*tape) != 2 { return false; }
            for repeat in 0..2 {
                if rejected_shape(backward_with(&mut *tape, &root, &*source)) { return false; }
                let expected = [7.0, 10.0];
                if !matches_gradient(&*tape, &*input, &expected) { return false; }
            }
        },
    }
    return true;
}

fn custom_gradients() -> bool {
    let numbers = [1.0, 2.0];
    let slopes = [1.0, 2.0, 3.0, 4.0];
    let made = crate::tensor::from_slice(1, 2, &numbers);
    match made {
        TensorResult::Err(error) => { return false; },
        TensorResult::Ok(source) => {
            let derivative = crate::tensor::from_slice(2, 2, &slopes);
            match derivative {
                TensorResult::Err(error) => { return false; },
                TensorResult::Ok(matrix) => {
                    let mut jacobian = matrix;
                    let mut tape = crate::tensor::graph::create();
                    let added = crate::tensor::graph::input(&mut tape, &source);
                    match added {
                        TensorResult::Err(error) => { return false; },
                        TensorResult::Ok(input) => { return custom_checks(&mut tape, &input, &source, &mut jacobian); },
                    }
                },
            }
        },
    }
}

fn main() -> i32 {
    if !custom_gradients() { return 251; }
    let views = tensor_views(); if views != 0 { return views; }
    let layers = dense_layers(); if layers != 0 { return layers; }
    let strided = strided_inputs(); if strided != 0 { return strided; }
    let first = matrices(); if first != 0 { return first; }
    let shaped = matrix_layouts(); if shaped != 0 { return shaped; }
    let expanded = broadcasts(); if expanded != 0 { return expanded; }
    let reduced = axis_sums(); if reduced != 0 { return reduced; }
    let second = gradients(); if second != 0 { return second; }
    let seeded = vector_seed(); if seeded != 0 { return seeded; }
    let handles = graph_handles(); if handles != 0 { return handles; }
    let sliced = row_slices(); if sliced != 0 { return sliced; }
    let payloads = graph_payloads(); if payloads != 0 { return payloads; }
    return allocation_rollback();
}
