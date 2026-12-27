//! Keep the catalog at eight bytes without moving logical item ordinals.
//! In each group a function also imports a required type. For N functions
//! the only states are absent, type alone, and 2^N - 1 nonempty subsets.
//! Nine such digits encode 57 logical bits in 49 bits. The other eight
//! slots hold independent operations above logical bit 63.
use super::{Inventory, Item, SELECTOR_MASK, VECTOR_ITEM_START};

pub(super) const LOGICAL_BITS: usize = 72;
const FIXED: u64 = SELECTOR_MASK | (3 << 38) | (1 << Item::ArgCount.inventory_bit());
const LOW: u64 = (1 << 25) - 1;
const MIDDLE: u64 = ((1 << 12) - 1) << 26;
const HIGH: u64 = ((1 << 12) - 1) << 44;
const EXTRA: u64 = 0xff << 56;

#[derive(Clone, Copy)]
struct Group {
    dependency: u64,
    functions: u64,
}

const fn group(dependency: Item, items: &[Item]) -> Group {
    let mut functions = 0;
    let mut i = 0;
    while i < items.len() {
        functions |= 1 << items[i].inventory_bit();
        i += 1;
    }
    Group {
        dependency: 1 << dependency.inventory_bit(),
        functions,
    }
}

impl Group {
    const fn radix(self) -> usize {
        (1 << self.functions.count_ones()) + 1
    }

    fn digit(self, bits: u64) -> u64 {
        if bits & self.dependency == 0 {
            debug_assert_eq!(bits & self.functions, 0);
            return 0;
        }
        let mut remaining = self.functions;
        let mut code = 1;
        let mut weight = 1;
        while remaining != 0 {
            let slot = remaining.isolate_lowest_one();
            if bits & slot != 0 {
                code += weight;
            }
            weight <<= 1;
            remaining &= remaining - 1;
        }
        code
    }

    const fn decode<const N: usize>(self) -> [u64; N] {
        let mut table = [0; N];
        let mut i = 1;
        while i < N {
            let mut members = i - 1;
            let mut remaining = self.functions;
            table[i] = self.dependency;
            while members != 0 {
                if members & 1 != 0 {
                    table[i] |= remaining.isolate_lowest_one();
                }
                members >>= 1;
                remaining &= remaining - 1;
            }
            i += 1;
        }
        table
    }
}

// The groups partition import slots. Additional dependencies, such as
// OpenResult on ConnectIpv4, are installed by admission before encoding.
const GROUPS: [Group; 9] = {
    use Item::*;
    [
        group(ByteBuf, &[New, Len, Capacity, Truncate, Take, AllocationId]),
        group(GrowStatus, &[Reserve, Push, Extend, Resize]),
        group(
            ReadSomeStatus,
            &[
                ReadSome,
                FileReadSome,
                ReadVariable,
                TryReadSome,
                SqliteQueryI32,
            ],
        ),
        group(WriteSomeStatus, &[WriteSome, FileWriteSome, WriteStderr]),
        group(
            OpenResult,
            &[
                OpenRead,
                Create,
                OpenAppend,
                TryOpenLocked,
                ListenLoopback,
                TryAccept,
                SqliteOpen,
            ],
        ),
        group(
            FileStatus,
            &[
                SyncAll,
                Close,
                SeekAbsolute,
                WaitReadable,
                SqliteExecute,
                EnableTls,
                PollConnect,
            ],
        ),
        group(
            File,
            &[
                OpenRegularRead,
                CreateNew,
                OpenAsync,
                ConnectIpv4,
                ConnectTlsIpv4,
                ConnectTlsHost,
            ],
        ),
        Group {
            dependency: 1 << VECTOR_ITEM_START,
            functions: 0x1ff << (VECTOR_ITEM_START + 1),
        },
        group(ArgStatus, &[ArgBytes]),
    ]
};

const _: () = {
    let mut used = FIXED;
    let mut states = 1u64;
    let mut i = 0;
    while i < GROUPS.len() {
        let group = GROUPS[i];
        assert!(group.dependency & group.functions == 0);
        assert!(used & (group.dependency | group.functions) == 0);
        used |= group.dependency | group.functions;
        states *= group.radix() as u64;
        i += 1;
    }
    assert!(used == u64::MAX);
    assert!(FIXED | LOW | MIDDLE | HIGH | EXTRA == u64::MAX);
    assert!(states <= 1 << (LOW | MIDDLE | HIGH).count_ones());
};

// Decode with constant divisors and no dynamic allocation in name lookup.
macro_rules! expand_digits {
    ($code:ident, $result:ident, $($index:literal),+) => {
        $({
            const GROUP: Group = GROUPS[$index];
            const SIZE: usize = GROUP.radix();
            static TABLE: [u64; SIZE] = GROUP.decode();
            $result |= TABLE[($code % SIZE as u64) as usize];
            $code /= SIZE as u64;
        })+
    };
}

impl Inventory {
    pub(super) fn from_bits(bits: u128) -> Self {
        debug_assert_eq!(bits >> LOGICAL_BITS, 0);
        let low = bits as u64;
        let mut code = 0;
        for group in GROUPS.iter().rev() {
            code = code * group.radix() as u64 + group.digit(low);
        }
        let packed = (low & FIXED)
            | (code & LOW)
            | ((code << 1) & MIDDLE)
            | ((code << 7) & HIGH)
            | (((bits >> 64) as u64) << 56);
        Self(packed.to_le_bytes())
    }

    pub(super) fn bits(self) -> u128 {
        let packed = u64::from_le_bytes(self.0);
        let mut code = (packed & LOW) | ((packed & MIDDLE) >> 1) | ((packed & HIGH) >> 7);
        let mut result = packed & FIXED;
        expand_digits!(code, result, 0, 1, 2, 3, 4, 5, 6, 7, 8);
        debug_assert_eq!(code, 0);
        u128::from(result) | (u128::from(packed & EXTRA) << 8)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_groups_and_extended_operations_round_trip_independently() {
        for group in GROUPS {
            let mut mask = group.functions;
            loop {
                let others = !(group.functions | group.dependency | SELECTOR_MASK);
                for extra in 0u128..256 {
                    for common in [0, others] {
                        let bits = u128::from(mask | group.dependency | common) | (extra << 64);
                        let inventory = Inventory::from_bits(bits);
                        assert_eq!(inventory.bits(), bits);
                        assert_eq!(inventory.union(inventory), inventory);
                        let (unpacked, tag) = Inventory::unpack(inventory.pack(8));
                        assert_eq!((unpacked.bits(), tag), (bits, 8));
                    }
                }
                if mask == 0 {
                    break;
                }
                mask = (mask - 1) & group.functions;
            }
        }
    }
}
