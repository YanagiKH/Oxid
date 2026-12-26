use crate::boxed::Box;
use crate::boxed::BoxResult;
use crate::boxed::Failure;
use crate::boxed::try_box;
use crate::boxed::into_inner;
use crate::boxed::replace;
use crate::boxed::copy_value;
use crate::boxed::swap;
use alloc::bytes::ByteBuf;
use alloc::bytes::new;
use alloc::bytes::len;
use alloc::bytes::allocation_id;
use alloc::bytes::try_resize;
use alloc::bytes::GrowStatus;

#[derive(Copy)]
struct Point { x: i32, y: i32 }

struct Message { bytes: ByteBuf }

enum Event<T> { Empty, Received(T) }

fn copied(owner: &mut Box<Point>) -> i32 {
    let snapshot = copy_value(&mut *owner);
    return snapshot.x + snapshot.y;
}

fn points() -> i32 {
    let a = try_box(Point { x: 17, y: 25 });
    match a {
        BoxResult::Ready(first) => {
            let mut left = first;
            let b = try_box(Point { x: 3, y: 4 });
            match b {
                BoxResult::Ready(second) => {
                    let mut right = second;
                    let before = copy_value(&mut left);
                    swap(&mut left, &mut right);
                    if before.x != 17 || copied(&mut left) != 7 || copied(&mut right) != 42 { return 1; }
                    let old = replace(&mut right, Point { x: 8, y: 9 });
                    if old.x != 17 || old.y != 25 { return 2; }
                    let moved = right;
                    let last = into_inner(moved);
                    if last.x != 8 || last.y != 9 { return 3; }
                    return 0;
                },
                BoxResult::Failed(failure) => { return 4; },
            }
        },
        BoxResult::Failed(failure) => { return 5; },
    }
}

fn initialized(status: GrowStatus) -> bool {
    match status {
        GrowStatus::Ok => { return true; },
        GrowStatus::MemoryLimit => { return false; },
        GrowStatus::AllocationFailed => { return false; },
        GrowStatus::CapacityOverflow => { return false; },
    }
}

fn messages() -> i32 {
    let mut data = new();
    if !initialized(try_resize(&mut data, 1024, 42u8)) { return 10; }
    let original = allocation_id(&data);
    let boxed = try_box(Event::<Message>::Received(Message { bytes: data }));
    match boxed {
        BoxResult::Ready(value) => {
            let mut owner = value;
            let previous = replace(&mut owner, Event::<Message>::Empty);
            match previous {
                Event::Empty => { return 11; },
                Event::Received(msg) => {
                    let Message { bytes } = msg;
                    if allocation_id(&bytes) != original || len(&bytes) != 1024 { return 12; }
                },
            }
            let last = into_inner(owner);
            match last {
                Event::Empty => { return 0; },
                Event::Received(unused) => { return 13; },
            }
        },
        BoxResult::Failed(failure) => { return 14; },
    }
}

fn recover() -> i32 {
    let mut data = new();
    if !initialized(try_resize(&mut data, 4064, 42u8)) { return 20; }
    let original = allocation_id(&data);
    let boxed = try_box(data);
    match boxed {
        BoxResult::Ready(unexpected) => { return 21; },
        BoxResult::Failed(failure) => {
            let Failure { value, status } = failure;
            if allocation_id(&value) != original || len(&value) != 4064 { return 22; }
            match status {
                GrowStatus::MemoryLimit => { return 0; },
                GrowStatus::Ok => { return 23; },
                GrowStatus::AllocationFailed => { return 24; },
                GrowStatus::CapacityOverflow => { return 25; },
            }
        },
    }
}

fn drop_message() -> bool {
    let mut data = new();
    if !initialized(try_resize(&mut data, 1024, 1u8)) { return false; }
    let result = try_box(Message { bytes: data });
    match result {
        BoxResult::Ready(owner) => { return true; },
        BoxResult::Failed(failure) => { return false; },
    }
}

fn main() -> i32 {
    let copied_values = points();
    if copied_values != 0 { return copied_values; }
    let moved = messages();
    if moved != 0 { return moved; }
    for i in 0..64 {
        if !drop_message() { return 30; }
        let recovered = recover();
        if recovered != 0 { return recovered; }
    }
    return 0;
}
