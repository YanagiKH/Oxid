use alloc::bytes::ByteBuf;
use alloc::bytes::new as new_buffer;
use alloc::bytes::try_push as push_byte;
use alloc::bytes::allocation_id;
use alloc::bytes::take;
use alloc::vec::Vec;
use alloc::vec::GrowStatus;
use alloc::vec::new as new_vector;
use alloc::vec::try_push;
use alloc::vec::len as vector_len;
use alloc::vec::truncate;
use crate::types::option::Option;
use crate::types::result::Result;

/// A link to one insertion in one arena. Moving the arena preserves its links.
#[derive(Copy)]
pub struct Handle {
    owner: i64,
    index: i32,
    serial: i64,
}

#[derive(Copy)]
struct Slot<T: Copy> {
    value: T,
    serial: i64,
    next: i32,
}

pub struct Arena<T: Copy> {
    identity: ByteBuf,
    slots: Vec<Slot<T>>,
    free: i32,
    count: i32,
    serial: i64,
}

pub fn new<T: Copy>() -> Arena<T> {
    return Arena::<T> {
        identity: new_buffer(),
        slots: new_vector::<Slot<T>>(),
        free: -1,
        count: 0,
        serial: 0i64,
    };
}

/// Use this handle for a missing child or the end of a list.
pub fn empty() -> Handle {
    return Handle { owner: 0i64, index: -1, serial: 0i64 };
}

pub fn same(a: Handle, b: Handle) -> bool {
    return a.owner == b.owner && a.index == b.index && a.serial == b.serial;
}

pub fn len<T: Copy>(arena: &Arena<T>) -> i32 {
    return arena.count;
}

pub fn contains<T: Copy>(arena: &Arena<T>, link: Handle) -> bool {
    if link.serial <= 0i64 || link.index < 0 || link.index >= vector_len(&*arena.slots) { return false; }
    if link.owner != allocation_id(&*arena.identity) { return false; }
    let slots = &*arena.slots;
    let slot = slots[link.index];
    return slot.serial == link.serial;
}

pub fn get<T: Copy>(arena: &Arena<T>, link: Handle) -> Option<T> {
    if !contains(&*arena, link) { return Option::<T>::None; }
    let slots = &*arena.slots;
    let Slot { value: selected, serial: stamp, next: next } = slots[link.index];
    return Option::<T>::Some(selected);
}

fn failed_insert(identity: &mut ByteBuf, serial: i64, error: GrowStatus) -> Result<Handle, GrowStatus> {
    if serial == 0i64 {
        let unused = take(&mut *identity);
    }
    return Result::<Handle, GrowStatus>::Err(error);
}

/// Leave existing links valid if an allocation fails.
pub fn try_insert<T: Copy>(arena: &mut Arena<T>, value: T) -> Result<Handle, GrowStatus> {
    if arena.serial == 9223372036854775807i64 {
        return Result::<Handle, GrowStatus>::Err(GrowStatus::CapacityOverflow);
    }
    // Keep a one-byte allocation for the arena's lifetime. The vector itself can grow.
    if arena.serial == 0i64 {
        match push_byte(&mut *arena.identity, 0u8) {
            GrowStatus::Ok => {},
            GrowStatus::CapacityOverflow => { return Result::<Handle, GrowStatus>::Err(GrowStatus::CapacityOverflow); },
            GrowStatus::AllocationFailed => { return Result::<Handle, GrowStatus>::Err(GrowStatus::AllocationFailed); },
            GrowStatus::MemoryLimit => { return Result::<Handle, GrowStatus>::Err(GrowStatus::MemoryLimit); },
        }
    }
    let serial = arena.serial + 1i64;
    let slot = Slot::<T> { value: value, serial: serial, next: -1 };
    let mut index = arena.free;
    if index < 0 {
        index = vector_len(&*arena.slots);
        match try_push(&mut *arena.slots, slot) {
            GrowStatus::Ok => {},
            GrowStatus::CapacityOverflow => { return failed_insert(&mut *arena.identity, arena.serial, GrowStatus::CapacityOverflow); },
            GrowStatus::AllocationFailed => { return failed_insert(&mut *arena.identity, arena.serial, GrowStatus::AllocationFailed); },
            GrowStatus::MemoryLimit => { return failed_insert(&mut *arena.identity, arena.serial, GrowStatus::MemoryLimit); },
        }
    } else {
        let slots = &mut *arena.slots;
        let previous = slots[index];
        arena.free = previous.next;
        slots[index] = slot;
    }
    arena.count = arena.count + 1;
    arena.serial = serial;
    let owner = allocation_id(&*arena.identity);
    return Result::<Handle, GrowStatus>::Ok(Handle { owner: owner, index: index, serial: serial });
}

pub fn replace<T: Copy>(arena: &mut Arena<T>, link: Handle, value: T) -> Option<T> {
    if !contains(&*arena, link) { return Option::<T>::None; }
    let slots = &mut *arena.slots;
    let Slot { value: previous, serial: stamp, next: next } = slots[link.index];
    slots[link.index] = Slot::<T> { value: value, serial: link.serial, next: -1 };
    return Option::<T>::Some(previous);
}

pub fn remove<T: Copy>(arena: &mut Arena<T>, link: Handle) -> Option<T> {
    if !contains(&*arena, link) { return Option::<T>::None; }
    let slots = &mut *arena.slots;
    let Slot { value: previous, serial: stamp, next: next } = slots[link.index];
    slots[link.index] = Slot::<T> { value: previous, serial: 0i64, next: arena.free };
    arena.free = link.index;
    arena.count = arena.count - 1;
    return Option::<T>::Some(previous);
}

/// Keep the capacity and the insertion counter so no old handle becomes valid again.
pub fn clear<T: Copy>(arena: &mut Arena<T>) -> () {
    truncate(&mut *arena.slots, 0);
    arena.count = 0;
    arena.free = -1;
    return;
}
