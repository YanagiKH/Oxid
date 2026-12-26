mod jobs;
mod report;

use alloc::bytes::GrowStatus;
use alloc::bytes::new;
use alloc::bytes::try_resize;
use std::env::arg_count;
use std::env::arg_bytes;
use std::env::ArgStatus;
use std::io::ReadSomeStatus;
use std::io::read_some;
use std::process::enable_termination_notifications;
use std::process::termination_requested;
use std::process::wait_for_stdin;
use std::process::wait_for_termination;

fn serve(input: &mut [u8], path: &mut [u8], file_bytes: &mut [u8], timeout: i64, jobs: i32) -> i32 {
    let mut pending = crate::jobs::queue();
    if !crate::jobs::prepare(&mut pending, jobs) {
        let problem = b"file-worker: could not allocate job queue\n";
        crate::report::write(&problem, true);
        return 74;
    }
    let mut used = 0;
    let mut too_long = false;
    while !termination_requested() {
        if wait_for_stdin(250) {
            let read = read_some(&mut *input);
            match read {
                ReadSomeStatus::Data(count) => {
                    for index in 0..count {
                        if termination_requested() { return 130; }
                        let byte = input[index];
                        if byte == 10u8 {
                            let mut length = used;
                            if length > 0 && path[length - 1] == 13u8 { length = length - 1; }
                            let status = crate::jobs::submit(&*path[0..length], too_long || length > 4095, &mut *file_bytes, timeout, &mut pending, jobs);
                            if status != 0 { return status; }
                            used = 0;
                            too_long = false;
                        } else {
                            if used == path.len() { too_long = true; }
                            else {
                                path[used] = byte;
                                used = used + 1;
                            }
                        }
                    }
                    let flushed = crate::jobs::flush(&mut pending, &mut *file_bytes);
                    if flushed != 0 { return flushed; }
                },
                ReadSomeStatus::Eof => {
                    if used == 0 { return 0; }
                    let status = crate::jobs::submit(&*path[0..used], too_long || used > 4095, &mut *file_bytes, timeout, &mut pending, jobs);
                    if status != 0 { return status; }
                    return crate::jobs::flush(&mut pending, &mut *file_bytes);
                },
                ReadSomeStatus::Error(code) => {
                    if code != 4 {
                        let problem = b"file-worker: could not read standard input\n";
                        crate::report::write(&problem, true);
                        return 74;
                    }
                },
            }
        } else {
            if wait_for_termination(25) { return 130; }
        }
    }
    return 130;
}

fn initialized(status: GrowStatus) -> bool {
    match status {
        GrowStatus::Ok => { return true; },
        GrowStatus::CapacityOverflow => { return false; },
        GrowStatus::AllocationFailed => { return false; },
        GrowStatus::MemoryLimit => { return false; },
    }
}

fn option(position: i32, expected: &[u8]) -> bool {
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

fn numeric_argument(position: i32) -> i64 {
    let mut digits = b"          ";
    let copied = arg_bytes(position, &mut digits);
    match copied {
        ArgStatus::Copied(length) => {
            if length == 0 { return -1i64; }
            let mut value = 0i64;
            for index in 0..length {
                let byte = digits[index];
                if byte < 48u8 || byte > 57u8 { return -1i64; }
                value = value * 10i64 + byte.to_i64_checked() - 48i64;
                if value > 2147483647i64 { return -1i64; }
            }
            return value;
        },
        ArgStatus::Missing => { return -1i64; },
        ArgStatus::TooSmall(required) => { return -1i64; },
        ArgStatus::TooLong => { return -1i64; },
    }
}

fn main() -> i32 {
    let mut timeout = -1i64;
    let mut jobs = 0;
    let usage = b"Usage: file-worker [--jobs N] [--timeout-ms N] < paths.txt\n       file-worker --help\n";
    let help = b"--help";
    if arg_count() == 2 && option(1, &help) {
        if crate::report::write(&usage, false) { return 0; }
        return 74;
    }
    let limit = b"--timeout-ms";
    let workers = b"--jobs";
    let mut position = 1;
    while position < arg_count() {
        let arg = numeric_argument(position + 1);
        if arg >= 0i64 && option(position, &limit) && timeout < 0i64 {
            timeout = arg;
        } else {
            if arg < 1i64 || arg > 8i64 || !option(position, &workers) || jobs != 0 {
                crate::report::write(&usage, true);
                return 64;
            }
            jobs = arg.to_i32_checked();
        }
        position = position + 2;
    }
    if jobs == 0 { jobs = 1; }
    if !enable_termination_notifications() {
        let problem = b"file-worker: could not enable shutdown notifications\n";
        crate::report::write(&problem, true);
        return 74;
    }
    let mut input = new();
    let mut path = new();
    let mut file_bytes = new();
    if !initialized(try_resize(&mut input, 4096, 0u8))
    || !initialized(try_resize(&mut path, 4096, 0u8))
    || !initialized(try_resize(&mut file_bytes, 32768, 0u8)) {
        let problem = b"file-worker: could not allocate buffers\n";
        crate::report::write(&problem, true);
        return 74;
    }
    return serve(&mut input, &mut path, &mut file_bytes, timeout, jobs);
}
