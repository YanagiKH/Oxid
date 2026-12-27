mod http;
mod storage;

use crate::http::request;
use crate::storage::encode;
use crate::storage::recover;

fn has_status(bytes: &[u8], expected: i32) -> bool {
    let parsed = request(&*bytes);
    return parsed.status == expected && parsed.expected == -1;
}

fn requests() -> i32 {
    let query = b"GET /counter HTTP/1.1\r\nHost: localhost\r\n\r\n";
    if !has_status(&query, 200) { return 1; }
    let change = b"PUT /counter HTTP/1.1\r\nhOSt: localhost\r\nContent-Length: 33 \r\n\r\n{\"value\":2147483647,\"expected\":0}";
    for cut in 0..96 {
        if !has_status(&change[0..cut], 0) { return 2; }
    }
    let complete = request(&change);
    if complete.status != 200 || complete.expected != 0 || complete.value != 2147483647 { return 3; }
    let sample0 = b"GET /counter HTTP/1.1\r\n\r\n";
    if !has_status(&sample0, 400) { return 4; }
    let sample1 = b"GET /counter HTTP/1.1\r\nHost: x\r\nHost: x\r\n\r\n";
    if !has_status(&sample1, 400) { return 5; }
    let sample2 = b"GET /counter HTTP/1.1\r\nHost: x\r\nContent-Length: 0\r\nContent-length: 0\r\n\r\n";
    if !has_status(&sample2, 400) { return 6; }
    let sample3 = b"GET /counter HTTP/1.1\r\nHost: x\r\nTransfer-Encoding: chunked\r\n\r\n";
    if !has_status(&sample3, 400) { return 7; }
    let sample4 = b"GET /counter HTTP/1.1\r\nHost: x\r\nExpect: 100-continue\r\n\r\n";
    if !has_status(&sample4, 417) { return 8; }
    let sample5 = b"GET /counter HTTP/1.1\r\nHost: x\r\nContent-Length: 513\r\n\r\n";
    if !has_status(&sample5, 413) { return 9; }
    let sample6 = b"GET /counter HTTP/1.1\r\nHost: x\r\nContent-Length: 5\r\n\r\n";
    if !has_status(&sample6, 400) { return 10; }
    let sample7 = b"GET /counter HTTP/1.1\r\nHost: x\r\n\r\nextra";
    if !has_status(&sample7, 400) { return 11; }
    let sample8 = b"GET /counter HTTP/1.1\r\nHost : x\r\n\r\n";
    if !has_status(&sample8, 400) { return 12; }
    let sample9 = b"GET /missing HTTP/1.1\r\n";
    if !has_status(&sample9, 404) { return 13; }
    let sample10 = b"GET /counter HTTP/1.1\n";
    if !has_status(&sample10, 400) { return 14; }
    let sample11 = b"PUT /counter HTTP/1.1\r\nHost: x\r\n\r\n";
    if !has_status(&sample11, 400) { return 15; }
    let sample12 = b"PUT /counter HTTP/1.1\r\nhOSt: localhost\r\nContent-Length: 25 \r\n\r\n{\"expected\":0,\"value\":-1}";
    if !has_status(&sample12, 400) { return 16; }
    let sample13 = b"PUT /counter HTTP/1.1\r\nhOSt: localhost\r\nContent-Length: 33 \r\n\r\n{\"expected\":1,\"value\":2147483648}";
    if !has_status(&sample13, 400) { return 17; }
    let sample14 = b"PUT /counter HTTP/1.1\r\nhOSt: localhost\r\nContent-Length: 26 \r\n\r\n{\"expected\":0,\"value\":4.3}";
    if !has_status(&sample14, 400) { return 18; }
    let sample15 = b"PUT /counter HTTP/1.1\r\nhOSt: localhost\r\nContent-Length: 21 \r\n\r\n{\"value\":7,\"value\":8}";
    if !has_status(&sample15, 400) { return 19; }
    let sample16 = b"PUT /counter HTTP/1.1\r\nhOSt: localhost\r\nContent-Length: 30 \r\n\r\n{\"expected\":1,\"value\":7,\"x\":9}";
    if !has_status(&sample16, 400) { return 20; }
    let sample17 = b"PUT /counter HTTP/1.1\r\nhOSt: localhost\r\nContent-Length: 23 \r\n\r\n{\"expected\":0,\"val\":45}";
    if !has_status(&sample17, 400) { return 21; }
    let sample18 = b"PUT /counter HTTP/1.1\r\nhOSt: localhost\r\nContent-Length: 13 \r\n\r\n{\"expected\":0";
    if !has_status(&sample18, 400) { return 22; }
    let sample19 = b"PUT /counter HTTP/1.1\r\nhOSt: localhost\r\nContent-Length: 2 \r\n\r\n[]";
    if !has_status(&sample19, 400) { return 23; }
    return 0;
}

fn records() -> i32 {
    let mut image = b"                                                                                 ";
    let empty = recover(&image[0..0]);
    if empty.revision != 0 || empty.value != 0 { return 30; }
    if !encode(1, 10, &mut image[0..40]) || !encode(2, 11, &mut image[40..80]) { return 31; }
    for end in 1..40 {
        let short = recover(&image[0..end]);
        if short.revision != -1 { return 32; }
    }
    for cut in 40..80 {
        let first = recover(&image[0..cut]);
        if first.revision != 1 || first.value != 10 { return 33; }
    }
    let second = recover(&image[0..80]);
    if second.revision != 2 || second.value != 11 { return 34; }
    let oversized = recover(&image);
    if oversized.revision != -1 { return 35; }

    let mut next = b"                                        ";
    if !encode(3, 2147483647, &mut next) { return 36; }
    for i in 0..40 {
        image[i] = next[i];
        let partial = recover(&image[0..80]);
        if i < 39 {
            if partial.revision != 2 || partial.value != 11 { return 37; }
        } else {
            if partial.revision != 3 || partial.value != 2147483647 { return 38; }
        }
    }
    image[42] = 0u8;
    let fallback = recover(&image[0..80]);
    if fallback.revision != 3 || fallback.value != 2147483647 { return 39; }
    image[12] = 0u8;
    let damaged = recover(&image[0..80]);
    if damaged.revision != -1 { return 40; }
    if !encode(1, 1, &mut image[0..40]) || !encode(4, 4, &mut image[40..80]) { return 41; }
    let gap = recover(&image[0..80]);
    if gap.revision != -1 { return 42; }
    return 0;
}

fn main() -> i32 {
    let path = b"GET /metrics HTTP/1.1\r\nHost: localhost\r\n\r\n";
    let request_metrics = request(&path);
    if !request_metrics.metrics || request_metrics.status != 200 { return 50; }
    let malformed = b"GET /metrics HTTP/1.1\r\nContent-Length: 4\r\nHost: x\r\n\r\nbody";
    let rejected = request(&malformed);
    if rejected.metrics || rejected.status != 400 { return 51; }
    let write = b"PUT /metrics HTTP/1.1\r\nHost: x\r\n\r\n";
    if !has_status(&write, 404) { return 52; }
    if crate::http::increment(9223372036854775807i64) != 9223372036854775807i64 { return 53; }
    let result = requests();
    if result != 0 { return result; }
    return records();
}
