//! The catalog is carried by value in the index. Preserve its eight-byte
//! footprint and the logical bit numbers used to rank vector operations.
//! Each group has one dependency and three functions that always install it.
//! There are nine possible states (absent, type alone, seven nonempty subsets).
//! Three groups fit in ten bits, leaving four slots for asynchronous SQLite.
use super::{Inventory, Item};

type Groups = [[Item; 4]; 3];
const FIRST: Groups = {
    use Item::*;
    [
        [ByteBuf, New, Len, Capacity],
        [GrowStatus, Reserve, Push, Extend],
        [ReadSomeStatus, ReadSome, FileReadSome, ReadVariable],
    ]
};
const SECOND: Groups = {
    use Item::*;
    [
        [WriteSomeStatus, WriteSome, FileWriteSome, WriteStderr],
        [OpenResult, OpenRead, Create, OpenAppend],
        [FileStatus, SyncAll, Close, SeekAbsolute],
    ]
};

const fn decode(groups: Groups) -> [u64; 729] {
    let mut table = [0; 729];
    let mut entry = 0;
    while entry < table.len() {
        let mut index = entry;
        let mut group = 0;
        while group < groups.len() {
            let digit = index % 9;
            if digit != 0 {
                table[entry] |= 1 << groups[group][0].inventory_bit();
                let mut bit = 0;
                while bit < 3 {
                    if (digit - 1) & (1 << bit) != 0 {
                        table[entry] |= 1 << groups[group][bit + 1].inventory_bit();
                    }
                    bit += 1;
                }
            }
            index /= 9;
            group += 1;
        }
        entry += 1;
    }
    table
}

static LOW: [u64; 729] = decode(FIRST);
static HIGH: [u64; 729] = decode(SECOND);
const EXTRA: [usize; 4] = [
    Item::SeekAbsolute.inventory_bit(),
    Item::OpenAppend.inventory_bit(),
    Item::WriteStderr.inventory_bit(),
    Item::ReadVariable.inventory_bit(),
];
const FIXED: u64 = !(0x3ff
    | (3 << 12)
    | (255 << 16)
    | (1 << EXTRA[0])
    | (1 << EXTRA[1])
    | (1 << EXTRA[2])
    | (1 << EXTRA[3]));
const _: () = {
    let first = decode(FIRST)[728];
    let second = decode(SECOND)[728];
    assert!(first.count_ones() == 12 && second.count_ones() == 12);
    assert!((first | second) == !FIXED);
    assert!(FIXED.count_ones() == 40);
};

fn encode(bits: u64, groups: Groups) -> u64 {
    let digit = |[dependency, a, b, c]: [Item; 4]| {
        let has = |item: Item| (bits >> item.inventory_bit()) & 1;
        let members = has(a) | (has(b) << 1) | (has(c) << 2);
        debug_assert!(members == 0 || has(dependency) != 0);
        has(dependency) + members
    };
    digit(groups[0]) + 9 * digit(groups[1]) + 81 * digit(groups[2])
}

impl Inventory {
    pub(super) fn from_bits(bits: u128) -> Self {
        debug_assert_eq!(bits >> 68, 0);
        let low = bits as u64;
        let second = encode(low, SECOND);
        let mut packed =
            (low & FIXED) | encode(low, FIRST) | ((second & 3) << 12) | ((second >> 2) << 16);
        for (index, slot) in EXTRA.into_iter().enumerate() {
            packed |= ((bits >> (64 + index)) as u64 & 1) << slot;
        }
        Self(packed.to_le_bytes())
    }

    pub(super) fn bits(self) -> u128 {
        let packed = u64::from_le_bytes(self.0);
        let first = (packed & 0x3ff) as usize;
        let second = (((packed >> 12) & 3) | (((packed >> 16) & 255) << 2)) as usize;
        let mut bits = u128::from((packed & FIXED) | LOW[first] | HIGH[second]);
        for (index, slot) in EXTRA.into_iter().enumerate() {
            bits |= u128::from((packed >> slot) & 1) << (64 + index);
        }
        bits
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_groups_and_async_flags_round_trip_independently() {
        for (group, other) in [(&LOW, HIGH[728]), (&HIGH, LOW[728])] {
            for mask in group {
                for extra in 0u128..16 {
                    for common in [0, other | FIXED] {
                        let bits = u128::from(mask | common) | (extra << 64);
                        let inventory = Inventory::from_bits(bits);
                        assert_eq!(inventory.bits(), bits);
                        assert_eq!(inventory.union(inventory), inventory);
                        let (unpacked, tag) = Inventory::unpack(inventory.pack(8));
                        assert_eq!((unpacked.bits(), tag), (bits, 8));
                    }
                }
            }
        }
    }
}
