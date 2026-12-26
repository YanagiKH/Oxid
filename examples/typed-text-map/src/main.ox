use crate::maps::new;
use crate::maps::try_insert;
use crate::maps::get;
use crate::maps::InsertStatus;
use crate::types::option::unwrap_or;

fn main() -> i32 {
    let mut prices = new::<i32>();
    let tea = b"烏龍茶";
    let added = try_insert(&mut prices, &tea, 42);
    match added {
        InsertStatus::Inserted => { return unwrap_or(get(&prices, &tea), 0); },
        InsertStatus::Replaced => { return -1; },
        InsertStatus::InvalidInput(offset) => { return -2; },
        InsertStatus::CapacityOverflow => { return -3; },
        InsertStatus::AllocationFailed => { return -4; },
        InsertStatus::MemoryLimit => { return -5; },
    }
}
