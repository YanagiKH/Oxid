use std::fs::File;
use std::fs::FileStatus;
use std::fs::seek_absolute;
use std::fs::sync_all;
use crate::file_io::ReadExact;
use crate::file_io::WriteAll;
use crate::file_io::read_exact;
use crate::file_io::write_all;

#[derive(Copy)]
pub struct State { pub revision: i32, pub value: i32 }

fn invalid() -> State {
    return State { revision: -1, value: 0 };
}

fn decimal(bytes: &[u8]) -> i32 {
    let mut number = 0i64;
    for byte in bytes {
        if byte < 48u8 || byte > 57u8 { return -1; }
        number = number * 10i64 + byte.to_i64_checked() - 48i64;
        if number > 2147483647i64 { return -1; }
    }
    return number.to_i32_checked();
}

fn decode(bytes: &[u8], slot: i32) -> State {
    if bytes.len() != 40 { return invalid(); }
    for i in 0..20 {
        let left = bytes[i];
        let right = bytes[i + 20];
        if left.to_i32_checked() + right.to_i32_checked() != 105 { return invalid(); }
    }
    let revision = decimal(&*bytes[0..10]);
    let value = decimal(&*bytes[10..20]);
    if revision < 1 || (revision - 1) % 2 != slot || value < 0 { return invalid(); }
    return State { revision: revision, value: value };
}

pub fn recover(bytes: &[u8]) -> State {
    let size = bytes.len();
    if size == 0 { return State { revision: 0, value: 0 }; }
    if size < 40 || size > 80 { return invalid(); }
    let first = decode(&*bytes[0..40], 0);
    if size < 80 { return first; }
    let second = decode(&*bytes[40..80], 1);
    if first.revision < 0 { return second; }
    if second.revision < 0 { return first; }
    if first.revision > second.revision {
        if first.revision - second.revision != 1 { return invalid(); }
        return first;
    }
    if second.revision - first.revision != 1 { return invalid(); }
    return second;
}

pub fn load(file: &mut File) -> State {
    let mut bytes = b"                                                                                 ";
    let read = read_exact(&mut *file, &mut bytes);
    match read {
        ReadExact::EndOfFile(size) => { return recover(&bytes[0..size]); },
        ReadExact::Complete => { return invalid(); },
        ReadExact::Error(error) => { return invalid(); },
    }
}

fn digits(value: i32, output: &mut [u8]) -> () {
    let mut remaining = value;
    for i in 0..10 {
        let digit = remaining % 10;
        output[9 - i] = 48u8 + digit.to_u8_checked();
        remaining = remaining / 10;
    }
    return;
}

// Write only the inactive slot. Each decimal digit has a companion digit
// in the second half so recovery can reject an incomplete replacement.
pub fn encode(revision: i32, value: i32, bytes: &mut [u8]) -> bool {
    if revision < 1 || value < 0 || bytes.len() != 40 { return false; }
    digits(revision, &mut *bytes[0..10]);
    digits(value, &mut *bytes[10..20]);
    for i in 0..20 {
        bytes[i + 20] = 105u8 - bytes[i];
    }
    return true;
}

pub fn save(file: &mut File, state: &mut State, value: i32) -> bool {
    if state.revision < 0 || state.revision == 2147483647 || value < 0 { return false; }
    let mut bytes = b"                                        ";
    let next = state.revision + 1;
    if !encode(next, value, &mut bytes) { return false; }
    let slot = state.revision % 2;
    let offset = slot.to_i64_checked() * 40i64;
    let position = seek_absolute(&mut *file, offset);
    match position {
        FileStatus::Error(code) => { return false; },
        FileStatus::Ok => {},
    }
    let written = write_all(&mut *file, &bytes);
    match written {
        WriteAll::Error(error) => { return false; },
        WriteAll::NoProgress(count) => { return false; },
        WriteAll::Complete => {},
    }
    let synced = sync_all(&mut *file);
    match synced {
        FileStatus::Error(code) => { return false; },
        FileStatus::Ok => {},
    }
    state.revision = next;
    state.value = value;
    return true;
}
