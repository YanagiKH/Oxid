use alloc::bytes::ByteBuf;
use alloc::bytes::GrowStatus;
use alloc::bytes::new;
use alloc::bytes::try_extend;
use crate::json::Document;
use crate::json::parse;
use crate::json::ParseResult;
use crate::json::find_member;
use crate::json::MemberLookup;
use crate::json::integer;
use crate::json::IntegerRead;
use crate::json::node_count;

#[derive(Copy)]
pub struct Request {
    pub status: i32,
    pub expected: i32,
    pub value: i32,
    pub metrics: bool,
}

pub fn status(code: i32) -> Request {
    return Request { status: code, expected: -1, value: 0, metrics: false };
}

pub fn append(output: &mut ByteBuf, bytes: &[u8]) -> bool {
    let result = try_extend(&mut *output, &*bytes);
    match result {
        GrowStatus::Ok => { return true; },
        GrowStatus::MemoryLimit => { return false; },
        GrowStatus::AllocationFailed => { return false; },
        GrowStatus::CapacityOverflow => { return false; },
    }
}

fn number(document: &Document, key: &[u8]) -> i32 {
    let lookup = find_member(&*document, 0, &*key);
    match lookup {
        MemberLookup::Found(index) => {
            let read = integer(&*document, index);
            match read {
                IntegerRead::Value(n) => {
                    if n < 0i64 || n > 2147483647i64 { return -1; }
                    return n.to_i32_checked();
                },
                IntegerRead::NotInteger => { return -1; },
                IntegerRead::Missing => { return -1; },
                IntegerRead::OutOfRange => { return -1; },
            }
        },
        MemberLookup::Missing => { return -1; },
        MemberLookup::NotObject => { return -1; },
        MemberLookup::Duplicate => { return -1; },
        MemberLookup::InvalidUtf8(at) => { return -1; },
    }
}

fn update(body: &[u8]) -> Request {
    let mut copy = new();
    if !append(&mut copy, &*body) { return status(503); }
    let parsed = parse(copy);
    match parsed {
        ParseResult::Error(failure) => { return status(400); },
        ParseResult::Parsed(document) => {
            if node_count(&document) != 3 { return status(400); }
            let before = b"expected";
            let after = b"value";
            let expected = number(&document, &before);
            let value = number(&document, &after);
            if expected < 0 || value < 0 { return status(400); }
            return Request { status: 200, expected: expected, value: value, metrics: false };
        },
    }
}

fn equals(left: &[u8], right: &[u8], fold: bool) -> bool {
    if left.len() != right.len() { return false; }
    for i in 0..left.len() {
        let mut byte = left[i];
        if fold && byte >= 65u8 && byte <= 90u8 { byte = byte + 32u8; }
        if byte != right[i] { return false; }
    }
    return true;
}

fn line_end(bytes: &[u8], start: i32) -> i32 {
    let mut i = start;
    while i < bytes.len() {
        if bytes[i] == 13u8 {
            if i + 1 == bytes.len() { return -1; }
            if bytes[i + 1] != 10u8 { return -2; }
            return i;
        }
        if bytes[i] < 32u8 || bytes[i] > 126u8 { return -2; }
        i = i + 1;
    }
    return -1;
}

fn content_size(bytes: &[u8]) -> i32 {
    let mut total = 0;
    for byte in bytes {
        if byte < 48u8 || byte > 57u8 { return -1; }
        total = total * 10 + byte.to_i32_checked() - 48;
        if total > 512 { return 513; }
    }
    return total;
}

fn valid_name(byte: u8) -> bool {
    return byte == 45u8 || (byte >= 65u8 && byte <= 90u8)
        || (byte >= 97u8 && byte <= 122u8) || (byte >= 48u8 && byte <= 57u8);
}

// Accept exactly one request per connection. Ambiguous lengths and transfer
// encodings are rejected before a body can reach the counter.
pub fn request(bytes: &[u8]) -> Request {
    if bytes.len() > 4096 { return status(413); }
    let first = line_end(&*bytes, 0);
    if first == -1 { return status(0); }
    if first < 0 { return status(400); }
    let query = b"GET /counter HTTP/1.1";
    let change = b"PUT /counter HTTP/1.1";
    let put = equals(&*bytes[0..first], &change, false);
    let stats = b"GET /metrics HTTP/1.1";
    let metrics = equals(&*bytes[0..first], &stats, false);
    if !put && !metrics && !equals(&*bytes[0..first], &query, false) { return status(404); }
    let length_name = b"content-length";
    let encoding = b"transfer-encoding";
    let host = b"host";
    let expect = b"expect";
    let mut seen_host = false;
    let mut length = -1;
    let mut cursor = first + 2;
    while cursor < bytes.len() {
        let end = line_end(&*bytes, cursor);
        if end == -1 { return status(0); }
        if end < 0 { return status(400); }
        if end == cursor {
            let offset = end + 2;
            if !seen_host { return status(400); }
            if !put {
                if length > 0 || bytes.len() != offset { return status(400); }
                return Request { status: 200, expected: -1, value: 0, metrics: metrics };
            }
            if length <= 0 { return status(400); }
            if offset + length > 4096 { return status(413); }
            if bytes.len() < offset + length { return status(0); }
            if bytes.len() > offset + length { return status(400); }
            return update(&*bytes[offset..offset + length]);
        }
        let mut colon = cursor;
        while colon < end && bytes[colon] != 58u8 {
            if !valid_name(bytes[colon]) { return status(400); }
            colon = colon + 1;
        }
        if colon == cursor || colon == end { return status(400); }
        let mut start = colon + 1;
        while start < end && bytes[start] == 32u8 { start = start + 1; }
        let mut finish = end;
        while finish > start && bytes[finish - 1] == 32u8 { finish = finish - 1; }
        if equals(&*bytes[cursor..colon], &encoding, true) { return status(400); }
        if equals(&*bytes[cursor..colon], &expect, true) { return status(417); }
        if equals(&*bytes[cursor..colon], &host, true) {
            if seen_host || start == finish { return status(400); }
            seen_host = true;
        }
        if equals(&*bytes[cursor..colon], &length_name, true) {
            if length >= 0 || start == finish { return status(400); }
            length = content_size(&*bytes[start..finish]);
            if length < 0 { return status(400); }
            if length > 512 { return status(413); }
        }
        cursor = end + 2;
    }
    return status(0);
}

fn prefix(output: &mut ByteBuf, code: i32) -> bool {
    if code == 200 {
        let ok = b"HTTP/1.1 200 OK";
        return append(&mut *output, &ok);
    }
    if code == 404 {
        let missing = b"HTTP/1.1 404 Not Found";
        return append(&mut *output, &missing);
    }
    if code == 409 {
        let conflict = b"HTTP/1.1 409 Conflict";
        return append(&mut *output, &conflict);
    }
    if code == 413 {
        let large = b"HTTP/1.1 413 Content Too Large";
        return append(&mut *output, &large);
    }
    if code == 417 {
        let expect = b"HTTP/1.1 417 Expectation Failed";
        return append(&mut *output, &expect);
    }
    if code == 503 {
        let busy = b"HTTP/1.1 503 Service Unavailable";
        return append(&mut *output, &busy);
    }
    let bad = b"HTTP/1.1 400 Bad Request";
    return append(&mut *output, &bad);
}

fn headers_for(output: &mut ByteBuf, code: i32) -> bool {
    let headers = b"\r\nConnection: close\r\nCache-Control: no-store\r\nContent-Type: application/json\r\n\r\n";
    if !prefix(&mut *output, code) || !append(&mut *output, &headers) { return false; }
    return true;
}

fn decimal(output: &mut ByteBuf, value: i64) -> bool {
    let mut digits = b"                   ";
    let mut remaining = value;
    let mut i = 19;
    while i > 0 {
        i = i - 1;
        let digit = remaining % 10i64;
        digits[i] = 48u8 + digit.to_u8_checked();
        remaining = remaining / 10i64;
        if remaining == 0i64 { break; }
    }
    return append(&mut *output, &digits[i..19]);
}

pub fn response(output: &mut ByteBuf, code: i32, value: i32) -> bool {
    if !headers_for(&mut *output, code) { return false; }
    if code != 200 && code != 409 {
        let error = b"{\"error\":true}\n";
        return append(&mut *output, &error);
    }
    let start = b"{\"value\":";
    let finish = b"}\n";
    return append(&mut *output, &start) && decimal(&mut *output, value.to_i64_checked())
        && append(&mut *output, &finish);
}

pub struct Metrics {
    pub reads: i64,
    pub updates: i64,
    pub conflicts: i64,
    pub busy: i64,
    pub timeouts: i64,
    pub active: i32,
    pub peak: i32,
    pub db_active: i32,
    pub db_peak: i32,
    pub db_waits: i64,
}

pub fn counters() -> Metrics {
    return Metrics {
        reads: 0i64, updates: 0i64, conflicts: 0i64, busy: 0i64,
        timeouts: 0i64, active: 0, peak: 0,
        db_active: 0, db_peak: 0, db_waits: 0i64,
    };
}

pub fn increment(value: i64) -> i64 {
    if value == 9223372036854775807i64 { return value; }
    return value + 1i64;
}

pub fn report(output: &mut ByteBuf, totals: &Metrics) -> bool {
    let reads = b"{\"reads\":";
    let updates = b",\"updates\":";
    let conflicts = b",\"conflicts\":";
    let busy = b",\"busy\":";
    let timeouts = b",\"timeouts\":";
    let active = b",\"active\":";
    let peak = b",\"peak\":";
    let finish = b"}\n";
    let current = totals.active;
    let maximum = totals.peak;
    let db_active = b",\"db_active\":";
    let db_peak = b",\"db_peak\":";
    let db_waits = b",\"db_waits\":";
    let used = totals.db_active;
    let most = totals.db_peak;
    return headers_for(&mut *output, 200)
        && append(&mut *output, &reads) && decimal(&mut *output, totals.reads)
        && append(&mut *output, &updates) && decimal(&mut *output, totals.updates)
        && append(&mut *output, &conflicts) && decimal(&mut *output, totals.conflicts)
        && append(&mut *output, &busy) && decimal(&mut *output, totals.busy)
        && append(&mut *output, &timeouts) && decimal(&mut *output, totals.timeouts)
        && append(&mut *output, &active) && decimal(&mut *output, current.to_i64_checked())
        && append(&mut *output, &peak) && decimal(&mut *output, maximum.to_i64_checked())
        && append(&mut *output, &db_active) && decimal(&mut *output, used.to_i64_checked())
        && append(&mut *output, &db_peak) && decimal(&mut *output, most.to_i64_checked())
        && append(&mut *output, &db_waits) && decimal(&mut *output, totals.db_waits)
        && append(&mut *output, &finish);
}
