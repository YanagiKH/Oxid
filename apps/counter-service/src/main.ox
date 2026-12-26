mod storage;
mod http;
mod db;

use alloc::vec::Vec;
use alloc::vec::GrowStatus;
use alloc::vec::new;
use alloc::vec::try_reserve;
use alloc::vec::push_reserved;
use alloc::vec::pop_last;
use alloc::vec::len;
use alloc::bytes::ByteBuf;
use alloc::bytes::new as buffer;
use alloc::bytes::len as size;
use alloc::bytes::GrowStatus as ByteStatus;
use alloc::bytes::try_resize;
use std::net::listen_loopback;
use std::net::try_accept;
use std::net::enable_tls;
use std::fs::File;
use std::fs::FileStatus;
use std::fs::OpenResult;
use std::fs::try_open_locked;
use std::sqlite::open as open_database;
use std::fs::wait_readable;
use std::fs::try_read_some;
use std::fs::write_some;
use std::io::ReadSomeStatus;
use std::io::WriteSomeStatus;
use std::io::write_stderr;
use std::process::termination_requested;
use std::process::enable_termination_notifications;
use std::time::sleep_millis;
use std::time::monotonic_millis;
use std::env::arg_count;
use std::env::arg_bytes;
use std::env::ArgStatus;
use crate::storage::State;
use crate::db::Pool;
use crate::db::Job;
use crate::http::Metrics;
use crate::http::increment;

struct Client {
    socket: File,
    input: ByteBuf,
    output: ByteBuf,
    sent: i32,
    discard: bool,
    deadline: i64,
    task: Job,
}

fn reserve(queue: &mut Vec<Client>) -> bool {
    let result = try_reserve(&mut *queue, 8);
    match result {
        GrowStatus::Ok => { return true; },
        GrowStatus::MemoryLimit => { return false; },
        GrowStatus::AllocationFailed => { return false; },
        GrowStatus::CapacityOverflow => { return false; },
    }
}

fn incoming(listener: &mut File, queue: &mut Vec<Client>) -> bool {
    let mut timeout = 0;
    if len(&*queue) == 0 { timeout = 50; }
    let ready = wait_readable(&mut *listener, timeout);
    match ready {
        FileStatus::Ok => {},
        FileStatus::Error(code) => { return code == 11 || code == 4; },
    }
    let accepted = try_accept(&mut *listener);
    match accepted {
        OpenResult::Opened(stream) => {
            let now = monotonic_millis();
            if now < 0i64 || now > 9223372036854770807i64 { return false; }
            push_reserved(&mut *queue, Client {
                socket: stream, input: buffer(), output: buffer(), sent: -1, discard: false,
                deadline: now + 5000i64, task: crate::db::job(-1, 0),
            });
            return true;
        },
        OpenResult::Error(code) => { return code == 11 || code == 4; },
        OpenResult::MemoryLimit => { return false; },
        OpenResult::AllocationFailed => { return false; },
    }
}

enum Progress { Pending, Advanced, Finished, StorageFailed }

// After rejecting a request, allow the peer to finish sending and read the
// response. Closing a socket with unread data can reset the TCP connection.
fn discard_body(client: &mut Client, bytes: &mut [u8], now: i64) -> Progress {
    if now < 0i64 || now >= client.deadline || termination_requested() { return Progress::Finished; }
    let read = try_read_some(&mut *client.socket, &mut *bytes);
    match read {
        ReadSomeStatus::Eof => { return Progress::Finished; },
        ReadSomeStatus::Error(code) => {
            if code == 11 || code == 4 { return Progress::Pending; }
            return Progress::Finished;
        },
        ReadSomeStatus::Data(count) => {
            if count <= 0 { return Progress::Finished; }
            return Progress::Advanced;
        },
    }
}

fn send(client: &mut Client, now: i64) -> Progress {
    let start = client.sent;
    let end = size(&*client.output);
    let sent = write_some(&mut *client.socket, &*client.output[start..end]);
    match sent {
        WriteSomeStatus::Error(code) => {
            if code == 11 || code == 4 { return Progress::Pending; }
            return Progress::Finished;
        },
        WriteSomeStatus::Written(count) => {
            if count == 0 { return Progress::Finished; }
            if count == end - start {
                if !client.discard { return Progress::Finished; }
                if client.deadline - now > 100i64 { client.deadline = now + 100i64; }
            }
            client.sent = start + count;
            return Progress::Advanced;
        },
    }
}

fn receive(client: &mut Client, bytes: &mut [u8], connections: &mut Pool, state: &mut State, totals: &mut Metrics) -> Progress {
    let read = try_read_some(&mut *client.socket, &mut *bytes);
    match read {
        ReadSomeStatus::Eof => { return Progress::Finished; },
        ReadSomeStatus::Error(code) => {
            if code == 11 || code == 4 { return Progress::Pending; }
            return Progress::Finished;
        },
        ReadSomeStatus::Data(count) => {
            if count <= 0 { return Progress::Finished; }
            let mut code = 413;
            if size(&*client.input) <= 4096 - count {
                if !crate::http::append(&mut *client.input, &*bytes[0..count]) { return Progress::Finished; }
                let request = crate::http::request(&*client.input);
                code = request.status;
                if code == 0 && size(&*client.input) < 4096 { return Progress::Advanced; }
                if code == 0 { code = 413; }
                if request.metrics {
                    if !crate::http::report(&mut *client.output, &*totals) { return Progress::Finished; }
                    client.sent = 0;
                    return Progress::Advanced;
                }
                if connections.sql && code == 200 {
                    client.sent = -2;
                    client.task.expected = request.expected;
                    client.task.value = request.value;
                    return Progress::Advanced;
                }
                if request.expected >= 0 {
                    if request.expected != state.value { code = 409; }
                    else {
                        if !crate::storage::save(&mut *connections.primary, &mut *state, request.value) {
                            return Progress::StorageFailed;
                        }
                    }
                }
                if code == 409 { totals.conflicts = increment(totals.conflicts); }
                if code == 200 {
                    if request.expected >= 0 { totals.updates = increment(totals.updates); }
                    else { totals.reads = increment(totals.reads); }
                }
            }
            client.discard = code == 400 || code == 404 || code == 413 || code == 417;
            if !crate::http::response(&mut *client.output, code, state.value) { return Progress::Finished; }
            client.sent = 0;
            return Progress::Advanced;
        },
    }
}

fn database_reply(client: &mut Client, connections: &mut Pool, totals: &mut Metrics, now: i64) -> Progress {
    let expired = now < 0i64 || now >= client.deadline;
    let code = crate::db::advance(&mut *connections, &mut *client.task, &mut *totals, now, expired);
    if code < 0 { return Progress::StorageFailed; }
    if code == 0 { return Progress::Pending; }
    if code == 1 { return Progress::Advanced; }
    if code == 503 { totals.busy = increment(totals.busy); }
    if code == 409 { totals.conflicts = increment(totals.conflicts); }
    if code == 200 {
        if client.task.expected < 0 { totals.reads = increment(totals.reads); }
        else { totals.updates = increment(totals.updates); }
    }
    if expired || code == 408 {
        totals.timeouts = increment(totals.timeouts);
        return Progress::Finished;
    }
    if !crate::http::response(&mut *client.output, code, client.task.current) { return Progress::Finished; }
    client.sent = 0;
    return Progress::Advanced;
}

fn advance(client: &mut Client, bytes: &mut [u8], connections: &mut Pool, state: &mut State, totals: &mut Metrics) -> Progress {
    let now = monotonic_millis();
    if client.discard && client.sent == size(&*client.output) {
        return discard_body(&mut *client, &mut *bytes, now);
    }
    if client.sent == -2 { return database_reply(&mut *client, &mut *connections, &mut *totals, now); }
    if now < 0i64 || now >= client.deadline {
        totals.timeouts = increment(totals.timeouts);
        return Progress::Finished;
    }
    if client.sent >= 0 { return send(&mut *client, now); }
    if termination_requested() { return Progress::Finished; }
    return receive(&mut *client, &mut *bytes, &mut *connections, &mut *state, &mut *totals);
}

fn serve(listener: &mut File, bytes: &mut [u8], connections: &mut Pool, state: &mut State) -> i32 {
    let mut totals = crate::http::counters();
    let mut queue = new::<Client>();
    let mut next = new::<Client>();
    if !reserve(&mut queue) || !reserve(&mut next) { return 74; }
    while !termination_requested() || len(&queue) > 0 {
        if !termination_requested() && len(&queue) < 8 {
            if !incoming(&mut *listener, &mut queue) { return 74; }
        }
        totals.active = len(&queue);
        if totals.active > totals.peak { totals.peak = totals.active; }
        let mut progress = false;
        // Visit the oldest client first so new arrivals cannot take a
        // connection ahead of a waiting request on every pass.
        while len(&queue) > 0 {
            let active = pop_last(&mut queue);
            push_reserved(&mut next, active);
        }
        while len(&next) > 0 {
            let mut client = pop_last(&mut next);
            let result = advance(&mut client, &mut *bytes, &mut *connections, &mut *state, &mut totals);
            match result {
                Progress::Pending => { push_reserved(&mut queue, client); },
                Progress::Advanced => { progress = true; push_reserved(&mut queue, client); },
                Progress::Finished => { progress = true; totals.active = totals.active - 1; },
                Progress::StorageFailed => { return 74; },
            }
        }
        if !progress && len(&queue) > 0 { sleep_millis(1); }
    }
    return 0;
}

fn listen(port: i32, connections: &mut Pool, identity: &[u8]) -> i32 {
    let mut state = State { revision: 0, value: 0 };
    if connections.sql {
        if !crate::db::initialize(&mut *connections.primary, &mut state) { return 74; }
        if !crate::db::connect(&mut *connections) { return 74; }
    } else {
        state = crate::storage::load(&mut *connections.primary);
        if state.revision < 0 { return 74; }
        if state.revision == 0 && !crate::storage::save(&mut *connections.primary, &mut state, 0) { return 74; }
    }
    let mut bytes = buffer();
    let allocated = try_resize(&mut bytes, 4096, 0u8);
    match allocated {
        ByteStatus::Ok => {},
        ByteStatus::MemoryLimit => { return 74; },
        ByteStatus::AllocationFailed => { return 74; },
        ByteStatus::CapacityOverflow => { return 74; },
    }
    let bound = listen_loopback(port);
    match bound {
        OpenResult::Opened(handle) => {
            let mut listener = handle;
            if identity.len() > 0 {
                let configured = enable_tls(&mut listener, &*identity);
                match configured {
                    FileStatus::Ok => {},
                    FileStatus::Error(code) => { return 78; },
                }
            }
            return serve(&mut listener, &mut bytes, &mut *connections, &mut state);
        },
        OpenResult::Error(code) => { return 69; },
        OpenResult::MemoryLimit => { return 74; },
        OpenResult::AllocationFailed => { return 74; },
    }
}

fn port_number() -> i32 {
    if arg_count() == 1 { return 7878; }
    if arg_count() > 5 { return -1; }
    let mut bytes = b"     ";
    let argument = arg_bytes(1, &mut bytes);
    match argument {
        ArgStatus::Copied(length) => {
            let mut value = 0;
            for i in 0..length {
                let byte = bytes[i];
                if byte < 48u8 || byte > 57u8 { return -1; }
                value = value * 10 + byte.to_i32_checked() - 48;
            }
            return value;
        },
        ArgStatus::Missing => { return -1; },
        ArgStatus::TooSmall(required) => { return -1; },
        ArgStatus::TooLong => { return -1; },
    }
}

fn open_store(sql: bool) -> OpenResult {
    if sql {
        let name = b"counter.sqlite3";
        return open_database(&name);
    }
    let path = b"counter.db";
    return try_open_locked(&path);
}

fn run(port: i32, identity: &[u8], sql: bool) -> i32 {
    if !enable_termination_notifications() { return 74; }
    let opened = open_store(sql);
    match opened {
        OpenResult::Opened(handle) => {
            let mut connections = crate::db::pool(handle, sql);
            return listen(port, &mut connections, &*identity);
        },
        OpenResult::Error(code) => {
            if sql { return 75; }
            return 73;
        },
        OpenResult::MemoryLimit => { return 74; },
        OpenResult::AllocationFailed => { return 74; },
    }
}

fn option_matches(index: i32, expected: &[u8]) -> bool {
    let mut flag = b"        ";
    let option = arg_bytes(index, &mut flag);
    match option {
        ArgStatus::Copied(count) => {
            if count != expected.len() { return false; }
            for i in 0..count {
                if flag[i] != expected[i] { return false; }
            }
            return true;
        },
        ArgStatus::Missing => { return false; },
        ArgStatus::TooSmall(required) => { return false; },
        ArgStatus::TooLong => { return false; },
    }
}

fn identity_path(output: &mut [u8], sql: bool) -> i32 {
    let mut index = 2;
    if sql {
        let backend = b"--sqlite";
        if !option_matches(index, &backend) { return -1; }
        index = index + 1;
    }
    if arg_count() <= index { return 0; }
    let tls = b"--tls";
    if !option_matches(index, &tls) { return -1; }
    let path = arg_bytes(index + 1, &mut *output);
    match path {
        ArgStatus::Copied(length) => {
            if length == 0 { return -1; }
            return length;
        },
        ArgStatus::Missing => { return -1; },
        ArgStatus::TooSmall(required) => { return -1; },
        ArgStatus::TooLong => { return -1; },
    }
}

fn main() -> i32 {
    let port = port_number();
    let mut path = b"                                                                                                                                                                                                                                                                ";
    let sql = arg_count() == 3 || arg_count() == 5;
    let length = identity_path(&mut path, sql);
    if port < 1 || port > 65535 || length < 0 {
        let usage = b"Usage: counter-service [PORT [--sqlite] [--tls IDENTITY.pem]]\n";
        write_stderr(&usage);
        return 64;
    }
    let result = run(port, &path[0..length], sql);
    if result == 75 || (sql && result == 74) {
        let failed = b"Cannot use counter.sqlite3. Check SQLite support, permissions and available resources.\n";
        write_stderr(&failed);
        return result;
    }
    if result == 78 {
        let config = b"Cannot enable HTTPS. Check OpenSSL 3 and the PEM certificate and private key.\n";
        write_stderr(&config);
    }
    if result == 69 {
        let busy = b"Cannot listen on this port. Try a different port.\n";
        write_stderr(&busy);
    }
    if result == 73 {
        let locked = b"Cannot open counter.db. Check permissions and stop other instances.\n";
        write_stderr(&locked);
    }
    if result == 74 {
        let problem = b"Service stopped. Check counter.db and available resources.\n";
        write_stderr(&problem);
    }
    return result;
}
