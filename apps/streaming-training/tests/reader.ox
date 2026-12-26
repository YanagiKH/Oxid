use crate::tensor::Tensor;
use crate::tensor::TensorResult;
use crate::tensor::Error as TensorError;
use crate::tensor::get;
use crate::tensor::row_count;
use crate::tensor::column_count;
use crate::reader::Result;
use crate::reader::Error;
use crate::reader::open;
use crate::reader::open_at;
use crate::reader::next;
use crate::reader::seek_row;
use crate::reader::remaining;
use crate::reader::position;
use crate::reader::feature_count;
use crate::reader::target_count;
use std::env::arg_count;
use std::io::read_some;
use std::io::ReadSomeStatus;
use std::io::write_some;
use std::io::WriteSomeStatus;
use std::env::arg_bytes;
use std::env::ArgStatus;

fn argument(index: i32) -> i32 {
    let mut buffer = [0u8, 0u8, 0u8, 0u8, 0u8, 0u8, 0u8, 0u8, 0u8, 0u8, 0u8, 0u8, 0u8, 0u8, 0u8, 0u8];
    let copied = arg_bytes(index, &mut buffer);
    match copied { ArgStatus::Copied(length) => { let mut number = 0; for offset in 0..length { let byte = buffer[offset]; if byte < 48u8 || byte > 57u8 { return -1; } let digit = byte.to_i32_checked() - 48; if number > (2147483647 - digit) / 10 { return -1; } number = number * 10 + digit; } return number; }, ArgStatus::TooSmall(required) => { return -1; }, ArgStatus::Missing => { return -1; }, ArgStatus::TooLong => { return -1; }, }
}
fn failure_code(problem: Error) -> i32 {
    match problem {
        Error::InvalidHeader => { return 1; }, Error::Truncated => { return 2; }, Error::TrailingData => { return 3; }, Error::InvalidBatchSize => { return 4; }, Error::Poisoned => { return 5; }, Error::End => { return 6; }, Error::InvalidStartRow => { return 7; }, Error::Io(code) => { return 1000 + code; },
        Error::Tensor(cause) => { match cause {
                TensorError::MemoryLimit => { return 8; }, TensorError::NonFinite => { return 9; }, TensorError::SizeOverflow => { return 10; },
                TensorError::NegativeShape => { return 20; }, TensorError::ShapeMismatch => { return 21; }, TensorError::Bounds => { return 22; }, TensorError::AllocationFailed => { return 23; }, TensorError::InvalidStorage => { return 24; }, TensorError::EmptyReduction => { return 25; }, TensorError::InvalidNode => { return 26; }, TensorError::GraphCapacity => { return 27; }, TensorError::InvalidRate => { return 28; }, TensorError::InvalidOptimizer => { return 29; }, TensorError::StepOverflow => { return 30; }, TensorError::InvalidCheckpoint => { return 31; }, TensorError::IoError(code) => { return 2000 + code; }, TensorError::WriteZero => { return 32; }, } },
    }
}
fn wait_for_inspection() -> bool {
    let marker = b"READY\n"; let written = write_some(&marker); match written { WriteSomeStatus::Written(count) => { if count != 6 { return false; } }, WriteSomeStatus::Error(code) => { return false; }, }
    let mut buffer = [0u8]; let read = read_some(&mut buffer); match read { ReadSomeStatus::Data(count) => { return count == 1; }, ReadSomeStatus::Eof => { return false; }, ReadSomeStatus::Error(code) => { return false; }, }
}
fn verify_row(inputs: &Tensor, targets: &Tensor, row: i32, seen: i32) -> i32 {
    let reference = seen.to_f64();
    for column in 0..column_count(&*inputs) {
        let expected = reference + 0.5 * column.to_f64();
        let first = get(&*inputs, row, column); match first { TensorResult::Ok(number) => { if number.to_bits() != expected.to_bits() { return 96; } }, TensorResult::Err(problem) => { return 97; }, }
    }
    for column in 0..column_count(&*targets) {
        let expected = -2.0 * reference - column.to_f64();
        let last = get(&*targets, row, column); match last { TensorResult::Ok(number) => { if number.to_bits() != expected.to_bits() { return 100; } }, TensorResult::Err(problem) => { return 101; }, }
    }

    return 0;
}
fn passed() -> i32 { return 0; }
fn seek_defaults() -> bool {
    let path = b"tests/data/reader.oxds";
    for start in 0..5 {
        let opened = open_at(&path, 2, start);
        match opened {
            Result::Err(problem) => { return false; },
            Result::Ok(value) => {
                let mut reader = value; let mut seen = start;
                if position(&reader) != start || remaining(&reader) != 5 - start { return false; }
                while remaining(&reader) > 0 {
                    let loaded = next(&mut reader);
                    match loaded { Result::Err(problem) => { return false; }, Result::Ok(batch) => {
                        for row in 0..row_count(&batch.inputs) {
                            if verify_row(&batch.inputs, &batch.targets, row, seen) != 0 { return false; }
                            seen = seen + 1;
                        }
                        if position(&reader) != seen { return false; }
                    }, }
                }
                if seen != 5 { return false; }
            },
        }
    }
    let negative = open_at(&path, 2, -1);
    match negative { Result::Ok(reader) => { return false; }, Result::Err(error) => { if failure_code(error) != 7 { return false; } }, }
    let end = open_at(&path, 2, 5);
    match end { Result::Ok(reader) => { return false; }, Result::Err(error) => { if failure_code(error) != 7 { return false; } }, }
    return true;
}
fn seek_and_read(reader: &mut crate::reader::Reader, start: i32, size: i32) -> bool {
    let moved = seek_row(&mut *reader, start);
    match moved { Result::Err(problem) => { return false; }, Result::Ok(done) => {}, }
    if position(&*reader) != start { return false; }
    let loaded = next(&mut *reader);
    match loaded {
        Result::Err(problem) => { return false; },
        Result::Ok(batch) => {
            if row_count(&batch.inputs) != size || row_count(&batch.targets) != size { return false; }
            for row in 0..size {
                if verify_row(&batch.inputs, &batch.targets, row, start + row) != 0 { return false; }
            }
            return position(&*reader) == start + size;
        },
    }
}
fn seek_existing_reader() -> bool {
    let path = b"tests/data/reader.oxds";
    let opened = open(&path, 2);
    match opened {
        Result::Err(problem) => { return false; },
        Result::Ok(value) => {
            let mut reader = value;
            if !seek_and_read(&mut reader, 2, 2) || !seek_and_read(&mut reader, 1, 2) { return false; }
            let invalid = seek_row(&mut reader, 5);
            match invalid { Result::Ok(done) => { return false; }, Result::Err(error) => { if failure_code(error) != 7 { return false; } }, }
            if position(&reader) != 3 || !seek_and_read(&mut reader, 4, 1) { return false; }
            let ended = seek_row(&mut reader, 0);
            match ended { Result::Ok(done) => { return false; }, Result::Err(error) => { return failure_code(error) == 6; }, }
        },
    }
}
fn finite_row_bits(value: &Tensor) -> bool {
    let first = get(&*value, 0, 0);
    match first {
        TensorResult::Ok(number) => { if number.to_bits() != 9223372036854775808u64 { return false; } },
        TensorResult::Err(problem) => { return false; },
    }
    let second = get(&*value, 0, 1);
    match second {
        TensorResult::Ok(number) => { return number == -1.25; },
        TensorResult::Err(problem) => { return false; },
    }
}

fn row_bytes_are_checked_before_writing() -> bool {
    let made = crate::tensor::filled(2, 2, 1.0);
    match made {
        TensorResult::Err(problem) => { return false; },
        TensorResult::Ok(value) => {
            let mut tensor = value;
            let finite = [0u8, 0u8, 0u8, 0u8, 0u8, 0u8, 0u8, 128u8,
                          0u8, 0u8, 0u8, 0u8, 0u8, 0u8, 244u8, 191u8];
            let written = crate::tensor::set_row_from_le_bytes(&mut tensor, 0, &finite);
            match written {
                TensorResult::Err(problem) => { return false; },
                TensorResult::Ok(done) => {},
            }
            if !finite_row_bits(&tensor) { return false; }
            let infinite = [0u8, 0u8, 0u8, 0u8, 0u8, 0u8, 0u8, 64u8,
                            0u8, 0u8, 0u8, 0u8, 0u8, 0u8, 240u8, 127u8];
            let rejected = crate::tensor::set_row_from_le_bytes(&mut tensor, 0, &infinite);
            match rejected {
                TensorResult::Ok(done) => { return false; },
                TensorResult::Err(problem) => { if failure_code(Error::Tensor(problem)) != 9 { return false; } },
            }
            let unknown = crate::tensor::set_row_from_le_bytes(&mut tensor, 2, &finite);
            match unknown {
                TensorResult::Ok(done) => { return false; },
                TensorResult::Err(problem) => { if failure_code(Error::Tensor(problem)) != 22 { return false; } },
            }
            let short = [0u8];
            let wrong_length = crate::tensor::set_row_from_le_bytes(&mut tensor, 0, &short);
            match wrong_length {
                TensorResult::Ok(done) => { return false; },
                TensorResult::Err(problem) => { if failure_code(Error::Tensor(problem)) != 21 { return false; } },
            }
            return finite_row_bits(&tensor);
        },
    }
}

fn contains_value(tensor: &Tensor, row: i32, expected: f64) -> bool {
    let value = get(&*tensor, row, 0);
    match value {
        TensorResult::Ok(number) => { return number.to_bits() == expected.to_bits(); },
        TensorResult::Err(problem) => { return false; },
    }
}

fn check_batch(inputs: &mut Tensor, labels: &mut Tensor) -> bool {
    let mut bytes = [0u8, 0u8, 0u8, 0u8, 0u8, 0u8, 0u8, 128u8,
                     0u8, 0u8, 0u8, 0u8, 0u8, 0u8, 244u8, 191u8,
                     0u8, 0u8, 0u8, 0u8, 0u8, 0u8, 0u8, 64u8,
                     0u8, 0u8, 0u8, 0u8, 0u8, 0u8, 8u8, 64u8];
    let copied = crate::tensor::data::set_batch_rows(&mut *inputs, &mut *labels, 1, 2, &bytes);
    match copied { TensorResult::Ok(done) => {}, TensorResult::Err(error) => { return false; } }
    let invalid = crate::tensor::data::set_batch_rows(&mut *inputs, &mut *labels, 2, 2147483647, &bytes);
    match invalid { TensorResult::Ok(done) => { return false; }, TensorResult::Err(error) => { if failure_code(Error::Tensor(error)) != 22 { return false; } } }
    let short = crate::tensor::data::set_batch_rows(&mut *inputs, &mut *labels, 0, 2, &bytes[0..31]);
    match short { TensorResult::Ok(done) => { return false; }, TensorResult::Err(error) => { if failure_code(Error::Tensor(error)) != 21 { return false; } } }
    bytes[30] = 248u8;
    bytes[31] = 127u8;
    let nan = crate::tensor::data::set_batch_rows(&mut *inputs, &mut *labels, 0, 2, &bytes);
    match nan { TensorResult::Ok(done) => { return false; }, TensorResult::Err(error) => { if failure_code(Error::Tensor(error)) != 9 { return false; } } }
    return contains_value(&*inputs, 0, 1.0) && contains_value(&*labels, 0, 1.0)
        && contains_value(&*inputs, 1, -0.0) && contains_value(&*labels, 1, -1.25)
        && contains_value(&*inputs, 2, 2.0) && contains_value(&*labels, 2, 3.0);
}

fn batch_bytes_are_checked_before_writing() -> bool {
    let first = crate::tensor::filled(3, 1, 1.0);
    match first {
        TensorResult::Err(problem) => { return false; },
        TensorResult::Ok(inputs) => {
            let mut x = inputs;
            let second = crate::tensor::filled(3, 1, 1.0);
            match second {
                TensorResult::Err(problem) => { return false; },
                TensorResult::Ok(labels) => { let mut y = labels; return check_batch(&mut x, &mut y); },
            }
        },
    }
}

fn word_bits() -> bool {
    let bytes = [254u8, 16u8, 50u8, 84u8, 118u8, 152u8, 186u8, 220u8, 254u8, 0u8];
    let unaligned = crate::tensor::codec::get64(&bytes, 1);
    let prefix = crate::tensor::codec::first_word(&bytes[1..9]);
    let exact = crate::tensor::codec::load(&bytes[1..9], 0);
    return unaligned == 18364758544493064720u64 && prefix == unaligned && exact.to_bits() == prefix;
}

fn main() -> i32 {
    if arg_count() == 1 && !word_bits() { return 113; }
    if arg_count() == 1 && !batch_bytes_are_checked_before_writing() { return 112; }
    if arg_count() == 1 && !row_bytes_are_checked_before_writing() { return 111; }
    if arg_count() == 1 && !seek_defaults() { return 109; }
    if arg_count() == 1 && !seek_existing_reader() { return 110; }
    let mut expected_error = 0; let mut expected_rows = 5; let mut size = 2;
    if arg_count() != 1 { expected_error = argument(1); expected_rows = argument(2); size = argument(3); }
    if expected_error < 0 || expected_rows < 0 || size < 0 { return 90; }
    let path = b"tests/data/reader.oxds"; let opened = open(&path, size);
    match opened {
        Result::Err(problem) => { if failure_code(problem) == expected_error { return passed(); } return 91; },
        Result::Ok(value) => {
            let mut reader = value; let mut seen = 0; let mut batches = 0;
            while remaining(&reader) > 0 {
                let loaded = next(&mut reader);
                match loaded {
                    Result::Err(problem) => {
                        if failure_code(problem) != expected_error { return 92; }
                        if position(&reader) != seen { return 108; }
                        if arg_count() == 5 { let before = position(&reader); if !wait_for_inspection() || position(&reader) != before { return 106; } }
                        let poisoned = next(&mut reader); match poisoned { Result::Ok(batch) => { return 93; }, Result::Err(second) => { if failure_code(second) != 5 { return 94; } return passed(); }, }
                    },
                    Result::Ok(batch) => {
                        let height = row_count(&batch.inputs);
                        if height <= 0 || height > size || height != row_count(&batch.targets) || column_count(&batch.inputs) != feature_count(&reader) || column_count(&batch.targets) != target_count(&reader) { return 95; }
                        if expected_error == 0 {
                            for row in 0..height {
                                let checked = verify_row(&batch.inputs, &batch.targets, row, seen); if checked != 0 { return checked; }
                                seen = seen + 1;
                            }
                        } else { seen = seen + height; }
                        if position(&reader) != seen { return 102; } batches = batches + 1;
                    },
                }
            }
            if expected_error != 0 || seen != expected_rows || batches != (expected_rows - 1) / size + 1 { return 103; }
            if arg_count() == 5 { let before = position(&reader); if !wait_for_inspection() || position(&reader) != before { return 107; } }
            let ended = next(&mut reader); match ended { Result::Ok(batch) => { return 104; }, Result::Err(problem) => { if failure_code(problem) != 6 { return 105; } return passed(); }, }
        },
    }
}
