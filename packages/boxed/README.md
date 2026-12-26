# Boxed values

Use `Box<T>` to keep one value on the heap and move its owner between
functions. You can store numbers, records, enum values, byte buffers or files.

Add the library to your project's `oxid.toml`. Adjust the path to match
the location of your project.

```toml
[dependencies]
boxed = "../../packages/boxed"
```

The [score example](../../examples/typed-box/src/main.ox) starts with 7,
replaces it with 42 and takes the new value out. Run it from the repository root.

```sh
cd examples/typed-box
oxid run
oxid test
```

| Operation | Result |
| --- | --- |
| `try_box(value)` | `BoxResult::Ready(owner)` on success. On failure, `BoxResult::Failed(failure)` contains the original value and the allocation status. |
| `replace(&mut owner, next)` | Stores `next` in the existing allocation and returns the old value. |
| `swap(&mut left, &mut right)` | Exchanges two values of the same type without allocating. |
| `copy_value(&mut owner)` | Returns a copy of a scalar or a record that implements `Copy`. |
| `into_inner(owner)` | Consumes the owner, releases the storage and returns its value. |

Leaving scope releases the box and its contents. A file inside the box
closes with it. To keep using that file, take it out first with `into_inner`.

Each box uses a private vector. The element must have a finite layout.
Nested boxes, recursive structures and values containing another vector of
owned records or enums are unsupported.
