use std::fs::File;
use std::fs::FileStatus;
use std::fs::OpenResult;
use std::fs::close;
use std::fs::open_regular_read;
use std::fs::open_async;
use std::time::monotonic_millis;
use crate::file_io::read_exact_until;
use crate::file_io::TimedRead;
use std::fs::read_some;
use std::io::ReadSomeStatus;
use std::process::termination_requested;
use std::process::wait_for_termination;

enum Count {
    Complete(u64),
    Io(i32),
    Memory,
    Overflow,
    Cancelled,
    TimedOut,
}

pub fn valid_path(path: &[u8]) -> bool {
    if path.len() == 0 { return false; }
    for index in 0..path.len() {
        if path[index] == 0u8 { return false; }
    }
    return true;
}

fn count_bytes(file: &mut File, buffer: &mut [u8]) -> Count {
    let mut total = 0u64;
    while !termination_requested() {
        let read = read_some(&mut *file, &mut *buffer);
        match read {
            ReadSomeStatus::Eof => { return Count::Complete(total); },
            ReadSomeStatus::Data(count) => {
                if count <= 0 { return Count::Io(5); }
                let amount = count.to_u64_checked();
                if total > 18446744073709551615u64 - amount { return Count::Overflow; }
                total = total + amount;
            },
            ReadSomeStatus::Error(code) => {
                if code != 4 { return Count::Io(code); }
            },
        }
    }
    return Count::Cancelled;
}

fn open_input(path: &[u8], timeout: i64) -> OpenResult {
    if timeout < 0i64 { return open_regular_read(&*path); }
    return open_async(&*path);
}

fn count_until(file: &mut File, buffer: &mut [u8], timeout: i64) -> Count {
    let start = monotonic_millis();
    if start < 0i64 || start > 9223372036854775807i64 - timeout { return Count::Io(5); }
    let deadline = start + timeout;
    let mut total = 0u64;
    while !termination_requested() {
        let now = monotonic_millis();
        if now < 0i64 { return Count::Io(5); }
        if now >= deadline { return Count::TimedOut; }
        let mut until = deadline;
        if deadline - now > 50i64 { until = now + 50i64; }
        let read = read_exact_until(&mut *file, &mut *buffer, until);
        let mut bytes = 0;
        let mut finished = false;
        match read {
            TimedRead::Complete => { bytes = buffer.len(); },
            TimedRead::EndOfFile(count) => { bytes = count; finished = true; },
            TimedRead::TimedOut(count) => { bytes = count; },
            TimedRead::Error(error) => { return Count::Io(error.code); },
        }
        let amount = bytes.to_u64_checked();
        if total > 18446744073709551615u64 - amount { return Count::Overflow; }
        total = total + amount;
        if finished { return Count::Complete(total); }
    }
    return Count::Cancelled;
}

fn count_input(file: &mut File, buffer: &mut [u8], timeout: i64) -> Count {
    if timeout < 0i64 { return count_bytes(&mut *file, &mut *buffer); }
    return count_until(&mut *file, &mut *buffer, timeout);
}

fn emit(result: Count, attempts: i32) -> i32 {
    if termination_requested() { return 130; }
    let mut written = false;
    match result {
        Count::Complete(bytes) => { written = crate::report::success(bytes, attempts); },
        Count::Io(code) => { written = crate::report::io_failure(code, attempts); },
        Count::Memory => {
            let reason = b"out-of-memory";
            written = crate::report::failure(&reason, attempts);
        },
        Count::Overflow => {
            let reason = b"file-too-large";
            written = crate::report::failure(&reason, attempts);
        },
        Count::TimedOut => {
            let reason = b"timeout";
            written = crate::report::failure(&reason, attempts);
        },
        Count::Cancelled => { return 130; },
    }
    if termination_requested() { return 130; }
    if !written { return 74; }
    return 0;
}

fn reject(reason: &[u8]) -> i32 {
    let written = crate::report::failure(&*reason, 0);
    if termination_requested() { return 130; }
    if !written { return 74; }
    return 0;
}

pub fn submit(path: &[u8], too_long: bool, buffer: &mut [u8], timeout: i64) -> i32 {
    if termination_requested() { return 130; }
    if too_long {
        let reason = b"path-too-long";
        return reject(&reason);
    }
    if !valid_path(&*path) {
        let reason = b"invalid-path";
        return reject(&reason);
    }
    let mut attempts = 0;
    while !termination_requested() {
        attempts = attempts + 1;
        let opened = open_input(&*path, timeout);
        match opened {
            OpenResult::Opened(handle) => {
                let mut file = handle;
                let counted = count_input(&mut file, &mut *buffer, timeout);
                let closed = close(&mut file);
                match closed {
                    FileStatus::Ok => { return emit(counted, attempts); },
                    FileStatus::Error(code) => { return emit(Count::Io(code), attempts); },
                }
            },
            OpenResult::Error(code) => {
                if code != 2 || attempts == 3 { return emit(Count::Io(code), attempts); }
                if wait_for_termination(250) { return 130; }
            },
            OpenResult::MemoryLimit => { return emit(Count::Memory, attempts); },
            OpenResult::AllocationFailed => { return emit(Count::Memory, attempts); },
        }
    }
    return 130;
}
