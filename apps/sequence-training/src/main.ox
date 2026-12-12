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

fn summary(loss: f64) -> i32 {
    let mut digits = [48u8, 46u8, 48u8, 48u8, 48u8, 48u8, 48u8, 48u8, 48u8, 48u8, 48u8, 10u8];
    let label = b"Checkpoint saved. Mean squared error = ";
    if report(&label, 0) != 0 { return 1; }
    if loss >= 1.0 { let large = b"1 or higher\n"; return report(&large, 0); }
    let mut fraction = loss;
    for index in 2..11 {
        fraction = fraction * 10.0;
        let mut digit = 48u8;
        while fraction >= 1.0 {
            fraction = fraction - 1.0;
            digit = digit + 1u8;
        }
        digits[index] = digit;
    }
    return report(&digits, 0);
}

fn usage(status: i32) -> i32 {
    let text = b"Train a recurrent network on four observations.\nsequence-training STEPS NEW-CHECKPOINT [PREVIOUS-CHECKPOINT]\nChoose 1 to 1000000 updates and a new output path.\n";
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

fn steps() -> i32 {
    let mut digits = [0u8, 0u8, 0u8, 0u8, 0u8, 0u8, 0u8];
    let copied = arg_bytes(1, &mut digits);
    match copied {
        ArgStatus::Copied(length) => {
            let mut count = 0;
            for index in 0..length {
                let digit = digits[index];
                if digit < 48u8 || digit > 57u8 { return 0; }
                count = count * 10 + digit.to_i32_checked() - 48;
            }
            return count;
        },
        ArgStatus::TooSmall(required) => { return 0; },
        ArgStatus::Missing => { return 0; },
        ArgStatus::TooLong => { return 0; },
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

fn main() -> i32 {
    if arg_count() == 1 { return usage(0); }
    if arg_count() == 2 {
        let mut option = [0u8, 0u8, 0u8, 0u8, 0u8, 0u8];
        let read = arg_bytes(1, &mut option);
        match read {
            ArgStatus::Copied(length) => {
                let help = b"--help";
                if length != 6 { return usage(2); }
                for index in 0..6 { if option[index] != help[index] { return usage(2); } }
                return usage(0);
            },
            ArgStatus::TooSmall(required) => {},
            ArgStatus::Missing => {},
            ArgStatus::TooLong => {},
        }
        return usage(2);
    }
    if arg_count() > 4 { return usage(2); }
    let count = steps();
    if count < 1 || count > 1000000 { return usage(2); }
    let mut output = new();
    let mut previous = new();
    if !read_path(2, &mut output) { return usage(2); }
    if arg_count() == 4 && !read_path(3, &mut previous) { return usage(2); }
    return execute(count, &output, &previous);
}
