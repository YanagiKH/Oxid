# Trees and graphs

Store nodes in an `Arena<T>` and use a `Handle` for each link. Nodes can
point to one another, including in a cycle. Dropping the arena frees all its
storage at once. A handle does not keep a node alive.

The [tree example](../../examples/typed-arena/src/main.ox) adds a root score
of 1 to two child scores of 20 and 21. Run it from the repository root.

```sh
cd examples/typed-arena
oxid run
oxid test
```

The program prints `42`. The tests also cover cycles and memory limits.

## Use an arena

Add the two libraries to your project's `oxid.toml`. Adjust the paths to match
your project directory.

```toml
[dependencies]
arena = "../../packages/arena"
types = "../../packages/core_types"
```

Create a collection with `new::<Node>()`. Values must be scalars or records
that implement `Copy`. For example, a tree can use the following node type.

```oxid
use crate::arena::Handle;

#[derive(Copy)]
struct Node { score: i32, left: Handle, right: Handle }
```

Use `empty()` for a missing link. Match the result of
`try_insert(&mut tree, node)` to get `Result::Ok(link)` or handle a
`Result::Err(status)` allocation failure. A failed insertion leaves the
collection unchanged.

| Operation | Result |
| --- | --- |
| `get(&tree, link)` | A copy in `Option::Some(node)` or `Option::None` if the link is invalid. |
| `contains(&tree, link)` | Whether the node is still in this arena. |
| `replace(&mut tree, link, node)` | The previous value in `Some`, keeping the link valid. An invalid link returns `None` and changes nothing. |
| `remove(&mut tree, link)` | The removed value in `Some`, or `None` if already absent. |
| `len(&tree)` | The number of live nodes. |
| `same(a, b)` | Whether two handles refer to the same insertion, or both are empty. |
| `clear(&mut tree)` | Removes every node and keeps the allocated capacity. |

Handles survive growth and moves. A removed handle stays invalid even after
its slot is reused. A handle from another arena always fails lookup. Keep
handles within one execution. Use your own persistent IDs when saving data.

Lookup, replacement and removal take constant time. Insertion reuses a free
slot before growing the vector. When traversing a graph with cycles, track
visited nodes or limit the number of steps.
