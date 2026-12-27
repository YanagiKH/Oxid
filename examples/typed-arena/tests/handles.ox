use alloc::vec::GrowStatus;
use alloc::bytes::new as make_buffer;
use alloc::bytes::try_resize;
use crate::arena::Arena;
use crate::arena::Handle;
use crate::arena::new;
use crate::arena::empty;
use crate::arena::get;
use crate::arena::same;
use crate::arena::len;
use crate::arena::contains;
use crate::arena::replace;
use crate::arena::remove;
use crate::arena::clear;
use crate::arena::try_insert;
use crate::types::option::Option;
use crate::types::option::unwrap_or;
use crate::types::result::Result;

fn add(arena: &mut Arena<i32>, value: i32) -> Handle {
    match try_insert(&mut *arena, value) {
        Result::Ok(link) => { return link; },
        Result::Err(error) => { return empty(); },
    }
}

fn reuse() -> i32 {
    let mut arena = new::<i32>();
    if contains(&arena, empty()) || len(&arena) != 0 { return 1; }
    let a = add(&mut arena, 7);
    let b = add(&mut arena, 8);
    let c = add(&mut arena, 9);
    if len(&arena) != 3 || same(a, b) || !same(a, a) { return 2; }
    if unwrap_or(replace(&mut arena, b, 42), -1) != 8 { return 3; }
    if unwrap_or(remove(&mut arena, b), -1) != 42 { return 4; }
    if unwrap_or(remove(&mut arena, a), -1) != 7 { return 5; }
    let d = add(&mut arena, 10);
    let e = add(&mut arena, 11);
    if same(a, d) || same(b, e) || contains(&arena, a) || contains(&arena, b) { return 6; }
    if unwrap_or(replace(&mut arena, a, 0), -1) != -1 { return 7; }
    if unwrap_or(remove(&mut arena, b), -1) != -1 || len(&arena) != 3 { return 8; }
    if unwrap_or(get(&arena, d), -1) != 10 || unwrap_or(get(&arena, e), -1) != 11 { return 9; }
    if unwrap_or(get(&arena, c), -1) != 9 || unwrap_or(get(&arena, a), -1) != -1 { return 10; }
    clear(&mut arena);
    if len(&arena) != 0 || contains(&arena, c) { return 11; }
    let fresh = add(&mut arena, 42);
    if same(d, fresh) || contains(&arena, d) || !contains(&arena, fresh) { return 12; }
    clear(&mut arena);
    clear(&mut arena);
    return 0;
}

fn transferred() -> i32 {
    let mut a = new::<i32>();
    let mut b = new::<i32>();
    let first = add(&mut a, 20);
    let second = add(&mut b, 22);
    if same(first, second) || contains(&a, second) || contains(&b, first) { return 20; }
    let mut moved = a;
    if unwrap_or(get(&moved, first), 0) + unwrap_or(get(&b, second), 0) != 42 { return 21; }
    if unwrap_or(remove(&mut moved, second), -1) != -1 || len(&moved) != 1 { return 22; }
    let mut other = new::<i64>();
    match try_insert(&mut other, 5i64) {
        Result::Err(error) => { return 23; },
        Result::Ok(third) => {
            if contains(&other, first) || contains(&b, third) { return 24; }
        },
    }
    return 0;
}

fn dropped() -> Handle {
    let mut owner = new::<i32>();
    return add(&mut owner, 7);
}

fn expired() -> i32 {
    let old = dropped();
    if same(old, empty()) { return 30; }
    for i in 0..128 {
        let mut replacement = new::<i32>();
        let link = add(&mut replacement, i);
        if same(link, old) || contains(&replacement, old) { return 31; }
        if unwrap_or(get(&replacement, link), -1) != i { return 32; }
    }
    return 0;
}

fn first_allocation_failure() -> i32 {
    // With 128 bytes left, the identity fits but the first group of slots does not.
    let mut reserved = make_buffer();
    match try_resize(&mut reserved, 3936, 1u8) {
        GrowStatus::Ok => {},
        GrowStatus::MemoryLimit => { return 60; },
        GrowStatus::CapacityOverflow => { return 61; },
        GrowStatus::AllocationFailed => { return 62; },
    }
    let mut arena = new::<i32>();
    for i in 0..16 {
        match try_insert(&mut arena, i) {
            Result::Ok(link) => { return 63; },
            Result::Err(error) => {
                match error {
                    GrowStatus::MemoryLimit => {},
                    GrowStatus::Ok => { return 64; },
                    GrowStatus::CapacityOverflow => { return 65; },
                    GrowStatus::AllocationFailed => { return 66; },
                }
            },
        }
    }
    if len(&arena) != 0 { return 67; }
    let mut remaining = make_buffer();
    match try_resize(&mut remaining, 96, 1u8) {
        GrowStatus::Ok => {},
        GrowStatus::MemoryLimit => { return 68; },
        GrowStatus::CapacityOverflow => { return 69; },
        GrowStatus::AllocationFailed => { return 70; },
    }
    reserved = make_buffer();
    let link = add(&mut arena, 42);
    if unwrap_or(get(&arena, link), 0) != 42 { return 71; }
    return 0;
}

fn failed_growth() -> i32 {
    let mut arena = new::<i32>();
    let first = add(&mut arena, 42);
    let mut written = 1;
    let mut full = false;
    while written < 4096 && !full {
        match try_insert(&mut arena, written) {
            Result::Ok(link) => {
                if unwrap_or(get(&arena, link), -1) != written { return 40; }
                written = written + 1;
            },
            Result::Err(error) => {
                match error {
                    GrowStatus::MemoryLimit => { full = true; },
                    GrowStatus::Ok => { return 41; },
                    GrowStatus::CapacityOverflow => { return 42; },
                    GrowStatus::AllocationFailed => { return 43; },
                }
            },
        }
    }
    if !full || written < 8 || len(&arena) != written { return 44; }
    if unwrap_or(remove(&mut arena, first), -1) != 42 { return 45; }
    let reused = add(&mut arena, 3);
    if contains(&arena, first) || unwrap_or(get(&arena, reused), -1) != 3 { return 46; }
    if len(&arena) != written { return 47; }
    return 0;
}

#[derive(Copy)]
struct Link { next: Handle, value: i32 }

fn cycle() -> i32 {
    let mut nodes = new::<Link>();
    match try_insert(&mut nodes, Link { next: empty(), value: 7 }) {
        Result::Err(error) => { return 50; },
        Result::Ok(start) => {
            replace(&mut nodes, start, Link { next: start, value: 42 });
            match get(&nodes, start) {
                Option::None => { return 51; },
                Option::Some(item) => {
                    let Link { next, value } = item;
                    if !same(next, start) || value != 42 { return 52; }
                    remove(&mut nodes, start);
                    if contains(&nodes, next) { return 53; }
                },
            }
        },
    }
    return 0;
}

fn main() -> i32 {
    let reused = reuse();
    if reused != 0 { return reused; }
    let moved = transferred();
    if moved != 0 { return moved; }
    let gone = expired();
    if gone != 0 { return gone; }
    let exhausted = failed_growth();
    if exhausted != 0 { return exhausted; }
    let recovered = first_allocation_failure();
    if recovered != 0 { return recovered; }
    return cycle();
}
