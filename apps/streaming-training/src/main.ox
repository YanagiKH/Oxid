mod checkpoint;
mod options;
mod report;
mod training;
use crate::tensor::TensorResult;
use std::process::enable_termination_notifications;
use std::process::termination_requested;

fn evaluate() -> i32 {
    let parsed = crate::options::parse_evaluation();
    match parsed {
        TensorResult::Ok(options) => {
            enable_termination_notifications();
            let measured = crate::training::evaluate_saved(&options);
            if termination_requested() { return 130; }
            match measured {
                TensorResult::Ok(summary) => { return crate::report::evaluation(&summary); },
                TensorResult::Err(error) => { return crate::report::evaluation_failure(); },
            }
        },
        TensorResult::Err(error) => { crate::report::help(); return 2; },
    }
}

fn main() -> i32 {
    if crate::options::help_requested() { return crate::report::help(); }
    if crate::options::evaluation_requested() { return evaluate(); }
    let parsed = crate::options::parse(); match parsed {
        TensorResult::Ok(options) => {
            enable_termination_notifications();
            let trained = crate::training::run(&options);
            if termination_requested() { return 130; }
            match trained {
                TensorResult::Ok(summary) => { return crate::report::summary(&summary); },
                TensorResult::Err(error) => { return crate::report::failure(); },
            }
        },
        TensorResult::Err(error) => { crate::report::help(); return 2; }, }
}
