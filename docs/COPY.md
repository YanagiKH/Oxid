# Copying records

Use `#[derive(Copy)]` when assigning a record or passing it to a function should
leave the original value available.

```oxid
#[derive(Copy)]
struct Point {
    x: i32,
    y: i32,
}

fn total(point: Point) -> i32 {
    return point.x + point.y;
}

fn main() -> i32 {
    let first = Point { x: 20, y: 1 };
    let second = first;
    return total(first) + total(second);
}
```

The program prints `42`. Each copy has its own fields. Changing one copy leaves
the other unchanged. Records without the attribute keep their move semantics.

Run the [complete example](../examples/copy-records) with a compiler built from
this source tree.

```sh
cd examples/copy-records
oxid run
oxid test
oxid build --profile release
```

A Copy record can contain scalar values and other explicitly declared Copy
records. Generic fields require a `T: Copy` bound. Arrays, enums, references,
byte buffers, files and vectors cannot be fields of a Copy record.

## Read and update a nested record

If a field is a Copy record, you can read, pass or return the field directly.
The surrounding record can own resources and stay in place. For example, use
the `Point` declaration above with this container.

```oxid
struct Cursor { position: Point }

fn move_to(cursor: &mut Cursor, next: Point) -> Point {
    let old = cursor.position;
    cursor.position = next;
    return old;
}
```

Reading `cursor.position` copies its current coordinates. Assigning `next`
updates the cursor and leaves `old` unchanged. The new value must have the
same type as the field.

A shared borrow allows copying. Writing requires a mutable binding or an
exclusive reference. A borrow of another field can stay active. To move a
field that owns a resource, use a complete record pattern.

Copy records can be stored in [`Vec<T>`](VECTORS.md#store-records). Indexed reads
produce independent values, and matching slices borrow the vector's elements.
Arrays of records remain unavailable.

Use a compiler built from this source tree. Published 0.9 binaries do not
support this attribute.
