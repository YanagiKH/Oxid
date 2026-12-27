use alloc::bytes::ByteBuf;
use alloc::bytes::new as bytes;
use alloc::vec::new;
use alloc::vec::try_reserve;
use alloc::vec::push_reserved;
use alloc::vec::truncate;

#[derive(Copy)]
struct Point { x: i32, letter: char, bits: u128, scale: f64 }
struct Detail { valid: bool, point: Point }
struct Entry { data: ByteBuf, detail: Detail, other: Point }

struct Holder<T: Copy> { value: T }

fn replace<T: Copy>(holder: &mut Holder<T>, item: T) -> T {
    let previous = holder.value;
    holder.value = item;
    return previous;
}

fn set(entry: &mut Entry, point: Point) -> () {
    entry.detail.point = point;
    return;
}

fn read(entry: &Entry) -> Point {
    return entry.detail.point;
}

fn main() -> i32 {
    let point = Point { x: 20, letter: '雪', bits: 340282366920938463463374607431768211455u128, scale: 0.5f64 };
    let detail = Detail { valid: true, point: point };
    let mut entry = Entry { data: bytes(), detail: detail, other: point };
    if true {
        let borrowed = &mut entry.other;
        let first = entry.detail.point;
        entry.detail.point = first;
        borrowed.x = 22;
        if first.x != 20 { return -1; }
    }
    let mut entries = new::<Entry>();
    try_reserve(&mut entries, 1);
    push_reserved(&mut entries, entry);
    let mut sum = 0;
    if true {
        let current = &mut entries[0];
        let before = current.detail.point;
        current.detail.point = current.other;
        let mut replacement = current.detail.point;
        if replacement.x != 22 { return -4; }
        replacement.x = 7;
        set(&mut *current, replacement);
        let changed = read(&*current);
        let other = current.other;
        if changed.x != 7 || before.x != 20 || other.x != 22 { return -2; }
        if before.letter != '雪' || before.bits != point.bits || changed.scale != point.scale { return -3; }
        let mut holder = Holder::<Point> { value: before };
        let old = replace::<Point>(&mut holder, other);
        current.other = read(&*current);
        let after = current.other;
        if after.x != 7 { return -5; }
        sum = old.x + holder.value.x;
    }
    truncate(&mut entries, 0);
    return sum;
}
