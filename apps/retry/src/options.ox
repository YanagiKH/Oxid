use std::env::arg_bytes;
use std::env::arg_count;
use std::env::ArgStatus;

pub fn decimal(digits: &[u8]) -> i64 {
    if digits.len() == 0 { return -1i64; }
    let mut value = 0i64;
    for index in 0..digits.len() {
        let byte = digits[index];
        if byte < 48u8 || byte > 57u8 { return -1i64; }
        value = value * 10i64 + byte.to_i64_checked() - 48i64;
        if value > 2147483647i64 { return -1i64; }
    }
    return value;
}

pub fn number(position: i32) -> i64 {
    let mut digits = b"          ";
    let copied = arg_bytes(position, &mut digits);
    match copied {
        ArgStatus::Copied(length) => { return decimal(&digits[0..length]); },
        ArgStatus::Missing => { return -1i64; },
        ArgStatus::TooSmall(required) => { return -1i64; },
        ArgStatus::TooLong => { return -1i64; },
    }
}

pub fn command(position: i32, output: &mut [u8]) -> i32 {
    let count = arg_count();
    let capacity = output.len();
    if position >= count || count - position > 65 { return -1; }
    let mut end = 0;
    for index in position..count {
        if index != position {
            if end == capacity { return -1; }
            output[end] = 0u8;
            end = end + 1;
        }
        let copied = arg_bytes(index, &mut *output[end..capacity]);
        match copied {
            ArgStatus::Copied(length) => { end = end + length; },
            ArgStatus::Missing => { return -1; },
            ArgStatus::TooSmall(required) => { return -1; },
            ArgStatus::TooLong => { return -1; },
        }
    }
    if end == 0 || output[0] != 47u8 { return -1; }
    return end;
}

pub fn option(position: i32, expected: &[u8]) -> bool {
    let mut value = b"            ";
    let copied = arg_bytes(position, &mut value);
    match copied {
        ArgStatus::Copied(length) => {
            if length != expected.len() { return false; }
            for index in 0..length {
                if value[index] != expected[index] { return false; }
            }
            return true;
        },
        ArgStatus::Missing => { return false; },
        ArgStatus::TooSmall(required) => { return false; },
        ArgStatus::TooLong => { return false; },
    }
}
