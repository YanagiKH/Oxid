# UTF-8 text maps

Use `TextMap<T>` for settings, prices and other values indexed by name.
Keys are copied on insertion. Values can be scalars or records that implement
`Copy`.

Add the dependencies to your project's `oxid.toml`, adjusting the paths to
your checkout.

```toml
[dependencies]
maps = "../../packages/text_map"
types = "../../packages/core_types"
```

The [tea price example](../../examples/typed-text-map/src/main.ox) looks up
`b"烏龍茶"` and prints `42`. Run it from the repository root.

```sh
cd examples/typed-text-map
oxid run
oxid test
```

| Operation | Behavior |
|---|---|
| `new::<i32>()` | Create an empty map with integer values. |
| `try_insert(&mut map, &name, price)` | Return `Inserted` for a new key or `Replaced` for an existing key. |
| `get(&map, &name)` | Return a copy of the value as `Option<T>`. |
| `remove(&mut map, &name)` | Return the previous value as `Option<T>` and reclaim the key's storage for reuse. |
| `len(&map)` | Count entries. |
| `entry_at(&map, index, &mut bytes)` | Copy the key into a caller-provided buffer and return its length and value. |
| `clear(&mut map)` | Remove all entries and retain allocated space. |

Keys are case-sensitive and compared by their exact UTF-8 bytes. Empty keys
and embedded zero bytes are valid. An invalid key returns
`InsertStatus::InvalidInput(offset)` with a byte offset on insertion.
Looking up or removing an invalid or missing key returns `Option::None`.

A failed insertion preserves all entries. Check for `CapacityOverflow`,
`MemoryLimit` and `AllocationFailed`. Replacing a value needs no new allocation.

Iterate from `0` to `len(&map)` in UTF-8 byte order. On
`EntryRead::Found(item)`, only the first `item.key_len` bytes belong to the
key. A short buffer returns `NeedsBytes(required)`. An invalid index returns
`OutOfBounds`. Both leave the buffer unchanged.

Lookup uses binary search. Insertion can shift index entries and removal
can also move stored key bytes.
