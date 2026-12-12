mod network;
mod checkpoint;

use std::env::arg_bytes;
use std::env::arg_count;
use std::env::ArgStatus;
use std::io::write_some;
use std::io::WriteSomeStatus;
use alloc::bytes::ByteBuf;
use alloc::bytes::GrowStatus;
use alloc::bytes::new;
use alloc::bytes::try_resize;
use alloc::bytes::truncate;
use crate::tensor::TensorResult;

fn report(message: &[u8], status: i32) -> i32 {
    let mut offset = 0;
    while offset < message.len() {
        let result = write_some(&*message[offset..message.len()]);
        match result {
            WriteSomeStatus::Written(count) => { if count <= 0 { return 1; } offset = offset + count; },
            WriteSomeStatus::Error(code) => { if code != 4 { return 1; } },
        }
    }
    return status;
}

fn number(value: f64) -> i32 {
    let bits = value.to_bits();
    if ((bits >> 52) & 2047u64) == 2047u64 { return 1; }
    let mut magnitude = value;
    if (bits >> 63) != 0u64 {
        let sign = b"-";
        if report(&sign, 0) != 0 { return 1; }
        magnitude = -value;
    }
    let mut exponent = 0;
    if magnitude > 0.0 {
        while magnitude < 1.0 { magnitude = magnitude * 10.0; exponent = exponent - 1; }
        while magnitude >= 10.0 { magnitude = magnitude / 10.0; exponent = exponent + 1; }
    }
    let mut digits = [48u8, 46u8, 48u8, 48u8, 48u8, 48u8, 48u8, 48u8, 48u8, 48u8, 48u8, 101u8, 43u8, 48u8, 48u8, 48u8, 10u8];
    for index in 0..11 {
        if index == 1 { continue; }
        let mut digit = 48u8;
        while magnitude >= 1.0 { magnitude = magnitude - 1.0; digit = digit + 1u8; }
        digits[index] = digit;
        magnitude = magnitude * 10.0;
    }
    if exponent < 0 { exponent = -exponent; digits[12] = 45u8; }
    for index in 0..3 {
        let digit = exponent % 10;
        digits[15 - index] = digit.to_u8_checked() + 48u8;
        exponent = exponent / 10;
    }
    return report(&digits, 0);
}

fn summary(loss: f64) -> i32 {
    let label = b"Checkpoint saved. Mean squared error = ";
    if report(&label, 0) != 0 { return 1; }
    return number(loss);
}

fn usage(status: i32) -> i32 {
    let text = b"Train a recurrent network on four observations.\nsequence-training STEPS NEW-CHECKPOINT [PREVIOUS-CHECKPOINT]\nChoose 1 to 1000000 updates and a new output path.\nsequence-training predict CHECKPOINT A B C D\nUse four integer readings from 0 to 100.\n";
    return report(&text, status);
}

fn read_path(index: i32, path: &mut ByteBuf) -> bool {
    let allocated = try_resize(&mut *path, 4095, 0u8);
    match allocated {
        GrowStatus::Ok => {},
        GrowStatus::CapacityOverflow => { return false; },
        GrowStatus::AllocationFailed => { return false; },
        GrowStatus::MemoryLimit => { return false; },
    }
    let copied = arg_bytes(index, &mut *path);
    match copied {
        ArgStatus::Copied(length) => { truncate(&mut *path, length); return length > 0; },
        ArgStatus::TooSmall(required) => { return false; },
        ArgStatus::Missing => { return false; },
        ArgStatus::TooLong => { return false; },
    }
}

fn integer(argument: i32) -> i32 {
    let mut digits = [0u8, 0u8, 0u8, 0u8, 0u8, 0u8, 0u8];
    let copied = arg_bytes(argument, &mut digits);
    match copied {
        ArgStatus::Copied(length) => {
            if length == 0 { return -1; }
            let mut count = 0;
            for index in 0..length {
                let digit = digits[index];
                if digit < 48u8 || digit > 57u8 { return -1; }
                count = count * 10 + digit.to_i32_checked() - 48;
            }
            return count;
        },
        ArgStatus::TooSmall(required) => { return -1; },
        ArgStatus::Missing => { return -1; },
        ArgStatus::TooLong => { return -1; },
    }
}

fn execute(count: i32, output: &[u8], previous: &[u8]) -> i32 {
    let loaded = crate::checkpoint::load(&*previous);
    match loaded {
        TensorResult::Err(error) => { let text = b"Cannot load the checkpoint. Check its path and contents.\n"; return report(&text, 1); },
        TensorResult::Ok(state) => {
            let mut model = state;
            if model.updates > 18446744073709551615u64 - count.to_u64_checked() {
                let text = b"The update count would overflow.\n";
                return report(&text, 1);
            }
            let trained = crate::network::train(&mut model.weights, count);
            match trained {
                TensorResult::Err(error) => { let text = b"Training failed.\n"; return report(&text, 1); },
                TensorResult::Ok(loss) => {
                    let saved = crate::checkpoint::save(&*output, &model.weights, model.updates + count.to_u64_checked(), loss);
                    match saved {
                        TensorResult::Err(error) => { let text = b"Cannot save the checkpoint. Choose a new writable path.\n"; return report(&text, 1); },
                        TensorResult::Ok(done) => { return summary(loss); },
                    }
                },
            }
        },
    }
}

fn option(name: &[u8]) -> bool {
    let mut bytes = [0u8, 0u8, 0u8, 0u8, 0u8, 0u8, 0u8];
    let read = arg_bytes(1, &mut bytes);
    match read {
        ArgStatus::Copied(length) => {
            if length != name.len() { return false; }
            for index in 0..length { if bytes[index] != name[index] { return false; } }
            return true;
        },
        ArgStatus::TooSmall(required) => { return false; },
        ArgStatus::Missing => { return false; },
        ArgStatus::TooLong => { return false; },
    }
}

fn predict() -> i32 {
    let mut path = new();
    if !read_path(2, &mut path) { return usage(2); }
    let mut series = [0.0, 0.0, 0.0, 0.0];
    for index in 0..4 {
        let reading = integer(3 + index);
        if reading < 0 || reading > 100 { return usage(2); }
        series[index] = reading.to_f64() / 100.0;
    }
    let loaded = crate::checkpoint::load(&path);
    match loaded {
        TensorResult::Err(error) => { let text = b"Cannot load the checkpoint. Check its path and contents.\n"; return report(&text, 1); },
        TensorResult::Ok(model) => {
            let inferred = crate::network::estimate(&model.weights, &series);
            match inferred {
                TensorResult::Err(error) => { return 1; },
                TensorResult::Ok(output) => {
                    let mut values = [0.0, 0.0];
                    let copied = crate::tensor::copy_values(&output, &mut values);
                    match copied { TensorResult::Ok(done) => {}, TensorResult::Err(error) => { return 1; } }
                    let fast = b"Fast = ";
                    let slow = b"Slow = ";
                    if report(&fast, 0) != 0 || number(values[0] * 100.0) != 0 { return 1; }
                    if report(&slow, 0) != 0 { return 1; }
                    return number(values[1] * 100.0);
                },
            }
        },
    }
}

fn main() -> i32 {
    let help = b"--help";
    let inference = b"predict";
    if arg_count() == 1 || (arg_count() == 2 && option(&help)) { return usage(0); }
    if arg_count() == 7 && option(&inference) { return predict(); }
    if arg_count() < 3 { return usage(2); }
    if arg_count() > 4 { return usage(2); }
    let count = integer(1);
    if count < 1 || count > 1000000 { return usage(2); }
    let mut output = new();
    let mut previous = new();
    if !read_path(2, &mut output) { return usage(2); }
    if arg_count() == 4 && !read_path(3, &mut previous) { return usage(2); }
    return execute(count, &output, &previous);
}
