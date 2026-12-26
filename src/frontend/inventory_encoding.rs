//! The catalog is carried by value in the index. Its first eight bytes keep
//! the logical bit numbers used to rank vector operations. Four bits of the
//! ninth byte are available alongside the nine legacy import combinations.
//! Each group has one dependency and three functions that always install it.
//! There are nine possible states (absent, type alone, seven nonempty subsets).
//! Eight such groups and an argument group with three states fit in 27
//! bits (9^8 * 3), freeing seven slots. Decode three small digits at once.
use super::{Inventory, Item};

const FIRST_EXTENSION: usize = 64 + EXTRA.len();
pub(super) const LOGICAL_BITS: usize = FIRST_EXTENSION + 2;
const _: () = assert!(LOGICAL_BITS - FIRST_EXTENSION <= 4);
type Groups = [[u64; 4]; 3];

const fn group(items: [Item; 4]) -> [u64; 4] {
    let [ty, a, b, c] = items;
    [
        1 << ty.inventory_bit(),
        1 << a.inventory_bit(),
        1 << b.inventory_bit(),
        1 << c.inventory_bit(),
    ]
}
const FIRST: Groups = {
    use Item::*;
    [
        group([ByteBuf, New, Len, Capacity]),
        group([GrowStatus, Reserve, Push, Extend]),
        group([ReadSomeStatus, ReadSome, FileReadSome, ReadVariable]),
    ]
};
const SECOND: Groups = {
    use Item::*;
    [
        group([WriteSomeStatus, WriteSome, FileWriteSome, WriteStderr]),
        group([OpenResult, OpenRead, Create, OpenAppend]),
        group([FileStatus, SyncAll, Close, SeekAbsolute]),
    ]
};
const THIRD: Groups = {
    use super::super::vector::Item as Vector;
    use super::VECTOR_ITEM_START;
    use Item::*;
    [
        group([File, OpenRegularRead, CreateNew, OpenAsync]),
        [
            1 << (VECTOR_ITEM_START + Vector::Vec as usize),
            1 << (VECTOR_ITEM_START + Vector::New as usize),
            1 << (VECTOR_ITEM_START + Vector::Len as usize),
            1 << (VECTOR_ITEM_START + Vector::Capacity as usize),
        ],
        [
            1 << ArgStatus.inventory_bit(),
            1 << ArgBytes.inventory_bit(),
            0,
            0,
        ],
    ]
};

const fn decode<const N: usize>(groups: Groups) -> [u64; N] {
    let mut table = [0; N];
    let mut entry = 0;
    while entry < table.len() {
        let mut index = entry;
        let mut group = 0;
        while group < groups.len() {
            let digit = index % 9;
            if digit != 0 {
                table[entry] |= groups[group][0];
                let mut bit = 0;
                while bit < 3 {
                    if (digit - 1) & (1 << bit) != 0 {
                        table[entry] |= groups[group][bit + 1];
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
static LAST: [u64; 243] = decode(THIRD);
const EXTRA: [usize; 7] = [
    Item::OpenRegularRead.inventory_bit(),
    Item::CreateNew.inventory_bit(),
    Item::OpenAsync.inventory_bit(),
    Item::SeekAbsolute.inventory_bit(),
    Item::OpenAppend.inventory_bit(),
    Item::WriteStderr.inventory_bit(),
    Item::ReadVariable.inventory_bit(),
];
const PACKED: u64 = 0x3ff | (3 << 12) | (0x3ff << 15) | (31 << 26);
const FIXED: u64 = !(PACKED
    | (1 << EXTRA[0])
    | (1 << EXTRA[1])
    | (1 << EXTRA[2])
    | (1 << EXTRA[3])
    | (1 << EXTRA[4])
    | (1 << EXTRA[5])
    | (1 << EXTRA[6]));
const _: () = {
    assert!(
        (decode::<729>(FIRST)[728] | decode::<729>(SECOND)[728] | decode::<243>(THIRD)[242])
            == !FIXED
    );
    assert!(FIXED.count_ones() == 30 && PACKED.count_ones() == 27);
    assert!(LOW.len() * HIGH.len() * LAST.len() <= (1usize << PACKED.count_ones()));
};

fn encode(bits: u64, groups: &Groups) -> u64 {
    let has = |mask: u64| u64::from((bits & mask) != 0);
    let digit = |[dependency, a, b, c]: [u64; 4]| {
        let members = has(a) | (has(b) << 1) | (has(c) << 2);
        debug_assert!(members == 0 || has(dependency) != 0);
        has(dependency) + members
    };
    digit(groups[0]) + 9 * digit(groups[1]) + 81 * digit(groups[2])
}

impl Inventory {
    pub(super) fn from_bits(bits: u128) -> Self {
        debug_assert_eq!(bits >> LOGICAL_BITS, 0);
        let low = bits as u64;
        let code = encode(low, &FIRST) + 729 * (encode(low, &SECOND) + 729 * encode(low, &THIRD));
        let mut packed = (low & FIXED)
            | (code & 0x3ff)
            | (((code >> 10) & 3) << 12)
            | (((code >> 12) & 0x3ff) << 15)
            | ((code >> 22) << 26);
        for (index, slot) in EXTRA.into_iter().enumerate() {
            packed |= ((bits >> (64 + index)) as u64 & 1) << slot;
        }
        let mut encoded = [0; 9];
        encoded[..8].copy_from_slice(&packed.to_le_bytes());
        encoded[8] = (bits >> FIRST_EXTENSION) as u8;
        Self(encoded)
    }

    pub(super) fn bits(self) -> u128 {
        let packed = u64::from_le_bytes(self.0[..8].try_into().unwrap());
        let code = ((packed & 0x3ff)
            | (((packed >> 12) & 3) << 10)
            | (((packed >> 15) & 0x3ff) << 12)
            | (((packed >> 26) & 31) << 22)) as usize;
        let mut bits = u128::from(
            (packed & FIXED)
                | LOW[code % 729]
                | HIGH[(code / 729) % 729]
                | LAST[code / (729 * 729)],
        );
        for (index, slot) in EXTRA.into_iter().enumerate() {
            bits |= u128::from((packed >> slot) & 1) << (64 + index);
        }
        bits | (u128::from(self.0[8]) << FIRST_EXTENSION)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_groups_and_extended_operations_round_trip_independently() {
        for (group, other) in [
            (&LOW[..], HIGH[728] | LAST[242]),
            (&HIGH[..], LOW[728] | LAST[242]),
            (&LAST[..], LOW[728] | HIGH[728]),
        ] {
            for mask in group {
                for extra in 0u128..(1 << (LOGICAL_BITS - 64)) {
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
