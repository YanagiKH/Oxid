use crate::storage::State;
use std::fs::File;
use std::fs::FileStatus;
use std::io::ReadSomeStatus;
use std::sqlite::execute;
use std::sqlite::start_execute;
use std::sqlite::start_query_i32;
use std::sqlite::poll;
use std::sqlite::cancel;
use std::sqlite::open;
use std::fs::OpenResult;
use alloc::vec::Vec;
use alloc::vec::new;
use alloc::vec::len;
use alloc::vec::try_reserve;
use alloc::vec::GrowStatus;
use alloc::vec::push_reserved;
use crate::http::Metrics;
use crate::http::increment;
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

fn replace(file: &mut File, value: i32) -> bool {
    if value < 0 { return false; }
    // The only variable part is exactly ten decimal digits from a checked i32.
    let mut sql = b"UPDATE counter SET value = 0000000000 WHERE id = 1";
    let mut remaining = value;
    for i in 0..10 {
        let digit = remaining % 10;
        sql[36 - i] = 48u8 + digit.to_u8_checked();
        remaining = remaining / 10;
    }
    return submit(&mut *file, &sql);
}

struct Reader {
    file: File,
    busy: bool,
}

pub struct Pool {
    pub primary: File,
    pub sql: bool,
    writer_busy: bool,
    publishing: bool,
    readers: Vec<Reader>,
}

pub fn pool(primary: File, sql: bool) -> Pool {
    return Pool { primary: primary, sql: sql, writer_busy: false, publishing: false, readers: new::<Reader>() };
}

pub fn connect(connections: &mut Pool) -> bool {
    let reserved = try_reserve(&mut *connections.readers, 3);
    match reserved {
        GrowStatus::Ok => {},
        GrowStatus::MemoryLimit => { return false; },
        GrowStatus::AllocationFailed => { return false; },
        GrowStatus::CapacityOverflow => { return false; },
    }
    let name = b"counter.sqlite3";
    for i in 0..3 {
        let opened = open(&name);
        match opened {
            OpenResult::Opened(handle) => {
                let mut reader = handle;
                let readonly = b"PRAGMA query_only = ON";
                if statement(&mut reader, &readonly) != 200 { return false; }
                push_reserved(&mut *connections.readers, Reader { file: reader, busy: false });
            },
            OpenResult::Error(code) => { return false; },
            OpenResult::MemoryLimit => { return false; },
            OpenResult::AllocationFailed => { return false; },
        }
    }
    return true;
}

#[derive(Copy)]
pub struct Job {
    pub expected: i32,
    pub value: i32,
    pub current: i32,
    slot: i32,
    // 0 queued, 1 BEGIN, 2 SELECT, 3 UPDATE, 4 COMMIT, 5 ROLLBACK,
    // 6 waiting to retry COMMIT, 7 waiting to retry a read.
    step: i32,
    outcome: i32,
    retries: i32,
    retry_at: i64,
    queued: bool,
    pub expired: bool,
}

pub fn job(expected: i32, value: i32) -> Job {
    return Job {
        expected: expected, value: value, current: 0, slot: -1, step: 0,
        outcome: 0, retries: 0, retry_at: 0i64, queued: false, expired: false,
    };
}

fn submit(file: &mut File, sql: &[u8]) -> bool {
    let result = start_execute(&mut *file, &*sql);
    match result {
        FileStatus::Ok => { return true; },
        FileStatus::Error(code) => { return false; },
    }
}

fn lookup(file: &mut File) -> bool {
    let select = b"SELECT value FROM counter WHERE id = 1";
    let result = start_query_i32(&mut *file, &select);
    match result {
        FileStatus::Ok => { return true; },
        FileStatus::Error(code) => { return false; },
    }
}

fn rollback(file: &mut File, task: &mut Job, outcome: i32) -> i32 {
    let command = b"ROLLBACK";
    if !submit(&mut *file, &command) { return -1; }
    task.step = 5;
    task.outcome = outcome;
    return 1;
}

fn commit(file: &mut File, task: &mut Job) -> i32 {
    let command = b"COMMIT";
    if !submit(&mut *file, &command) { return -1; }
    task.step = 4;
    return 1;
}

// Other processes can still hold a lock. Back off for up to 16 ms
// between attempts without blocking unrelated clients or repeating UPDATE.
fn retry(task: &mut Job, now: i64, next: i32) -> i32 {
    task.retries = task.retries + 1;
    let mut delay = task.retries;
    if delay > 16 { delay = 16; }
    task.retry_at = now + delay.to_i64_checked();
    task.step = next;
    return 1;
}

// Return 0 when waiting, 1 after submitting work, or a final HTTP status.
// The same connection stays with the request until COMMIT or ROLLBACK ends.
fn step(file: &mut File, task: &mut Job, now: i64, expired: bool) -> i32 {
    if task.step == 0 {
        if task.expected < 0 {
            if !lookup(&mut *file) { return -1; }
            task.step = 2;
        } else {
            let begin = b"BEGIN IMMEDIATE";
            if !submit(&mut *file, &begin) { return -1; }
            task.step = 1;
        }
        return 1;
    }
    if task.step == 7 {
        if expired { return 408; }
        if now < task.retry_at { return 0; }
        if !lookup(&mut *file) { return -1; }
        task.step = 2;
        return 1;
    }
    if task.step == 6 {
        if expired { return rollback(&mut *file, &mut *task, 408); }
        if now < task.retry_at { return 0; }
        return commit(&mut *file, &mut *task);
    }
    if expired && !task.expired && task.step != 5 {
        let stopped = cancel(&mut *file);
        match stopped {
            FileStatus::Ok => {},
            FileStatus::Error(code) => { return -1; },
        }
        task.expired = true;
    }
    let reply = poll(&mut *file);
    match reply {
        ReadSomeStatus::Error(code) => {
            if code == -1 { return 0; }
            if task.step == 5 { return -1; }
            if code == 9 && expired {
                // An interrupted UPDATE can already have rolled back. Do not
                // reuse a connection if its transaction state is uncertain.
                if task.expected >= 0 && task.step > 1 {
                    let undo = b"ROLLBACK";
                    let status = execute(&mut *file, &undo);
                    match status {
                        FileStatus::Ok => {},
                        FileStatus::Error(error) => {
                            if error != 1 { return -1; }
                            // A fresh transaction must be possible. If our
                            // connection still has one open, stop and close it.
                            let probe = b"BEGIN DEFERRED";
                            if statement(&mut *file, &probe) != 200 { return -1; }
                            if statement(&mut *file, &undo) != 200 { return -1; }
                        },
                    }
                }
                return 408;
            }
            if code != 5 && code != 6 { return -1; }
            // SQLite may briefly exclude readers when a writer publishes
            // a commit. Only an independent SELECT can be repeated here.
            if task.expected < 0 {
                if expired { return 408; }
                if task.retries >= 32 { return 503; }
                return retry(&mut *task, now, 7);
            }
            if task.step == 1 { return 503; }
            // A competing reader can hold a short shared lock. Only retry
            // COMMIT, never the update. Keep serving clients between attempts.
            if !expired && task.step == 4 && task.retries < 32 {
                return retry(&mut *task, now, 6);
            }
            return rollback(&mut *file, &mut *task, 503);
        },
        ReadSomeStatus::Data(value) => {
            if task.step != 2 || value < 0 { return -1; }
            task.current = value;
            if task.expected < 0 { return 200; }
            if expired { return rollback(&mut *file, &mut *task, 408); }
            if task.expected != value { return rollback(&mut *file, &mut *task, 409); }
            if !replace(&mut *file, task.value) { return -1; }
            task.step = 3;
            return 1;
        },
        ReadSomeStatus::Eof => {
            if task.step == 4 { task.current = task.value; return 200; }
            if task.step == 5 { return task.outcome; }
            if task.step == 2 { return -1; }
            if expired { return rollback(&mut *file, &mut *task, 408); }
            if task.step == 1 {
                if !lookup(&mut *file) { return -1; }
                task.step = 2;
                return 1;
            }
            if task.step == 3 { return commit(&mut *file, &mut *task); }
            return -1;
        },
    }
}

fn acquire(connections: &mut Pool, writing: bool) -> i32 {
    if writing {
        if connections.writer_busy { return -1; }
        connections.writer_busy = true;
        return 0;
    }
    if connections.publishing { return -1; }
    return acquire_reader(&mut *connections.readers);
}

fn readers_busy(readers: &mut Vec<Reader>) -> bool {
    let count = len(&*readers);
    for i in 0..count {
        let reader = &mut *readers[i];
        if reader.busy { return true; }
    }
    return false;
}

fn acquire_reader(readers: &mut Vec<Reader>) -> i32 {
    let count = len(&*readers);
    for i in 0..count {
        let reader = &mut *readers[i];
        if !reader.busy {
            reader.busy = true;
            return i + 1;
        }
    }
    return -1;
}

fn advance_reader(readers: &mut Vec<Reader>, task: &mut Job, now: i64, expired: bool) -> i32 {
    let index = task.slot - 1;
    let reader = &mut *readers[index];
    let status = step(&mut *reader.file, &mut *task, now, expired);
    if status > 1 { reader.busy = false; }
    return status;
}

pub fn advance(connections: &mut Pool, task: &mut Job, totals: &mut Metrics, now: i64, expired: bool) -> i32 {
    if task.slot < 0 {
        if expired { return 408; }
        task.slot = acquire(&mut *connections, task.expected >= 0);
        if task.slot < 0 {
            if !task.queued { totals.db_waits = increment(totals.db_waits); }
            task.queued = true;
            return 0;
        }
        totals.db_active = totals.db_active + 1;
        if totals.db_active > totals.db_peak { totals.db_peak = totals.db_active; }
    }
    let mut status = 0;
    if task.slot == 0 {
        // Finish existing reads before COMMIT needs the exclusive SQLite
        // lock. Leave new readers queued until the writer releases it.
        if task.step == 3 && !expired && readers_busy(&mut *connections.readers) { return 0; }
        status = step(&mut *connections.primary, &mut *task, now, expired);
        if task.step == 3 { connections.publishing = true; }
        if status > 1 {
            connections.writer_busy = false;
            connections.publishing = false;
        }
    } else {
        status = advance_reader(&mut *connections.readers, &mut *task, now, expired);
    }
    if status > 1 {
        totals.db_active = totals.db_active - 1;
        task.slot = -1;
    }
    return status;
}
