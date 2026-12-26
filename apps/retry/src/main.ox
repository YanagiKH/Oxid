mod options;
mod output;

use alloc::bytes::GrowStatus;
use alloc::bytes::new;
use alloc::bytes::try_resize;
use std::env::arg_count;
use std::fs::File;
use std::fs::FileStatus;
use std::fs::OpenResult;
use std::io::ReadSomeStatus;
use std::process::enable_termination_notifications;
use std::process::termination_requested;
use std::process::wait_for_termination;
use std::process::spawn;
use std::process::terminate;
use std::process::try_wait;
use std::time::monotonic_millis;
use std::time::sleep_millis;

fn poll(child: &mut File) -> i32 {
    let result = try_wait(&mut *child);
    match result {
        ReadSomeStatus::Data(code) => { return code; },
        ReadSomeStatus::Eof => { return -2; },
        ReadSomeStatus::Error(code) => {
            if code == 11 { return -1; }
            return -2;
        },
    }
}

fn stop(child: &mut File) -> () {
    let signal = terminate(&mut *child);
    match signal {
        FileStatus::Ok => {
            for index in 0..50 {
                if poll(&mut *child) != -1 { return; }
                sleep_millis(5);
            }
        },
        FileStatus::Error(code) => {},
    }
    return;
}

fn monitor(initial: File, limit: i64) -> i32 {
    let mut child = initial;
    let start = monotonic_millis();
    while !termination_requested() {
        let result = poll(&mut child);
        if result != -1 { return result; }
        let now = monotonic_millis();
        if start < 0i64 || now < start { return -2; }
        let mut pause = 10;
        if limit > 0i64 {
            let remaining = limit - (now - start);
            if remaining <= 0i64 {
                stop(&mut child);
                return 124;
            }
            if remaining < 10i64 { pause = remaining.to_i32_checked(); }
        }
        wait_for_termination(pause);
    }
    stop(&mut child);
    return 130;
}

fn run(command: &[u8], attempts: i32, delay: i32, timeout: i64) -> i32 {
    for attempt in 0..attempts {
        if termination_requested() { return 130; }
        let started = spawn(&*command);
        match started {
            OpenResult::Opened(child) => {
                let code = monitor(child, timeout);
                if termination_requested() { return 130; }
                if code < 0 { return 125; }
                if code == 0 || attempt + 1 == attempts { return code; }
                if wait_for_termination(delay) { return 130; }
            },
            OpenResult::Error(code) => {
                let problem = b"retry: could not start the command\n";
                crate::output::write(&problem, true);
                if code == 2 { return 127; }
                if code == 38 { return 125; }
                return 126;
            },
            OpenResult::MemoryLimit => { return 125; },
            OpenResult::AllocationFailed => { return 125; },
        }
    }
    return 125;
}

fn usage(help: bool) -> i32 {
    let message = b"Usage: retry [--attempts N] [--delay-ms N] [--timeout-ms N] -- /path/to/program [args...]\n";
    if !crate::output::write(&message, !help) { return 74; }
    if help { return 0; }
    return 64;
}

fn main() -> i32 {
    let help = b"--help";
    if arg_count() == 2 && crate::options::option(1, &help) { return usage(true); }
    let limit = b"--timeout-ms";
    let attempts_flag = b"--attempts";
    let delay_flag = b"--delay-ms";
    let separator = b"--";
    let mut attempts = 0;
    let mut delay = -1;
    let mut timeout = -1i64;
    let mut position = 1;
    while position < arg_count() && !crate::options::option(position, &separator) {
        let value = crate::options::number(position + 1);
        if value < 0i64 { return usage(false); }
        if crate::options::option(position, &attempts_flag) && attempts == 0 && value > 0i64 {
            attempts = value.to_i32_checked();
        } else {
            if crate::options::option(position, &delay_flag) && delay < 0 {
                delay = value.to_i32_checked();
            } else {
                if !crate::options::option(position, &limit) || timeout >= 0i64 { return usage(false); }
                timeout = value;
            }
        }
        position = position + 2;
    }
    if attempts == 0 { attempts = 1; }
    if delay < 0 { delay = 250; }
    if timeout < 0i64 { timeout = 0i64; }
    let mut bytes = new();
    let reserved = try_resize(&mut bytes, 4095, 0u8);
    match reserved {
        GrowStatus::Ok => {},
        GrowStatus::CapacityOverflow => { return 125; },
        GrowStatus::AllocationFailed => { return 125; },
        GrowStatus::MemoryLimit => { return 125; },
    }
    let length = crate::options::command(position + 1, &mut bytes);
    if length < 0 { return usage(false); }
    if !enable_termination_notifications() { return 125; }
    return run(&bytes[0..length], attempts, delay, timeout);
}
