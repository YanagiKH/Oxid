use crate::storage::State;
use std::fs::File;
use std::fs::FileStatus;
use std::io::ReadSomeStatus;
use std::sqlite::execute;
use std::time::sleep_millis;
use std::sqlite::query_i32;

fn statement(file: &mut File, sql: &[u8]) -> i32 {
    let result = execute(&mut *file, &*sql);
    match result {
        FileStatus::Ok => { return 200; },
        FileStatus::Error(code) => {
            if code == 5 || code == 6 { return 503; }
            return -1;
        },
    }
}

fn refresh(file: &mut File, state: &mut State) -> i32 {
    let sql = b"SELECT value FROM counter WHERE id = 1";
    let result = query_i32(&mut *file, &sql);
    match result {
        ReadSomeStatus::Data(value) => {
            if value < 0 { return -1; }
            state.value = value;
            return 200;
        },
        ReadSomeStatus::Eof => { return -1; },
        ReadSomeStatus::Error(code) => {
            if code == 5 || code == 6 { return 503; }
            return -1;
        },
    }
}

pub fn initialize(file: &mut File, state: &mut State) -> bool {
    let schema = b"CREATE TABLE IF NOT EXISTS counter(id INTEGER PRIMARY KEY CHECK(id=1), value INTEGER NOT NULL CHECK(typeof(value)='integer' AND value BETWEEN 0 AND 2147483647))";
    let insert = b"INSERT INTO counter(id, value) VALUES(1, 0) ON CONFLICT(id) DO NOTHING";
    if statement(&mut *file, &schema) != 200 || statement(&mut *file, &insert) != 200 { return false; }
    return refresh(&mut *file, &mut *state) == 200;
}

fn replace(file: &mut File, value: i32) -> i32 {
    if value < 0 { return -1; }
    // The only variable part is exactly ten decimal digits from a checked i32.
    let mut sql = b"UPDATE counter SET value = 0000000000 WHERE id = 1";
    let mut remaining = value;
    for i in 0..10 {
        let digit = remaining % 10;
        sql[36 - i] = 48u8 + digit.to_u8_checked();
        remaining = remaining / 10;
    }
    return statement(&mut *file, &sql);
}

pub fn request(file: &mut File, state: &mut State, expected: i32, value: i32) -> i32 {
    if expected < 0 { return refresh(&mut *file, &mut *state); }
    let begin = b"BEGIN IMMEDIATE";
    let commit = b"COMMIT";
    let cancel = b"ROLLBACK";
    let started = statement(&mut *file, &begin);
    if started != 200 { return started; }
    let mut status = refresh(&mut *file, &mut *state);
    if status == 200 {
        if state.value != expected { status = 409; }
        else { status = replace(&mut *file, value); }
    }
    if status == 200 {
        // A second writer can briefly hold a read lock while it tries BEGIN.
        // SQLite keeps our transaction open on a busy COMMIT. Retry only that
        // statement, never the update, and roll back if the reader stays.
        status = statement(&mut *file, &commit);
        let mut retries = 0;
        while status == 503 && retries < 8 {
            sleep_millis(1);
            status = statement(&mut *file, &commit);
            retries = retries + 1;
        }
    }
    if status == 200 { state.value = value; }
    else {
        if statement(&mut *file, &cancel) != 200 { return -1; }
    }
    return status;
}
