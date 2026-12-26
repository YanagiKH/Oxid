use alloc::vec::Vec;
use alloc::vec::GrowStatus;
use alloc::vec::new as new_vector;
use alloc::vec::len as vector_len;
use alloc::vec::try_extend;
use alloc::vec::try_push;
use alloc::vec::truncate;
use crate::types::option::Option;
use crate::text::validate;
use crate::text::Validation;

#[derive(Copy)]
struct Entry<T: Copy> { start: i32, size: i32, value: T }

/// A map with owned UTF-8 keys and values copied on lookup.
pub struct TextMap<T: Copy> { keys: Vec<u8>, entries: Vec<Entry<T>> }

pub enum InsertStatus {
    Inserted,
    Replaced,
    InvalidInput(i32),
    CapacityOverflow,
    AllocationFailed,
    MemoryLimit,
}

pub fn new<T: Copy>() -> TextMap<T> {
    return TextMap::<T> { keys: new_vector::<u8>(), entries: new_vector::<Entry<T>>() };
}

pub fn len<T: Copy>(map: &TextMap<T>) -> i32 {
    return vector_len(&*map.entries);
}

// Keep the index sorted and append keys in insertion order.
fn compare(bytes: &[u8], start: i32, size: i32, key: &[u8]) -> i32 {
    let mut at = 0;
    while at < size && at < key.len() {
        if bytes[start + at] < key[at] { return -1; }
        if bytes[start + at] > key[at] { return 1; }
        at = at + 1;
    }
    return size - key.len();
}

fn bound<T: Copy>(map: &TextMap<T>, key: &[u8]) -> i32 {
    let entries = &*map.entries;
    let mut low = 0;
    let mut high = vector_len(&*entries);
    while low < high {
        let mid = low + (high - low) / 2;
        let entry = entries[mid];
        if compare(&*map.keys, entry.start, entry.size, &*key) < 0 {
            low = mid + 1;
        } else { high = mid; }
    }
    return low;
}

fn matches<T: Copy>(map: &TextMap<T>, at: i32, key: &[u8]) -> bool {
    if at == len(&*map) { return false; }
    let entries = &*map.entries;
    let entry = entries[at];
    return compare(&*map.keys, entry.start, entry.size, &*key) == 0;
}

pub fn get<T: Copy>(map: &TextMap<T>, key: &[u8]) -> Option<T> {
    let at = bound(&*map, &*key);
    if !matches(&*map, at, &*key) { return Option::<T>::None; }
    let entries = &*map.entries;
    let Entry { start: offset, size: length, value: stored } = entries[at];
    return Option::<T>::Some(stored);
}

fn insert_at<T: Copy>(entries: &mut Vec<Entry<T>>, at: i32, entry: Entry<T>) -> GrowStatus {
    let mut end = vector_len(&*entries);
    let status = try_push(&mut *entries, entry);
    match status {
        GrowStatus::Ok => {},
        GrowStatus::CapacityOverflow => { return GrowStatus::CapacityOverflow; },
        GrowStatus::AllocationFailed => { return GrowStatus::AllocationFailed; },
        GrowStatus::MemoryLimit => { return GrowStatus::MemoryLimit; },
    }
    while end > at {
        entries[end] = entries[end - 1];
        end = end - 1;
    }
    entries[at] = entry;
    return GrowStatus::Ok;
}

/// Copy a validated key or replace its current value without allocating.
pub fn try_insert<T: Copy>(map: &mut TextMap<T>, key: &[u8], value: T) -> InsertStatus {
    let valid = validate(&*key);
    match valid {
        Validation::Invalid(offset) => { return InsertStatus::InvalidInput(offset); },
        Validation::Valid => {},
    }
    let at = bound(&*map, &*key);
    if matches(&*map, at, &*key) {
        let entries = &mut *map.entries;
        let old = entries[at];
        entries[at] = Entry::<T> { start: old.start, size: old.size, value: value };
        return InsertStatus::Replaced;
    }
    let start = vector_len(&*map.keys);
    let extended = try_extend(&mut *map.keys, &*key);
    match extended {
        GrowStatus::Ok => {},
        GrowStatus::CapacityOverflow => { return InsertStatus::CapacityOverflow; },
        GrowStatus::AllocationFailed => { return InsertStatus::AllocationFailed; },
        GrowStatus::MemoryLimit => { return InsertStatus::MemoryLimit; },
    }
    let entry = Entry::<T> { start: start, size: key.len(), value: value };
    let added = insert_at(&mut *map.entries, at, entry);
    match added {
        GrowStatus::Ok => { return InsertStatus::Inserted; },
        GrowStatus::CapacityOverflow => {
            truncate(&mut *map.keys, start);
            return InsertStatus::CapacityOverflow;
        },
        GrowStatus::AllocationFailed => {
            truncate(&mut *map.keys, start);
            return InsertStatus::AllocationFailed;
        },
        GrowStatus::MemoryLimit => {
            truncate(&mut *map.keys, start);
            return InsertStatus::MemoryLimit;
        },
    }
}

fn erase_index<T: Copy>(entries: &mut Vec<Entry<T>>, position: i32) -> Entry<T> {
    let removed = entries[position];
    let length = vector_len(&*entries);
    let mut dest = 0;
    for at in 0..length {
        if at != position {
            let mut entry = entries[at];
            if entry.start > removed.start { entry.start = entry.start - removed.size; }
            entries[dest] = entry;
            dest = dest + 1;
        }
    }
    truncate(&mut *entries, dest);
    return removed;
}

fn erase_bytes(keys: &mut Vec<u8>, start: i32, size: i32) -> () {
    if size == 0 { return; }
    let end = vector_len(&*keys) - size;
    for at in start..end { keys[at] = keys[at + size]; }
    truncate(&mut *keys, end);
    return;
}

pub fn remove<T: Copy>(map: &mut TextMap<T>, key: &[u8]) -> Option<T> {
    let at = bound(&*map, &*key);
    if !matches(&*map, at, &*key) { return Option::<T>::None; }
    let Entry { start, size, value } = erase_index(&mut *map.entries, at);
    erase_bytes(&mut *map.keys, start, size);
    return Option::<T>::Some(value);
}

pub fn clear<T: Copy>(map: &mut TextMap<T>) -> () {
    truncate(&mut *map.entries, 0);
    truncate(&mut *map.keys, 0);
    return;
}

pub struct Item<T: Copy> { pub key_len: i32, pub value: T }

pub enum EntryRead<T: Copy> {
    Found(Item<T>),
    OutOfBounds,
    NeedsBytes(i32),
}

/// Read one item in UTF-8 byte order. A short buffer remains unchanged.
pub fn entry_at<T: Copy>(map: &TextMap<T>, index: i32, output: &mut [u8]) -> EntryRead<T> {
    if index < 0 || index >= len(&*map) { return EntryRead::<T>::OutOfBounds; }
    let entries = &*map.entries;
    let Entry { start, size, value } = entries[index];
    if size > output.len() { return EntryRead::<T>::NeedsBytes(size); }
    let bytes = &*map.keys;
    for at in 0..size { output[at] = bytes[start + at]; }
    return EntryRead::<T>::Found(Item::<T> { key_len: size, value: value });
}
