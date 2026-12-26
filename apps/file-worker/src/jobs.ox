use alloc::vec::Vec;
use alloc::vec::GrowStatus;
use alloc::vec::new;
use alloc::vec::try_reserve;
use alloc::vec::push_reserved;
use alloc::vec::truncate;
use alloc::vec::len;
use std::fs::try_read_some;
use std::fs::wait_readable;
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

fn run_job(path: &[u8], buffer: &mut [u8], timeout: i64, already_tried: i32) -> i32 {
    let mut attempts = already_tried;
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

pub struct Pending {
    file: File,
    total: u64,
    deadline: i64,
    finished: bool,
    expired: bool,
    overflow: bool,
    error: i32,
}

pub fn queue() -> Vec<Pending> {
    return new::<Pending>();
}

pub fn prepare(pending: &mut Vec<Pending>, jobs: i32) -> bool {
    if jobs == 1 { return true; }
    if jobs < 1 || jobs > 8 { return false; }
    let status = try_reserve(&mut *pending, jobs);
    match status {
        GrowStatus::Ok => { return true; },
        GrowStatus::CapacityOverflow => { return false; },
        GrowStatus::AllocationFailed => { return false; },
        GrowStatus::MemoryLimit => { return false; },
    }
}

fn finish(job: &mut Pending, error: i32) -> () {
    job.finished = true;
    job.error = error;
    let status = close(&mut *job.file);
    match status {
        FileStatus::Ok => { return; },
        FileStatus::Error(code) => { job.error = code; return; },
    }
}

// Read at most one chunk per turn so that a large file cannot block the
// other files from making progress or observing their own deadlines.
fn advance(job: &mut Pending, buffer: &mut [u8]) -> bool {
    if job.deadline >= 0i64 {
        let now = monotonic_millis();
        if now < 0i64 {
            finish(&mut *job, 5);
            return true;
        }
        if now >= job.deadline {
            job.expired = true;
            finish(&mut *job, 0);
            return true;
        }
    }
    let read = try_read_some(&mut *job.file, &mut *buffer);
    match read {
        ReadSomeStatus::Data(count) => {
            if count <= 0 {
                finish(&mut *job, 5);
                return true;
            }
            let amount = count.to_u64_checked();
            if job.total > 18446744073709551615u64 - amount {
                job.overflow = true;
                finish(&mut *job, 0);
                return true;
            }
            job.total = job.total + amount;
            return true;
        },
        ReadSomeStatus::Eof => {
            finish(&mut *job, 0);
            return true;
        },
        ReadSomeStatus::Error(code) => {
            if code == 11 || code == 4 { return false; }
            finish(&mut *job, code);
            return true;
        },
    }
}

fn outcome(job: &Pending) -> Count {
    if job.error != 0 { return Count::Io(job.error); }
    if job.expired { return Count::TimedOut; }
    if job.overflow { return Count::Overflow; }
    return Count::Complete(job.total);
}

pub fn flush(pending: &mut Vec<Pending>, buffer: &mut [u8]) -> i32 {
    let size = len(&*pending);
    if size == 0 { return 0; }
    let mut remaining = size;
    while remaining > 0 {
        let mut progress = false;
        let mut waiting = -1;
        for index in 0..size {
            if termination_requested() { return 130; }
            let job = &mut *pending[index];
            if !job.finished {
                if advance(&mut *job, &mut *buffer) { progress = true; }
                else { waiting = index; }
                if job.finished { remaining = remaining - 1; }
            }
        }
        // Sleep only if every outstanding read would block. Keep the wait
        // short so another file can finish first or reach its deadline.
        if !progress && waiting >= 0 {
            let stalled = &mut *pending[waiting];
            let ready = wait_readable(&mut *stalled.file, 1);
            match ready {
                FileStatus::Ok => {},
                FileStatus::Error(code) => {
                    if code != 11 && code != 4 {
                        finish(&mut *stalled, code);
                        remaining = remaining - 1;
                    }
                },
            }
        }
    }
    for index in 0..size {
        let job = &*pending[index];
        let status = emit(outcome(&*job), 1);
        if status != 0 { return status; }
    }
    truncate(&mut *pending, 0);
    return 0;
}

pub fn submit(path: &[u8], too_long: bool, buffer: &mut [u8], timeout: i64, pending: &mut Vec<Pending>, jobs: i32) -> i32 {
    if termination_requested() { return 130; }
    if too_long || !valid_path(&*path) {
        let queued = flush(&mut *pending, &mut *buffer);
        if queued != 0 { return queued; }
        if too_long {
            let reason = b"path-too-long";
            return reject(&reason);
        }
        let reason = b"invalid-path";
        return reject(&reason);
    }
    if jobs == 1 { return run_job(&*path, &mut *buffer, timeout, 0); }
    let opened = open_async(&*path);
    match opened {
        OpenResult::Opened(handle) => {
            let mut deadline = -1i64;
            if timeout >= 0i64 {
                let start = monotonic_millis();
                if start < 0i64 || start > 9223372036854775807i64 - timeout {
                    let queued = flush(&mut *pending, &mut *buffer);
                    if queued != 0 { return queued; }
                    return emit(Count::Io(5), 1);
                }
                deadline = start + timeout;
            }
            push_reserved(&mut *pending, Pending {
                file: handle, total: 0u64, deadline: deadline, finished: false,
                expired: false, overflow: false, error: 0,
            });
            if len(&*pending) == jobs { return flush(&mut *pending, &mut *buffer); }
            return 0;
        },
        OpenResult::Error(code) => {
            let queued = flush(&mut *pending, &mut *buffer);
            if queued != 0 { return queued; }
            if code != 2 { return emit(Count::Io(code), 1); }
            if wait_for_termination(250) { return 130; }
            return run_job(&*path, &mut *buffer, timeout, 1);
        },
        OpenResult::MemoryLimit => {},
        OpenResult::AllocationFailed => {},
    }
    let queued = flush(&mut *pending, &mut *buffer);
    if queued != 0 { return queued; }
    return emit(Count::Memory, 1);
}
