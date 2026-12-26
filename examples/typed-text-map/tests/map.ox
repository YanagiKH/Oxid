use crate::maps::new;
use crate::maps::len;
use crate::maps::try_insert;
use crate::maps::get;
use crate::maps::remove;
use crate::maps::clear;
use crate::maps::entry_at;
use crate::maps::EntryRead;
use crate::maps::InsertStatus;
use crate::types::option::Option;
use crate::types::option::unwrap_or;

fn inserted(status: InsertStatus) -> bool {
    match status {
        InsertStatus::Inserted => { return true; },
        InsertStatus::Replaced => { return false; },
        InsertStatus::InvalidInput(offset) => { return false; },
        InsertStatus::CapacityOverflow => { return false; },
        InsertStatus::AllocationFailed => { return false; },
        InsertStatus::MemoryLimit => { return false; },
    }
}

fn keys() -> i32 {
    let mut map = new::<i32>();
    let empty: [u8; 0] = [];
    let prefix = b"a";
    let longer = b"abc";
    let zero = b"a\x00";
    let unicode = b"雪🍵";
    let invalid = b"a\xE2\x82";
    if unwrap_or(get(&map, &empty), 42) != 42 { return 1; }
    if !inserted(try_insert(&mut map, &longer, 1)) { return 2; }
    if !inserted(try_insert(&mut map, &empty, 2)) { return 3; }
    if !inserted(try_insert(&mut map, &unicode, 3)) { return 4; }
    if !inserted(try_insert(&mut map, &zero, 4)) { return 5; }
    if !inserted(try_insert(&mut map, &prefix, 5)) { return 6; }
    let refused = try_insert(&mut map, &invalid, 100);
    match refused {
        InsertStatus::InvalidInput(offset) => { if offset != 1 { return 7; } },
        InsertStatus::Inserted => { return 8; },
        InsertStatus::Replaced => { return 9; },
        InsertStatus::CapacityOverflow => { return 10; },
        InsertStatus::AllocationFailed => { return 11; },
        InsertStatus::MemoryLimit => { return 12; },
    }
    if len(&map) != 5 || unwrap_or(remove(&mut map, &invalid), 0) != 0 { return 13; }
    if unwrap_or(remove(&mut map, &unicode), 0) != 3 { return 14; }
    if unwrap_or(remove(&mut map, &longer), 0) != 1 { return 15; }
    if unwrap_or(get(&map, &empty), 0) != 2 { return 16; }
    if unwrap_or(get(&map, &prefix), 0) != 5 { return 17; }
    if unwrap_or(get(&map, &zero), 0) != 4 { return 18; }
    if unwrap_or(remove(&mut map, &empty), 0) != 2 { return 19; }
    if !inserted(try_insert(&mut map, &unicode, 33)) { return 20; }
    if unwrap_or(remove(&mut map, &zero), 0) != 4 { return 21; }
    if unwrap_or(get(&map, &unicode), 0) != 33 { return 22; }
    clear(&mut map);
    if len(&map) != 0 || unwrap_or(get(&map, &prefix), 0) != 0 { return 23; }
    if !inserted(try_insert(&mut map, &empty, 99)) { return 24; }
    return 0;
}

#[derive(Copy)]
struct Point { x: i32, y: i32 }

fn copy_values() -> i32 {
    let mut map = new::<Point>();
    let mut key = b"xy";
    let mut point = Point { x: 20, y: 22 };
    if !inserted(try_insert(&mut map, &key, point)) { return 30; }
    key[0] = 65u8;
    point.x = 0;
    let original = b"xy";
    let found = get(&map, &original);
    match found {
        Option::Some(value) => { if value.x + value.y != 42 { return 31; } },
        Option::None => { return 32; },
    }
    if !inserted(try_insert(&mut map, &key, point)) { return 33; }
    if len(&map) != 2 { return 34; }
    return 0;
}

fn failed_growth() -> i32 {
    let mut map = new::<i32>();
    let mut key = b"00";
    let mut count = 0;
    while count < 1024 {
        let high = 32 + count / 64;
        let low = 32 + count % 64;
        key[0] = high.to_u8_checked();
        key[1] = low.to_u8_checked();
        let status = try_insert(&mut map, &key, count);
        match status {
            InsertStatus::Inserted => { count = count + 1; },
            InsertStatus::Replaced => { return 40; },
            InsertStatus::InvalidInput(offset) => { return 41; },
            InsertStatus::CapacityOverflow => { return 42; },
            InsertStatus::AllocationFailed => { return 43; },
            InsertStatus::MemoryLimit => { break; },
        }
    }
    if count < 4 || count == 1024 || len(&map) != count { return 44; }
    if unwrap_or(get(&map, &key), -1) != -1 { return 45; }
    let missing = [key[0], key[1]];
    for index in 0..count {
        let high = 32 + index / 64;
        let low = 32 + index % 64;
        key[0] = high.to_u8_checked();
        key[1] = low.to_u8_checked();
        if unwrap_or(get(&map, &key), -1) != index { return 46; }
    }
    let first = b"  ";
    let replaced = try_insert(&mut map, &first, 99);
    match replaced {
        InsertStatus::Replaced => {},
        InsertStatus::Inserted => { return 47; },
        InsertStatus::InvalidInput(offset) => { return 48; },
        InsertStatus::CapacityOverflow => { return 49; },
        InsertStatus::AllocationFailed => { return 50; },
        InsertStatus::MemoryLimit => { return 51; },
    }
    if unwrap_or(remove(&mut map, &first), -1) != 99 { return 52; }
    if !inserted(try_insert(&mut map, &missing, 42)) { return 53; }
    if len(&map) != count || unwrap_or(get(&map, &missing), -1) != 42 { return 54; }
    return 0;
}

fn ordered_read() -> i32 {
    let mut map = new::<i32>();
    let last = b"雪";
    let middle = b"a";
    let first: [u8; 0] = [];
    if !inserted(try_insert(&mut map, &last, 3)) { return 60; }
    if !inserted(try_insert(&mut map, &first, 1)) { return 61; }
    if !inserted(try_insert(&mut map, &middle, 2)) { return 62; }
    let mut buffer = b"....";
    let small = entry_at(&map, 2, &mut buffer[0..2]);
    match small {
        EntryRead::NeedsBytes(needed) => { if needed != 3 { return 63; } },
        EntryRead::OutOfBounds => { return 64; },
        EntryRead::Found(unexpected) => { return 65; },
    }
    if buffer[0] != 46u8 || buffer[1] != 46u8 { return 66; }
    for index in 0..len(&map) {
        let read = entry_at(&map, index, &mut buffer);
        match read {
            EntryRead::Found(item) => {
                if item.value != index + 1 || buffer[3] != 46u8 { return 67; }
                if index == 0 && (item.key_len != 0 || buffer[0] != 46u8) { return 68; }
                if index == 1 && (item.key_len != 1 || buffer[0] != middle[0]) { return 69; }
                if index == 2 {
                    if item.key_len != 3 { return 70; }
                    for at in 0..3 { if buffer[at] != last[at] { return 71; } }
                }
            },
            EntryRead::NeedsBytes(needed) => { return 72; },
            EntryRead::OutOfBounds => { return 73; },
        }
    }
    let absent = entry_at(&map, -1, &mut buffer);
    match absent {
        EntryRead::OutOfBounds => { return 0; },
        EntryRead::Found(unexpected) => { return 74; },
        EntryRead::NeedsBytes(needed) => { return 75; },
    }
}

fn mixed_updates() -> i32 {
    let mut map = new::<i32>();
    let mut expected = [0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0];
    let mut key = b"item-0";
    let mut state = 42;
    let mut count = 0;
    for step in 1..513 {
        state = (state * 79 + 17) % 7919;
        let index = state % 16;
        let byte = 65 + index;
        key[5] = byte.to_u8_checked();
        if state % 3 == 0 {
            if unwrap_or(remove(&mut map, &key), 0) != expected[index] { return 80; }
            if expected[index] != 0 { count = count - 1; }
            expected[index] = 0;
        } else {
            let status = try_insert(&mut map, &key, step);
            match status {
                InsertStatus::Inserted => {
                    if expected[index] != 0 { return 81; }
                    count = count + 1;
                },
                InsertStatus::Replaced => { if expected[index] == 0 { return 82; } },
                InsertStatus::InvalidInput(offset) => { return 83; },
                InsertStatus::CapacityOverflow => { return 84; },
                InsertStatus::AllocationFailed => { return 85; },
                InsertStatus::MemoryLimit => { return 86; },
            }
            expected[index] = step;
        }
        if len(&map) != count || unwrap_or(get(&map, &key), 0) != expected[index] { return 87; }
    }
    for i in 0..16 {
        let suffix = 65 + i;
        key[5] = suffix.to_u8_checked();
        if unwrap_or(get(&map, &key), 0) != expected[i] { return 88; }
    }
    return 0;
}

fn main() -> i32 {
    let mixed = mixed_updates();
    if mixed != 0 { return mixed; }
    let ordered = ordered_read();
    if ordered != 0 { return ordered; }
    let verify = keys();
    if verify != 0 { return verify; }
    let copies = copy_values();
    if copies != 0 { return copies; }
    return failed_growth();
}
