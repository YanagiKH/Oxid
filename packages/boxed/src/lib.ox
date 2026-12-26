use alloc::vec::Vec;
use alloc::vec::new;
use alloc::vec::try_reserve;
use alloc::vec::push_reserved;
use alloc::vec::pop_last;
use alloc::vec::GrowStatus;

struct Slot<T> { value: T }

pub struct Box<T> { storage: Vec<Slot<T>> }

pub struct Failure<T> {
    pub value: T,
    pub status: GrowStatus,
}

pub enum BoxResult<T> {
    Ready(Box<T>),
    Failed(Failure<T>),
}

pub fn try_box<T>(value: T) -> BoxResult<T> {
    let mut storage = new::<Slot<T>>();
    let status = try_reserve(&mut storage, 1);
    match status {
        GrowStatus::Ok => {
            push_reserved(&mut storage, Slot::<T> { value: value });
            return BoxResult::<T>::Ready(Box::<T> { storage: storage });
        },
        GrowStatus::CapacityOverflow => { return BoxResult::<T>::Failed(Failure::<T> { value: value, status: GrowStatus::CapacityOverflow }); },
        GrowStatus::AllocationFailed => { return BoxResult::<T>::Failed(Failure::<T> { value: value, status: GrowStatus::AllocationFailed }); },
        GrowStatus::MemoryLimit => { return BoxResult::<T>::Failed(Failure::<T> { value: value, status: GrowStatus::MemoryLimit }); },
    }
}

pub fn into_inner<T>(owner: Box<T>) -> T {
    let Box { storage } = owner;
    let mut slots = storage;
    let old = pop_last(&mut slots);
    let Slot { value } = old;
    return value;
}

pub fn replace<T>(owner: &mut Box<T>, next: T) -> T {
    let old = pop_last(&mut *owner.storage);
    push_reserved(&mut *owner.storage, Slot::<T> { value: next });
    let Slot { value } = old;
    return value;
}

pub fn copy_value<T: Copy>(owner: &mut Box<T>) -> T {
    let slot = pop_last(&mut *owner.storage);
    let Slot { value } = slot;
    push_reserved(&mut *owner.storage, Slot::<T> { value: value });
    return value;
}

pub fn swap<T>(left: &mut Box<T>, right: &mut Box<T>) -> () {
    let first = pop_last(&mut *left.storage);
    let second = pop_last(&mut *right.storage);
    push_reserved(&mut *left.storage, second);
    push_reserved(&mut *right.storage, first);
    return;
}
