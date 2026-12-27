# Experimental typed checking and reference execution

Source-integration status: experimental. The ownership source subset uses the
production `typed-preview` route. See the
[source qualification ledger](../docs/architecture/owned-source-validation.md)
for the exact source, compiler, target and validation scope. This describes the
current repository, not support in an older released binary.

Status: experimental. Checking is non-executing; explicit file runs retain bounded reference execution. Typed projects may select the hosted execution policy below. A narrower optional [LLVM native compilation preview](native-preview.md) is also available. `typed-preview` is a provisional selector,
not a final language edition or a completed M1/M2 milestone. The scoped design
and review boundaries are recorded in [RFC 0001](../rfcs/0001-typed-preview-check.md),
[RFC 0002](../rfcs/0002-verified-straight-line-oir.md) and
[RFC 0003](../rfcs/0003-boolean-branch-cfg.md) and
[RFC 0004](../rfcs/0004-bounded-reference-execution.md) and
[RFC 0005](../rfcs/0005-exact-i32-literals.md) and
[RFC 0006](../rfcs/0006-checked-i32-arithmetic.md) and
[RFC 0009](../rfcs/0009-scalar-comparisons.md) and
[RFC 0010](../rfcs/0010-boolean-logical-operators.md),
[RFC 0011](../rfcs/0011-mutable-scalar-locals.md) and
[RFC 0012](../rfcs/0012-while-runtime-fuel.md),
[RFC 0013](../rfcs/0013-loop-control.md),
[RFC 0014](../rfcs/0014-owned-structs-call-borrows.md) and
[RFC 0015](../rfcs/0015-bounded-typed-projects.md) and
[RFC 0016](../rfcs/0016-fixed-scalar-arrays.md) and
[RFC 0019](../rfcs/0019-borrowed-scalar-slices.md) and
[RFC 0020](../rfcs/0020-owned-record-composition.md) and
[RFC 0023](../rfcs/0023-bounded-enum-match.md) and
[RFC 0024](../rfcs/0024-bounded-stdin-input.md).

## Command and compatibility boundary

```sh
oxid check input.ox --edition typed-preview
oxid --edition=typed-preview check input.ox --message-format=json
oxid check --edition typed-preview -- --dash-prefixed.ox
oxid run input.ox --edition typed-preview
```

Without an edition option or a manifest edition, commands retain legacy behavior.
Otherwise, commands use the applicable manifest's edition unless an edition is
selected explicitly. File commands discover the manifest above their source;
source-less project commands discover it above the working directory.
`--edition legacy-0.9` explicitly selects the legacy route. Both `--option value`
and `--option=value` work for edition and message format. These two options may
appear before the command, between the command and source, or after the source.
Duplicate, missing, empty, or unknown values fail; they are never ignored.

`--` ends option recognition. Checking requires exactly one source path.
For `run`, a separator after the source starts literal program arguments; use
`run -- SOURCE -- ARGUMENTS` when protecting a dash-prefixed source path.
A typed option after the program separator is an argument, not an edition
selection. Legacy commands retain their existing separator behavior.

There is one deliberate process-argument boundary: all arguments after
`script <name>` belong to that manifest script, so edition-like words there are
passed through. To select an Oxid edition for a script command, place the option
before its name. An explicit typed selection there is rejected before launching
anything. This prevents accidentally consuming an external process's options.

With an explicit source path and edition, the preview supports `check`, `run`,
syntax-only `fmt`, and the separately specified
[native `compile --backend llvm`](native-preview.md). Direct-file invocation,
`ast`, and unsupported operations fail before legacy dispatch. Manifest project
commands follow the project workflow described below. The gate runs before
interpreter construction, preprocessing,
dependency resolution, script execution, cache writes, or artifact generation.
Checking and reference running read the entry and its explicitly declared modules
and create no output/cache files. Native compilation has its own explicit artifact boundary.
Checking never executes; run consumes only the completely verified OIR for the selected source route. It rejects OXBC input and does not fall back to the legacy
parser, dynamic values, macro expander, interpreter, or artifact writer.

`--message-format text|json` is available only with typed preview. Unknown
preview options are rejected. Backend/target/output options are available only
for the native compile route; explicit-file commands reject profile requests.
Manifest edition propagation and local-package typed builds are available through
the experimental [project workflow](../docs/TYPED_PROJECTS.md). Explicitly selected
file commands retain this specification's original argument and entry defaults.
The Linux project route admits local path dependencies under
[RFC 0033](../rfcs/0033-typed-path-dependencies.md); it retains package-local roots,
visibility and nominal identities within one checking session.
[RFC 0034](../rfcs/0034-typed-local-locking.md) adds local dependency input locks
and locked/offline/frozen project commands using retained source bytes.
Native project builds also support [workspaces](../rfcs/0035-typed-workspaces.md),
[object caching](../rfcs/0036-native-object-reuse.md),
[source packages](../rfcs/0038-typed-source-packages.md),
[relative diagnostic paths](../rfcs/0039-reproducible-native-builds.md), and
[`dev`/`release` profiles](../rfcs/0040-native-build-profiles.md).
[`oxid doc`](../rfcs/0063-typed-api-documentation.md) generates public API
documentation using the same manifest, workspace selection, and dependency locks.

[`oxid lsp --stdio`](../rfcs/0065-typed-language-server.md) provides experimental
diagnostics over open editor buffers and document formatting. Its UTF-16 ranges
are separate from the CLI's human diagnostic columns.
Typed Git dependencies require pinned complete commit hashes; see the project
workflow. Registry dependencies remain unimplemented.
An explicit edition option applies to the current invocation; it does not alter
source files or the manifest's default edition.

## 64-bit signed integers

Use `i64` when a signed value needs more than 32 bits:

```text
fn main() -> i64 {
    let bytes = 9007199254740993i64;
    return bytes + 1i64;
}
```

The result is exactly `9007199254740994`. Literals need the `i64` suffix;
unsuffixed literals remain `i32`, with no implicit conversion. Named `i32`
and `u8` values support `.to_i64()`. Use `.to_i32_checked()` or
`.to_u8_checked()` to narrow an `i64`; out-of-range values report E0610.

Arithmetic and comparisons require operands of the same type. Arithmetic
overflow reports E0604; division or remainder by zero reports E0607. Division
truncates toward zero. The minimum value divided by −1, its remainder by −1,
and negating the minimum value also report overflow.

`i64` works in record fields, enum payloads, fixed arrays and borrowed slices.
Indexes and lengths remain `i32`. Result-mode `main() -> i64` prints decimal
text; JSON results use a decimal string to preserve all bits. See the
[complete integer contract](../rfcs/0050-checked-i64-integers.md).

## More integer widths

Use `i8`, `i16`, `u16`, `u32`, `u64`, `isize` or `usize` for smaller signed
values or larger unsigned values. Suffix literals explicitly, such as
`-128i8`, `65535u16` and `18446744073709551615u64`. Named values convert with
methods such as `value.to_u64_checked()`; mixed arithmetic never converts
implicitly. Overflow, division by zero and failed conversions report errors.

`isize` and `usize` are 64 bits on the current execution targets. Array
indexes and lengths remain `i32`. Byte literals such as `255u8` and `u8`
enum payloads support checked arithmetic and result-mode `main() -> u8`.
See [integer types and conversions](../rfcs/0051-checked-integer-widths.md)
and [byte arithmetic](../rfcs/0052-byte-integer-arithmetic.md) for ranges,
results and storage rules.

## 128-bit integers

Use `i128` and `u128` for exact values beyond 64 bits, with explicit suffixes
such as `18446744073709551616u128`. Both support checked arithmetic,
comparisons, calls and aggregate storage. Convert named integers with
`.to_i128_checked()`, `.to_u128_checked()` or another checked integer method.
JSON results use decimal strings. See [128-bit integers](../rfcs/0053-checked-128-bit-integers.md)
for ranges, diagnostics and storage rules.

## Integer bit operations

Integers support `&`, `|`, `^`, `~`, `<<` and `>>`. Masks require matching
operand types; a shift count may use any integer type. Counts outside zero
through the bit width minus one report E0611. Left shift discards high bits;
signed right shift copies the sign bit. See [integer bit operations](../rfcs/0054-integer-bit-operations.md)
for precedence, examples and execution rules.

## Floating-point numbers

Use `f32` or `f64` for IEEE 754 binary floating-point arithmetic. Float
values support `.sqrt()`, preserving the operand width and rounding to nearest,
ties to even. Negative inputs produce the canonical NaN. Signed zeros keep
their signs. Each arithmetic operation rounds to its result width before the
next operation. For example, `a * b + c` rounds the product before adding `c`.
Decimal and scientific literals default to `f64`; write `0.1f32` for single precision.
Operations require matching types. Use `.to_f32()` or `.to_f64()` for an explicit
numeric conversion. You can call these methods, `.sqrt()` and `.to_bits()` on
a variable, field, indexed element, function result, length, conversion result
or parenthesized expression. Each method evaluates its input once. For example,
`values.len().to_f64()` converts a length and `(x * x + y * y).sqrt()` calculates
a distance.

`.to_bits()` and the matching `from_bits` constructor preserve raw representations. `f32::from_bits` takes a `u32`
expression and `f64::from_bits` takes a `u64` expression. For example,
`f32::from_bits(1065353216u32)` gives `1f32`.
Floats support calls and aggregate
storage. JSON result values are decimal strings, including `-0`, `inf` and
`NaN`. See [floating-point numbers](../rfcs/0055-floating-point.md) for rounding,
comparison, conversion and native execution rules.

## Characters

Use `char` for one Unicode scalar, written as `'a'`, `'中'`, `'🦀'` or an
escape such as `'\u{1f980}'`. Characters compare by scalar value and support
calls and aggregate storage. Convert a named integer with `.to_char_checked()`;
invalid Unicode scalar values report E0612. Convert a named character back
with `.to_u32()`. Text results use UTF-8 and JSON results use one-character
strings. See [characters](../rfcs/0056-characters.md) for escapes, storage and
execution rules.

## Integer range loops

`for index in start..end { ... }` accepts matching integer bounds of any
supported integer type. Bounds evaluate left-to-right exactly once, before
iteration; changing an original bound variable in the body does not change
the range. The end is exclusive. An equal or reversed range has no iterations.

The index has the bounds' type, is immutable, and is scoped to the body under
the existing binding-name rules. `break` and `continue` target the nearest loop;
return and all loop transfers retain ordinary ownership cleanup. The implicit
increment cannot overflow: it executes only when the current value is strictly
below the end. Compiler limits and the selected execution policy still apply.
Inclusive ranges, range values and general iterator protocols are unavailable.

## Collection loops

`for item in values { ... }` accepts a named array, slice or vector, including
a record field path, when both length and indexed reads are available. Elements
must be scalars or records implementing `Copy`. A generic slice or vector can
use an element parameter bounded by `Copy`. Bind a temporary collection to
a local before iterating over it.

The loop reads the length once in the enclosing scope. For each index in
ascending order from zero up to that exclusive bound it performs a checked
indexed read and binds the copy to an immutable local scoped to the body.
An empty collection performs no reads. The loop neither consumes the
collection nor keeps an element reference across iterations. Ordinary
move and loan checks apply to the length and each read.

Writes to later elements are visible. Appending cannot increase the iteration
count. Shortening a vector can cause a later read to fail with E0606. Each
iteration has the usual cleanup on fallthrough, `continue`, `break` and
`return`. The innermost loop handles `break` and `continue`.

## Fixed scalar arrays

Explicit typed-preview `check`, `run` and native `compile --backend llvm` accept
move-only scalar arrays, including `[bool; N]`, `[(); N]` and arrays of the
supported integer, floating-point and character types, for decimal lengths 0..1024.
Nonempty literals infer one exact scalar element type and their element count:

```text
fn sum(a: &[i32; 2]) -> i32 { return a[0] + a[1]; }
fn main() -> i32 {
    let mut a: [i32; 2] = [5, 7];
    a[0] = a[0] + 1;
    return sum(&a) + a.len();
}
```

This program returns 15. Equal element type and length identify the same array
type across modules. Whole assignment, by-value calls and returns move the owner;
indexed reads copy scalar snapshots. Writes require a mutable local or exclusive
call-only reference. Borrow parameters use `&[T; N]` or `&mut [T; N]`, with the
same exact-mode borrowing/reborrowing and whole-owner overlap rules as structs.
Even a zero-length or unit array is move-only. `a.len()` also requires a readable,
available owner, so it cannot bypass a move or an active exclusive loan.

A named array local/parameter, or a bounded record-field path ending in a fixed
scalar array, is an index or length base. Signed i32 indexes
are checked at runtime: `0 <= i < N`; negative, upper-bound and every zero-array
index fail with E0606/oir-owned-run, exactly `array index out of bounds`. Skipped
branches do not execute bounds checks. For `a[index] = rhs`, the complete RHS is
evaluated to a scalar snapshot before the index, then one access fuel unit is
charged before checking bounds and storing. Earlier helper effects survive a
later failure. Literal elements execute once, left to right.

The empty literal has one narrow typing context: an explicitly annotated
zero-length local initializer, such as `let a: [i32; 0] = ([]);`. It cannot infer
from a call, return or replacement context. Length spellings may have leading
zeros but not signs, separators, names or expressions. Nested/reference/record
elements, repeated-element syntax, temporary or grouped
index bases, element borrowing/moving and array equality/printing remain
unavailable. Scalar slices may borrow complete arrays or initialized
ranges, as described below; owned unsized values remain unavailable.
Existing source, ownership, runtime fuel and native admission limits
are unchanged; native limits can reject a source-legal large program.

`check` can accept an array-returning `main`; `run` and native compile still
require an original zero-argument bool/i32/unit root main, rejecting other
entries with E0600/E0700. The [three-module sample](../fixtures/typed-array-samples/README.md)
returns 5325. Declared-child loading and native compilation support Linux and macOS
on x86_64 and ARM64 with LLVM 19.1.7; project profiles select O0 or O2. See [RFC 0016](../rfcs/0016-fixed-scalar-arrays.md)
for exact diagnostics, costs and exclusions, and the
[public-route validation](../docs/architecture/fixed-array-public-validation.md)
for actual local evidence. Default/legacy dynamic arrays are unchanged. This is
experimental and does not complete M2 or v1.0.

## Standalone bounded byte storage

[RFC0031](../rfcs/0031-bounded-standalone-byte-storage.md) extends the fixed-array
and call-only slice contract to standalone `[u8; N]`, `&[u8; N]`,
`&mut [u8; N]`, `&[u8]` and `&mut [u8]`, with N=0..1024. This successor is
under independent resource and current-source qualification; it does not extend
the historical validation claims linked above.

A u8 scalar is exactly 0..255. Construct one through an explicitly named i32
local or parameter using `x.to_u8_checked()`; an out-of-range value fails with
E0610. Widen a named byte with `b.to_i32()`. Decimal literals remain i32 even
under byte annotations. Explicit byte literals use the `u8` suffix; byte
arithmetic checks overflow and requires `u8` operands. There is no implicit
coercion. The helper `byte` in the
[pilot](../fixtures/typed-byte-storage/main.ox) is an ordinary declared function.
That pilot moves `[0,127,128,255]` through a helper, mutates index1 through an
exclusive slice, and sums `[0,255,128,255]` through a shared slice to return638.

Nonempty byte literals infer exact u8 elements. Empty literals still require an
explicit zero-length local annotation, for example `let a: [u8;0] = ([]);`.
Arrays remain move-only including N=0; indexes and lengths remain i32. Reads
copy byte snapshots. Exact fixed-array and whole-array slice calls retain
existing whole-owner loans, explicit reborrows and evaluation/fuel order.
An indexed byte must first be bound to a local before widening; `a[i].to_i32()`
is not a supported receiver.

### Byte string literals

`b"Hello, Oxid 👋"` creates a move-only `[u8; 16]`. The adjacent `b` prefix is
required. Raw Unicode text becomes UTF-8 bytes; the length counts decoded bytes,
not characters. `b""` infers `[u8; 0]` without an annotation. Each literal is
limited to 1024 decoded bytes, just like other fixed arrays.

Supported escapes are `\\`, `\"`, `\n`, `\r`, `\t`, `\0`, `\xNN` (exactly two
ASCII hexadecimal digits), and `\u{H}` (one through six ASCII hexadecimal
digits naming a Unicode scalar value). Thus `b"\xFF"` is valid binary data,
while `b"\u{1F44B}"` contains the four UTF-8 bytes for 👋. Raw line breaks,
unknown escapes, surrogate values and values above U+10FFFF are rejected with
E0101; exceeding the decoded length limit gives E0400. These errors precede
native tool execution. Formatting preserves the literal's exact spelling.

Byte strings use existing array moves, indexing, mutable assignments and
array/slice call borrows. Their inferred type must match exactly. They add no
implicit integer conversions, copies, character literals or general `String`
type. Quoted strings without the `b` prefix remain unsupported in this edition.
See [RFC 0047](../rfcs/0047-byte-string-literals.md).

Record fields also admit `u8` and `[u8; N]`, including unused, nested and
imported declarations and N=0, under
[byte record fields](../rfcs/0042-byte-record-fields.md). Named-root byte reads,
writes, array indexing, length and projected array/slice call borrows follow
the existing whole-root ownership rules. Bind a field or indexed byte to a
local before widening it. A direct scalar u8 enum payload remains excluded;
byte arrays and records can be finite enum payloads. There are no element
references or partial field moves. Scalar slice ranges and growable collections
are described below. The original stdin/stdout builtins continue to use i32
arrays/slices; binary I/O accepts byte slices.

Physical standalone byte array storage uses stride/alignment1 and max(1,N)
bytes. Logical width remains max(1,N), preserving all expanded-cell and fuel
charges. Source/reference and native caps are unchanged; a legal N=1024 source
constructor can exceed the narrower native per-function slot cap and be refused
before tools/output. Native project builds support Linux and macOS on x86_64 and ARM64 with LLVM19.1.7 at
O0 and O2.

## Growable vectors

`alloc::vec::Vec<T>` owns a growable collection of one scalar, finite checked
Copy record, finite non-Copy record, or finite enum element type.
The type is affine; moving a vector transfers its allocation, and destruction
releases it. Records and finite enum payloads may contain vectors. `Vec<u8>` is
a distinct type from `alloc::bytes::ByteBuf`.

`new::<T>()` creates an empty vector without allocating. `len` and `capacity`
inspect element counts; `try_reserve` returns `GrowStatus`. For scalar and Copy
elements, `try_push`, `try_extend` and `try_resize` also
return the canonical `GrowStatus` enumeration. Failure preserves the vector's
values, length and capacity. `truncate` shortens without shrinking capacity;
`take` transfers ownership and resets its source to an empty vector. Indices,
lengths and capacity arguments are i32 element counts. Reads and writes require
an initialized element and obey the existing whole-owner loan rules.

Shared or exclusive scalar slices borrow matching arrays, vectors or existing
slices, including half-open ranges. Record slices borrow a vector of the exact
checked Copy record type or a matching existing record slice. Generic slice
parameters with `T: Copy` specialize both scalar and checked record elements.
An indexed record read initializes an independent owned Copy value; a whole
indexed assignment copies a matching value through exclusive authority.

Copy record element payloads contain only initialized scalar leaves in declaration
order, including a Unit sentinel for empty records. Activation padding is
neither read nor copied. Record identity and dense stride come from the checked
nominal declaration and the compiler's read-only native schema catalog. All
leaf and descriptor validation precedes initialized destination writes. The
private vector descriptor and allocation header remain 16 and 48 bytes.
Record validation work is bounded by `(2D+3)*B`, where `D=64` is the maximum
containment depth and `B` is the initialized dense byte count. Pack/unpack
operations pay the corresponding bound over expanded initialized leaves.
No heap or compiler resource ceiling is raised.

Finite non-Copy record elements may contain byte buffers, files, scalar and
Copy vectors, and finite enum payloads. Their API consists of `new`, `len`,
`capacity`, `try_reserve`, `push_reserved`, `pop_last`, `truncate`, and `take`.
`push_reserved(&mut values, value) -> ()` consumes the record and requires
reserved spare capacity. It never allocates; failure to satisfy the capacity
precondition stops execution. `pop_last(&mut values) -> T` removes and returns
the last record and requires a nonempty vector. Both operations preserve the
single ownership of the record and its active resources. `truncate` releases
removed records; `take` moves the allocation and leaves the source with zero
length and capacity. A failed `try_reserve` preserves the existing length,
capacity, records, and any separate incoming record owned by the caller.

A generic struct can own a `Vec<T>` field. When the struct moves, its vector
moves with it. Borrow the field to use it in place, or use a complete record
pattern to take the vector out.

```oxid
use alloc::vec::Vec;
use alloc::vec::len;

struct Store<T> { values: Vec<T> }

fn count<T>(store: &Store<T>) -> i32 {
    return len(&*store.values);
}

fn into_values<T>(store: Store<T>) -> Vec<T> {
    let Store { values } = store;
    return values;
}
```

Finite user-defined enums and built-in status enums use the same eight owned
operations. Enum values move into reserved space and out through `pop_last`.
Only the active variant's payload is initialized, moved, or released. Payloads
may own UTF-8 text, byte buffers, and files. Truncation and destruction release
the active resources exactly once; failed reservation preserves existing values
and any separate incoming value.

Generic functions may borrow `&Vec<T>` and `&mut Vec<T>` or use an outer
`Vec<T>` value as a parameter or result. An unconstrained `T` stays affine while
checking every definition, including an unused one. Moving an owning vector
invalidates its old binding; returning `take(&mut *values)` leaves the borrowed
owner empty. Every call must specialize to an independently checked finite
scalar, Copy record, non-Copy record, or enum element type before execution.
A generic function may construct an empty `new::<T>()` and a generic record
may own a `Vec<T>`. The element can also be a record or enum applied to an
enclosing parameter, such as `Vec<Packet<T>>` or `Vec<Event<T>>`. These
types retain their distinct identities while checking the generic definition.
Executable operations require a concrete, finite element layout. An
unconstrained parameter does not grant permission to copy a value or
borrow a slice. Recursive layouts, vectors of vectors and owning vector
elements that themselves contain owning vectors are rejected.

The `owned_vec` package implements recoverable insertion and removal using
these operations. Its `try_push` returns the incoming value and `GrowStatus`
in a `PushFailure<T>` on failed growth without changing the vector. Its `pop`
returns `PopResult<T>` with `Empty` and `Value(T)` variants. Its `transfer`,
`detach` and `discard` functions move, detach and release vector owners without
allocating. They do not change the builtin growth preconditions.

Non-Copy record and enum vectors do not provide indexing, slices, or element
references. `alloc::vec::try_push`, `try_extend`, and `try_resize` do not accept their element
types. Nested vectors of owned records or enums, recursive element
types, arrays of records, individual element references, and stored or returned
references remain unavailable. The vector API and examples are documented in
[Growable vectors](../docs/VECTORS.md).

## Growable byte buffers and partial binary I/O

[Growable byte buffers](../rfcs/0043-growable-byte-buffers.md) add the move-only
`alloc::bytes::ByteBuf` type, including record fields and enum payloads. Its
functions create, inspect, reserve, append, extend, resize and truncate initialized
bytes. Growth reports `GrowStatus`; failure preserves the previous value.
Lengths remain checked i32 values, byte conversions remain explicit, and the
normalized live allocation limit is 16 MiB, including allocation headers and
the old-plus-new growth peak.

[`alloc::bytes::take(&mut ByteBuf) -> ByteBuf`](../rfcs/0046-owned-buffer-transfer.md)
transfers the buffer's allocation, length and capacity to its result, leaving
the source empty and reusable. It does not copy bytes or allocate, even when
the live-memory limit is reached. It requires an exclusive borrow and retains
the existing rules for overlapping borrows and whole-value moves.

`alloc::bytes::allocation_id(&ByteBuf) -> i64` returns an allocation ID for
equality comparisons within one execution, or zero if the buffer has no
allocation. A move, including `take`, retains the ID. In-place updates retain
it as well. A successful reallocation receives a fresh ID. Released IDs are
never reused during the execution.

Byte slice arguments admit `&buffer[start..end]` and
`&mut buffer[start..end]`, including byte arrays, named record fields and
explicitly dereferenced parameters. Endpoints evaluate once in source order
and must satisfy `0 <= start <= end <= len`. Views retain whole-root loans and
cannot escape, be stored or resize the owner. Resource moves transfer ownership;
normal scope cleanup releases initialized owners. Replacement validates the
incoming value before releasing the previous one.

`std::io::read_some` and `write_some` accept byte slices in process entry mode
on Linux and macOS x86_64/ARM64. They expose partial progress, EOF and immediate errno without
retrying. Their distinct `ReadSomeStatus` and `WriteSomeStatus` enums preserve
the existing bounded `ReadStatus`/`WriteStatus` identities. Immediate result
delivery is admitted before transport; later user failures preserve completed
external effects. The [byte reversal application](../apps/byte-reverse/README.md)
shows workspace packages, growth and partial I/O together.

## Native files

Use `std::fs::open_read` and `create` on Linux and macOS x86_64/ARM64, or
in Windows MSVC x64 result programs. Both operations return an
`OpenResult` with `Opened(File)`, `Error(errno)`, `MemoryLimit` or
`AllocationFailed`. A `File` is move-only and closes automatically when its
owner leaves scope. On Windows, pass paths as UTF-8 bytes. File input and
output preserve every byte.

`std::fs::create_new(&path)` uses the same `OpenResult`. The operating system
checks that the path is unused and creates it in one operation. An existing
file returns `Error(17)` with its contents intact. A successful call returns
an owned file for writing.

`std::fs::try_open_locked(&path)` opens or creates a regular file for
reading and writing without truncation. It checks the opened file and makes
one nonblocking exclusive lock attempt. A successful `OpenResult::Opened`
owns the lock with the file. Moving the file transfers the lock. Explicit
close, drop and process exit release it. Contention returns `Error(11)`.
On failure the caller receives no handle, but a newly created file may remain.

Linux and macOS use advisory `flock` locks. Windows uses `LockFile` over the
whole file, which can also prevent ordinary reads and writes through other
handles. Filesystem support varies, particularly on network mounts. The
nonblocking guarantee applies to the lock attempt. Opening a path and
accessing storage can still take time.

`std::fs::read_some(&mut file, &mut bytes)` and
`std::fs::write_some(&mut file, &bytes)` use the existing partial I/O status
enums from `std::io`. They expose partial progress, EOF and immediate errors;
callers choose how to continue. `sync_all` and `close` return `FileStatus::Ok`
or `FileStatus::Error(errno)`. Closing an already closed handle succeeds;
other operations on it return `Error(9)`.

`std::fs::open_async(&path)` opens a regular file synchronously and starts
a background reader before returning `OpenResult::Opened(file)`. Each
execution can have up to eight such files open. Opening a ninth file or
failing to start a worker returns `OpenResult::Error(11)`. The live heap
charge is 16,672 bytes per file, including a 16 KiB block. OS thread stacks
and runtime scheduling resources are outside the language heap limit.

`std::fs::try_read_some(&mut file, &mut bytes)` checks an asynchronous file
without waiting for I/O. `ReadSomeStatus::Error(11)` means no result is
available yet. `read_some` waits for a result from the same cursor. With an
empty destination both operations return `Data(0)` without consuming input.
With a nonempty destination, `Data(n)` overwrites just the first `n` bytes.
Unread bytes stay available in order. Consuming the last byte of a block
allows the worker to start the next read. EOF and read errors persist until
close. An OS read error numbered 11 is reported as 5 to distinguish it from
a pending read. Errors and EOF leave the destination unchanged.

`std::fs::wait_readable(&mut file, milliseconds)` waits for a read result
without consuming it. The timeout is a nonnegative `i32` in milliseconds.
Zero checks once. `FileStatus::Ok` means that the next `read_some` can
return bytes, EOF or an error immediately. A timeout returns `Error(11)`
and leaves the read in progress. An ordinary file or a negative timeout
returns `Error(22)`. A closed file returns `Error(9)`.

Only the worker advances the file cursor. Writing, syncing or seeking on
this handle returns `Error(9)`. Polling an ordinary open file returns
`Error(22)`. The worker has no access to the caller's buffer. A move
transfers ownership of the reader. Closing, leaving scope or terminating
execution discards unread data and stops further reads. Cleanup waits for an
outstanding OS read to return before releasing the file. This wait has no
time limit.

`std::fs::seek_absolute(&mut file, offset)` accepts a nonnegative `i64`
byte offset from the start of the file and returns `FileStatus`. It makes one
OS attempt without reading skipped bytes or changing the file's length.
Negative offsets return `Error(22)` without an OS attempt; nonseekable files
and interrupted calls report the OS error without retrying. Seeking beyond EOF
is permitted when the OS supports it; later reads observe EOF. See
[absolute seeking](../rfcs/0073-seekable-streaming-datasets.md) and the
[streaming reader](../apps/streaming-training/reader/README.md) for examples.

Paths are byte slices of at most 4095 bytes. NUL is rejected before opening or
truncating a file. `create` truncates an existing file. Both entry modes support
files, with signal setup before source effects. See
[native file ownership and I/O](../rfcs/0048-native-file-io.md) for the API and
error contracts.

## Outbound TCP

`std::net::connect_ipv4(address: &[u8])` starts a nonblocking connection
and returns `std::fs::OpenResult`. The address contains four decimal IPv4
octets (0 through 255) separated by dots, a colon, and a decimal port
(1 through 65535). Leading zeros in multi-digit fields, hostnames, whitespace
and embedded NULs are invalid. Invalid input returns error 22. As with file
paths, 4096 bytes or more return the host's filename-too-long error.
The call reserves the return value and a 48-byte endpoint before opening
the socket. A failed open releases the endpoint.

`Opened` owns a move-only `File`. Call `std::net::poll_connect(&mut file)`
to check the connection without waiting. It returns `FileStatus::Ok` on
success or `FileStatus::Error(11)` while pending. Other errors report
the host failure. A successful or failed connection attempt keeps its
final result across repeated polls. Polling a listener, accepted stream,
or unrelated resource returns error 22. Polling a closed handle returns
error 9.

Until connected, read, write and readiness operations return the pending
or failed status. Connected streams use the same transfer and EOF rules
as [accepted TCP streams](#loopback-tcp). Closing or dropping a pending
handle cancels the attempt. The plain TCP client performs no name resolution
or encryption.

### TLS clients on Linux

`std::net::connect_tls_ipv4(address: &[u8])` accepts the same numeric address
and returns the same result type. It requires OpenSSL 3 on Linux. An
unavailable TLS adapter returns error 38. Trust store setup can perform
local file I/O. The TCP connection and TLS handshake are nonblocking.

`std::net::connect_tls_host(address: &[u8])` takes an ASCII DNS name and
port, such as `b"api.example.com:443"`. The name is at most 253 bytes with
1 to 63 bytes per label. Each label contains letters, digits or internal
hyphens. The final label must contain a letter. Numeric addresses, trailing
dots and ports outside 1 to 65535 or with leading zeroes return error 22.
The system resolver runs synchronously and Oxid selects the first IPv4
address. A name with no IPv4 result returns error 2. A temporary resolver
failure returns error 11 from open and leaves no file to poll.

`std::net::connect_tls_host_async(address: &[u8])` validates the same input
and sets up trust on the calling thread. A background worker resolves a
copy of the name. Only a call to `poll_connect` can start TCP after lookup.
The caller may discard the address immediately. Before completion,
`poll_connect` returns 11. A missing IPv4 result gives 2 and temporary name
resolution failure gives 113. Polling again returns the same final result.
Closing or dropping the file releases its socket and cancels the connection
without waiting for the system resolver. No connection can start after close.

Each runtime allows eight outstanding lookups. Opening a ninth returns 11
without a file. A lookup releases its slot when the resolver has returned
and the result is consumed or the handle is closed, whichever happens last.

The client requires TLS 1.2 or later. It verifies the peer's certificate
chain against the OpenSSL default trust paths. Numeric connections require a
matching IP subject alternative name and send no server name indication (SNI).
Named connections send the lowercase name as SNI and require a matching DNS
subject alternative name. A certificate common name alone, a partial-label
wildcard or an IP entry matching the resolved address cannot authorize a name.
`poll_connect` returns error 11 until both TCP and TLS are ready. A failed
handshake, invalid certificate or address mismatch returns error 71.
The stream never falls back to plaintext. Before successful authentication
no application bytes can be sent or received. For a pending transfer retry
the same bytes.

## Loopback TCP

`std::net::listen_loopback(port: i32)` binds a nonblocking TCP listener to
IPv4 address `127.0.0.1` on the given host port. Values outside 1 through
65535 return `OpenResult::Error(22)`. `std::net::try_accept(&mut listener)`
takes one queued connection without waiting. Both operations return
`std::fs::OpenResult`. The `Opened` variant owns a move-only `std::fs::File`.
A listener and each accepted connection have independent lifetimes.

Each live endpoint costs 48 bytes against the language heap. The operating
system manages socket buffers separately. Storage and return costs are
reserved before binding or accepting. A failed storage reservation leaves
pending connections queued. Closing or dropping the handle releases its
socket. Accepted streams remain usable after closing the listener.

`std::fs::wait_readable` waits for a connection on a listener and for data,
EOF or a socket error on a stream. Zero polls once. A negative timeout
returns error 22. Readiness is a hint and can change before the next call.
`read_some`, `try_read_some` and `write_some` on a stream each perform at
most one nonblocking transfer. A successful short transfer only consumes
the reported bytes. A nonempty read that receives zero bytes reports EOF.
An empty buffer transfers zero bytes without observing EOF.

Error 11 reports a timeout or an operation that would block. Error 4
reports interruption. Accepting on a stream or ordinary file, reading
a listener or writing a listener returns error 22. Using a closed
endpoint, seeking or syncing a socket returns error 9. Other socket
errors use the host's error numbers. TCP provides no encryption,
authentication or message framing.

### TLS listeners

On Linux, `std::net::enable_tls(listener: &mut File, identity: &[u8])`
returns `std::fs::FileStatus`. The byte slice names a PEM file with the
certificate chain and a matching unencrypted private key. The path must
contain 1 through 4095 bytes and no NUL. OpenSSL 3 headers must be available
when building the interpreter or native program, and `libssl.so.3` must be
available when enabling TLS. Unavailable TLS support returns error 38.
A non-listener, a repeated setup or an invalid identity returns error 22
on supported hosts. A failed call leaves the listener's current mode intact.

After success, every subsequent accept creates a TLS server session with
a minimum protocol version of TLS 1.2. Earlier connections keep their
original mode. A session retains its context even after the listener closes.
OpenSSL manages its own memory outside the language heap.

Reads and writes drive the handshake without blocking. Error 11 may mean
that either direction needs more progress. Retry a pending write with the
same bytes and length. Readiness includes decrypted bytes buffered by
OpenSSL. A received TLS close notification yields EOF. A protocol failure
returns a stream error. Release the failed stream. Closing a live session
attempts a close notification without waiting for the peer's reply.

## SQLite connections

On Linux, `std::sqlite::open(path: &[u8])` returns `std::fs::OpenResult`.
A successful call owns a move-only `File` that holds one SQLite connection.
The path is a nonempty filename or `:memory:`. An embedded NUL or a path
longer than 4095 bytes is an error. Opening a missing file creates it.
Opening a database requires SQLite 3.31 or later, with headers at compilation
and `libsqlite3.so.0` at runtime. Unavailable support returns error 38.

A live connection costs 40 bytes against the language heap. SQLite manages
its own memory. Byte I/O, readiness, seek and file sync return error 9.
Closing or dropping a connection rolls back any uncommitted transaction.

- `std::sqlite::execute(database: &mut File, sql: &[u8])` returns
  `std::fs::FileStatus`. The statement must have no result columns.
- `std::sqlite::query_i32(database: &mut File, sql: &[u8])` takes a read-only
  statement with one column. It returns `std::io::ReadSomeStatus::Data(n)`
  for one signed 32-bit integer or `Eof` for no rows.

These two calls compile, run and finalize one statement synchronously. Use
trusted SQL only. Statements cannot contain a NUL, a second statement
or unbound parameters. The maximum length is 65536 bytes. The progress
handler requests cancellation after 2000 callbacks at intervals of about
1000 virtual machine instructions. There is no wall-clock time guarantee.

SQLite failures report primary result codes. Busy or locked returns 5 or 6.
A second row returns 18, a column or type mismatch returns 20 and an
out-of-range integer returns 25. Calls on a closed handle return error 9.
Calling a database operation on a different kind of file returns 22.

### Background statements

On Linux with a thread-safe build of SQLite, each connection can run one
statement at a time on a dedicated worker. The first submission starts the
worker. Reusing that connection reuses the worker. A process can have up to
eight such connections. Each worker uses a system thread and a private
65536-byte SQL buffer outside the language heap. A connection opened for
synchronous use needs no worker.

- `std::sqlite::start_execute(database: &mut File, sql: &[u8])` and
  `std::sqlite::start_query_i32(database: &mut File, sql: &[u8])` return
  `FileStatus`. Success means the worker owns a copy of the statement.
  The same SQL limits and result rules apply as for the synchronous calls.
  Error -2 means all eight workers are in use.
- `std::sqlite::poll(database: &mut File)` returns `ReadSomeStatus`.
  `Error(-1)` means the result is pending. `Data(n)` returns the signed
  integer, including negative values. `Eof` means a successful execution
  without a row. Any other error reports a failed statement. A terminal
  result is consumed once. A new statement or a synchronous call before
  collection returns error 21. Polling an idle connection also returns 21.
- `std::sqlite::cancel(database: &mut File)` returns `FileStatus`. An idle
  connection returns error 21. Otherwise cancellation is requested and the
  result must still be collected. An interrupted statement reports error 9.
  A statement that finished first retains its result. Cancellation cannot
  undo a completed commit. SQLite may roll back a transaction on interruption.
- Closing or dropping the handle requests cancellation, waits for the worker
  to stop, releases its slot and closes the database. An outstanding result
  is discarded. A blocked operating system call can delay shutdown.

## Scalar native libraries

`oxid --edition typed-preview library --export crate::NAME --output NEW_DIRECTORY SOURCE`
builds a shared library on Linux or macOS x86_64/ARM64 and Windows MSVC x64.
For a library project, omit the source path. Workspace builds select the
library with `--package`. Both forms accept a public `crate::` path through
public modules. The export must take only `i32` parameters and return `i32`
or `bool`. The generated header declares a status-returning C function.
The default interface writes to caller-owned output storage only on success.
With `--callback`, `oxid_library_visit_v1` takes a C callback and a borrowed
context pointer following the source arguments. On success it invokes the
callback exactly once on the calling thread with the context and an `int32_t`
result (Boolean values are 0 and 1). A null callback returns status 4 before
evaluation. Errors never invoke the callback. No pointers are retained.
Every invocation owns its bounded execution allowance, including reentrant
calls from a callback. The allowance covers Oxid code only.

With `--host-function crate::PATH`, the selected function must be public,
reachable from the export through direct calls and distinct from the export.
It must take one `i32` and return `i32`. Its body is still checked. For this
library, every call to that function invokes the caller's lookup on the
calling thread. A branch that skips the call also skips the lookup.

`oxid_library_host_v1` takes the export's arguments, the lookup function,
an optional context and an aligned `int32_t *` result location, in order.
A null function, a null result or a misaligned result returns 4 before
evaluation. The lookup receives the context, the argument and a temporary
`int32_t *`. It must write a value and return zero to succeed. A nonzero
return aborts the invocation with status 5. Only success publishes the final
result, with Boolean results encoded as 0 or 1. Side effects of previous
lookups persist on failure. No pointers may be retained across their calls.
Host code must handle its own time limits, synchronization and exceptions.

The delivery options `--host-function`, `--callback`, `--batch` and
`--owned-batch` are mutually exclusive. In either batch mode each input
row contains one `i32` per parameter, in declaration order. A batch shares
one execution allowance. Rows run in order until completion or the first
error. A Boolean result is represented as an `i32` containing 0 or 1.

With `--batch`, the caller supplies the output array. A non-null completion
function receives the final status and the number of initialized rows.
With `--owned-batch`, the caller supplies an empty owner and paired allocation
and deallocation callbacks. Only complete results are published. If any
row fails, the library releases the allocated storage and leaves the owner
empty. On success the caller can read the array until calling
`oxid_library_release_v1`. Release empties the owner before returning storage
to its allocator. Empty owners can be released repeatedly.

Helpers support `bool`, `i32`, unit, conditions, loops and direct calls; all loaded
declarations are checked, including unused functions. Owned values, references,
I/O, generics and recursion are excluded. Dev and release profiles retain the
same checks. A complete new library/header/metadata directory is published only
on success, and an existing destination is never replaced. See the
[C, Rust and Python examples](../docs/NATIVE_LIBRARIES.md) and
[ABI contract](../rfcs/0074-scalar-native-libraries.md).

## Program arguments

`std::env::arg_count()` includes the executable at index 0 on Linux and macOS
x86_64/ARM64 and Windows MSVC x64.
`std::env::arg_bytes(index, &mut bytes)` returns `ArgStatus::Copied(length)`,
`TooSmall(required)`, `Missing` or `TooLong`. Linux and macOS preserve raw OS
bytes. Windows encodes arguments in UTF-8 and replaces unpaired UTF-16
surrogates with `U+FFFD`. Empty arguments return `Copied(0)`. Only a successful
copy modifies the destination prefix. User arguments start at index 1 in both
reference and native execution.

Pass them with `oxid run -- ARGUMENTS`, or `oxid run SOURCE --edition=typed-preview
-- ARGUMENTS`. Native executables accept arguments directly. See the
[program argument contract](../rfcs/0049-program-arguments.md).

## Bounded owned record composition

[RFC 0020](../rfcs/0020-owned-record-composition.md) permits record fields to hold
bool/i32/unit, another nominal record, or a fixed bool/i32/unit array.
[Byte fields](../rfcs/0042-byte-record-fields.md) add u8 scalars and arrays to
that same contract. Fields also support the other scalar types described above,
finite enums and the supported owned resources. Forward type
references are allowed, but by-value containment must be acyclic even in unused
declarations. Records remain nominal and move-only unless explicitly declared
`#[derive(Copy)]` as described below. Containment and named-root
field paths are bounded to 64 levels, with the existing byte and work ceilings.

```text
struct Meta { completed: i32 }
struct Batch { meta: Meta, samples: [i32; 3] }
fn relay(b: Batch) -> Batch { return b; }
fn bump(b: &mut Batch) -> () {
    let mut i = 0;
    while i < b.samples.len() {
        b.samples[i] = b.samples[i] + 1;
        b.meta.completed = b.meta.completed + 1;
        i = i + 1;
    }
    return;
}
fn main() -> i32 {
    let m = Meta { completed: 0 };
    let a = [1, 2, 3];
    let mut b = relay(Batch { meta: m, samples: a });
    bump(&mut b);
    return b.meta.completed * 100 + b.samples[0] * 10 + b.samples[2];
}
```

The result is 324. Each initializer runs once in written order, independent of
field layout order. Moving an earlier child makes its source unavailable to
later initializer expressions. Constructors require every field exactly once;
only the completed outer record becomes available. For an empty array field,
move an explicitly annotated zero-length local; `field: []` does not infer a type.

A named root supports reads of scalars and Copy records, writes to fields,
indexing a contained fixed scalar array and calling its `len()`.
Visibility is checked at every intermediate and final
field. The root must remain available. A helper may borrow a whole record or a
record field; active field loans permit access to different fields under the
[field borrowing rules](../rfcs/0067-disjoint-field-borrows.md). Whole-record
access retains the existing parent-suspension rules.

A field assignment replaces a complete value of the declared field type.
Evaluate the right-hand side once, then require a live mutable root or an
exclusive reference and reject any overlapping loan. A non-Copy value moves
into the field. Validate the incoming value before releasing the previous
contents, including any resources in the active enum payload or vector
elements. The root remains initialized. A loan of a disjoint field stays
valid. A write cannot restore a moved root.

Reading a non-Copy field by value moves that field out of its owner.
The [partial move rules](#partial-record-moves) apply. A reference only
permits reads by value of scalars and checked Copy fields.

Call-only field and contained-array slice borrows retain the outer owner's
lifetime and cleanup authority. Partial initialization, arrays of records,
nested arrays, stored references and temporary/grouped path roots remain
excluded. Subobjects never gain independent ownership or loan authority.

Whole-value work is charged by recursive width: scalar 1, array max(1,N), and
record max(1,sum of field widths); padded storage bytes are bounded separately.
Scalar leaf accesses retain their existing fuel charge. Indexed writes evaluate
RHS then index, charge fuel, check signed bounds, and finally store. Earlier
moves/helper effects survive a later failure. Reference and native consumers
transfer initialized leaves and empty sentinels without copying padding.

## Copy records

Place `#[derive(Copy)]` immediately before a struct declaration to permit
copying its complete value through assignments, arguments, returns and record
patterns. Each copy owns independent fields; the original remains available.
See the [Copy guide](../docs/COPY.md) for a complete example.

Every field must be a scalar or another explicitly marked Copy record. A generic
field requires a `Copy` bound, and each concrete application must satisfy that
bound. Empty records are allowed. By-value cycles, arrays, enums, references,
vectors, byte buffers and files are not allowed in Copy records. An unmarked
record stays affine even if all its fields are scalars. Nominal identities must
match exactly; matching field layouts do not make distinct records compatible.

A shared borrow permits copying; an active exclusive borrow prevents it.
Copies preserve the source's ownership generation and existing shared borrows.
Execution validates all initialized fields and the destination state before
writing any destination field. Record padding is neither read nor copied.
Bounded reference execution charges `1 + 2w` before the operation, where `w`
is the recursive initialized-cell width; insufficient fuel leaves both values
unchanged.

A named path ending in a checked Copy record produces a complete independent
value, including when its parent is affine. The path may start at a binding,
a reference parameter or a local borrow. Reading the field preserves every
parent and requires read permission for the selected path. Assignment
evaluates the right side first. It requires the same nominal type, an available
parent and write permission over the path. It preserves disjoint loans and
cannot initialize a moved parent. In both cases `w` counts only the selected
record. The field operation preserves the lifetime of the enclosing owner.

Finite checked Copy records can be vector and borrowed-slice elements.
Arrays of records, references to elements of Copy vectors, user-defined
traits and general `Clone` remain unavailable.

## Call-only projected array slices

Record fields can also be borrowed by their exact record type with
`&value.field`, `&mut value.field`, and explicit parameter reborrows such as
`&mut *parameter.field`. Nested paths keep the outer owner alive, but distinct
field paths may be borrowed together. Equal paths and parent/child paths
overlap; a whole-record borrow overlaps every field.
See [borrowing record fields](../rfcs/0057-record-field-borrows.md).

[RFC 0022](../rfcs/0022-projected-array-slices.md) permits `sum(&batch.samples)`
and `bump(&mut batch.samples)` when the bounded named-root field path ends in a
fixed scalar array and the formal is exactly the matching shared/exclusive
scalar slice. Paths may contain up to 64 fields and visibility is checked at each
hop. Length zero works through an explicitly typed empty-array initializer.

`&*p.samples` and `&mut *p.samples` explicitly reborrow an array field through a
whole-record reference parameter. This restricted argument grammar parses the
star as explicit reference forwarding and the remaining dotted path as the
field selection. It does not accept `*p.samples` as an ordinary expression,
`&(*p).samples`, or `&(p.samples)`, and changes no general unary precedence.
Existing `&*p` reborrowing remains unchanged.

A view exposes only the selected complete array, while its loan covers the
entire root record. Different fields therefore still conflict for exclusive
borrows; shared/shared loans may coexist. Parent permissions restore on return.
Array views cannot escape, grant field ownership, borrow scalar fields,
supply an exact fixed-array formal, or enable element references. Scalar views
also support `start..end` arguments, including projected arrays. For a local
range on a field, [name the field first](#local-slice-bindings).

Runtime and native consumers preserve field offsets, actual lengths, argument
staging, RHS/index/fuel/bounds/store order and neighboring fields. Retained view
metadata is charged against unchanged resource ceilings. This experimental
extension has separate local tests; predecessor qualification artifacts and
other-platform or exact-head hosted CI claims do not transfer automatically.

## Call-only borrowed scalar slices

Explicit typed-preview `check`, `run` and native `compile --backend llvm` also
accept shared `&[T]` and exclusive `&mut [T]` function parameters for all supported
scalar element types. A generic element parameter requires `T: Copy`. Views can
borrow fixed arrays of length 0..1024, existing scalar slices and `Vec<T>`; byte
slices can also borrow `ByteBuf`. A call may borrow the complete initialized
contents or a `start..end` range. This lets one helper process different lengths
without allocating or owning a collection:

```text
fn sum(p: &[i32]) -> i32 {
    let mut i = 0;
    let mut total = 0;
    while i < p.len() {
        total = total + p[i];
        i = i + 1;
    }
    return total;
}
```

`sum(&a)` accepts an available `[i32; N]` owner at any supported length, including
an explicitly initialized `[i32; 0]`. An exclusive helper takes `&mut a` and may
assign `p[i]`. A named slice parameter supports only scalar indexing, exclusive
indexed writes and `p.len()` returning i32. Slices cannot be owned, stored in fields or returned. For a reference that
remains available between statements, see [local slice bindings](#local-slice-bindings).

Passing a reference parameter onward requires explicit `&*p` or `&mut *p`.
An exclusive parameter can supply a shared view with `&*p`; direct `&mut a`
does not implicitly match a shared formal. Element types and borrow modes must
match, including for empty arrays. A fixed-array reference may explicitly
reborrow as a slice, and a slice may reborrow as the same scalar slice type.
A slice cannot supply a fixed-array formal, even when its runtime length matches.
Forward a subrange with `&*p[start..end]` or `&mut *p[start..end]`; direct owners
use `&a[start..end]` or `&mut a[start..end]`. Bounds use i32 element indices and
exclude the end. Element types must match exactly, including for an empty range.
Negative, reversed or out-of-bounds ranges fail at runtime. Bare reference
forwarding, arbitrary dereferences, element borrows and stored/returned references
remain unavailable.

Every loan still covers the whole backing owner. Shared views may coexist;
exclusive loans conflict with overlapping fixed-array and slice loans alike.
Arguments acquire loans left to right through the owning call, and nested
reborrows suspend incompatible parent access until the child call returns.
Length erasure does not weaken ownership or availability checks.

Signed indexing requires `0 <= i < p.len()` and retains E0606/oir-owned-run,
exactly `array index out of bounds`, at the complete access. Every index into an
empty view fails. Writes evaluate their complete RHS before the index; access
fuel is charged before bounds and the final read/write. Slice reads, writes and
length retain the existing one-unit operation costs; forming a view does not
copy the array. Source, storage, verification, fuel and native admission caps
are unchanged.

The [three-module sample](../fixtures/typed-slice-samples/README.md) uses shared
`sum`, exclusive `bump` and explicit reborrows on lengths 2, 3 and 0, returning
515. See [RFC 0019](../rfcs/0019-borrowed-scalar-slices.md) for the contract and
[`tests/typed_slices.rs`](../tests/typed_slices.rs) for the public acceptance
controls. Test definitions are not current hosted-CI receipts; historical
source-bound ledgers keep their original qualification identities. Declared-child
loading and native builds support Linux and macOS on x86_64 and ARM64 with
LLVM/Clang/LLD 19.1.7 at O0 and the existing admission gates. Default/legacy and
OXBC behavior are unchanged. This remains experimental, with no stable slice
ABI, general lifetime inference or milestone-completion claim.

## Bounded nominal enums and consuming match

Explicit typed-preview `check`, `run`, native `compile --backend llvm` and
syntax-only `fmt` accept the experimental contract in
[RFC 0023](../rfcs/0023-bounded-enum-match.md), extended by
[owned enum payloads](../rfcs/0041-owned-enum-payloads.md):

```text
enum Token { Integer(i32), Plus, End, Invalid(i32) }
fn consume(token: Token) -> i32 {
    match token {
        Token::Integer(value) => { return value; },
        Token::Plus => { return 1; },
        Token::End => { return 0; },
        Token::Invalid(code) => { return 0 - code; },
    }
}
fn main() -> i32 { return consume(Token::Integer(7)); }
```

Each enum has 1..256 unique variants, each nullary or carrying exactly one
supported scalar, record, fixed scalar array, finite enum or owned resource.
Payload type names, imported aliases and `crate::` paths use ordinary type
resolution and exact nominal identity. A public enum must expose a visible
payload type; private fields in that public record retain their field privacy.
The combined record/enum containment graph must be acyclic and at most 64
levels deep, including unused declarations and shared subgraphs.
Nullary construction is `Token::End`, without
parentheses; payload construction supplies exactly one expression. A `U(())`
variant is constructed with `E::U(())`. Types match exactly, without coercions.
Enums share the type namespace with records and builtins; existing type aliases,
absolute paths and visibility resolve the type prefix. Variants have their
enum's visibility and no separate `pub` modifier.

Enum values are whole-value move-only locals, mutable replacement destinations,
by-value parameters and by-value results. A `match` statement accepts an
available enum local or parameter, a call returning an enum, a variant
constructor or a parenthesized enum expression. The input is evaluated once,
before testing any arm. A call's temporary argument borrows end when it returns.
A named input is consumed in place. An expression result moves into an unnamed
local with the same cleanup rules as an explicit `let` immediately before the
match. The arms have braced blocks, comma separators and an optional trailing
comma. Every variant of that exact enum must occur once,
including arms that will not run. The selected arm consumes the scrutinee once
and, for a payload variant, creates one immutable binding of its exact payload
type scoped to that arm. Owned payloads move into the variant and out to the
selected binding; empty records and zero-length arrays follow the same rules.
The binding can be moved, passed to a call-borrow helper or consumed by a nested
match. Ordinary no-shadowing, all-path-return, break/continue and loop rules apply.
Only continuing arms participate in the ownership join; a consumed owner can be
restored by an explicit same-type assignment to a mutable local. Matching an
unavailable owner reports E0310 at the complete match statement.

In a function returning `Result<U, E>`, the binding `let name = expression?;`
evaluates its initializer once and consumes its `Result<T, E>`. On `Ok`, it
binds the payload as an immutable `T` for the rest of the current block. On
`Err`, it returns that error immediately as `Result<U, E>::Err`. No error
conversion takes place. For `Option<T>` in a function returning `Option<U>`,
`Some` binds the payload and `None` immediately returns `Option<U>::None`.
The input and output must refer to the same enum declaration, including
through import aliases. That declaration must define either `Result<T, E>`
with exactly `Ok(T)` and `Err(E)`, or `Option<T>` with exactly `Some(T)` and
`None`. Parameter names and variant order may differ.

The operator applies to a complete initializer (including `let mut`, a type
annotation or a record pattern), a local assignment's right-hand side, a
return value or an expression statement. The expression before `?` is
evaluated once. Ownership, cleanup, loop transfers, fuel and block nesting
follow an explicit consuming match with the failure arm first. Its success
arm executes the original statement using the payload, then continues with
the remaining statements in the block. A failure inside a loop returns
from the function. A mismatched error type reports E0300 at `?`.

Arm order affects fuel. Selecting zero-based written arm k costs `k + 1` dispatch
units and `1 + w` consumption units before its body, where enum width w is
`1 + max(1, payload widths)`. Construction costs `1 + w` after its
payload expression; whole move/owned preparation/discard/StorageEnd cost
`1 + w` and replacement costs `1 + 2w`. Existing call/frame costs use that same
width. Scalar-only and nullary enums retain width 2 and their previous costs.
Ordinary source
temporaries, argument staging, body operations and cleanup add their own costs;
these figures are not complete source-statement costs. Fuel failure exposes no
payload and performs no unpaid consumption.

Enums and records share the 4,096 declaration cap. Variants and record fields
share the 65,536 member cap; record fields retain their 1,024 per-record cap.
The existing 100,000-node and 64-level parser limits remain. Affected enum-bearing
HIR storage and admitted projection/lowering scratch use a 64 MiB ceiling; this
is a scoped storage account, not a universal compiler-memory or RSS cap. Reference
execution retains the 200,000-expanded-cell/16 MiB bounds. Native admission uses
independent whole-program inventories I and W, each at most 8,192, plus unchanged
1 MiB aggregate/live explicit-byte bounds and its other stricter limits; see
[RFC 0027](../rfcs/0027-native-admission-inventories.md).

Enum borrows, arrays of enums, recursive payloads, partial moves from an
enum payload without matching, equality, printing and source-visible tags
are unavailable.
A match statement produces no value. Guards, wildcard patterns, alternatives
and nested patterns are unavailable. An enum-returning `main` may check;
run and native compile still require an original zero-argument bool/i32/unit
root `main`.

The scanner [entry](../tests/fixtures/bounded_enum_scanner/main.ox) and
[implementation](../tests/fixtures/bounded_enum_scanner/scanner.ox) use `&[i32]`
character codes, a separate mutable cursor with a private field, and an imported
`Token` alias. Input `12 + 3` returns 115 (12 + 100 + 3). Decimal accumulation
uses checked i32 arithmetic, so overflow remains the ordinary arithmetic failure.
Run it with `oxid run tests/fixtures/bounded_enum_scanner/main.ox --edition typed-preview`.
Declared-child loading and native builds support Linux and macOS on x86_64 and ARM64
with LLVM/Clang/LLD 19.1.7. Native project profiles support O0 and O2. This fixed-input compiler-component example
makes no production-provider or self-hosting claim. The
[public acceptance controls](../src/frontend/enum_public_tests.rs) cover the
source path; separate current-source qualification and exact-head hosted CI
remain pending.

For an application using record, array and nested enum payloads across local
packages, see [Frame filter](../apps/frame-filter/README.md).

## Bounded stdin input

Explicit typed-preview `check`, reference `run`, native `compile --backend llvm`
and syntax-only `fmt` accept exactly these individual compiler-owned imports,
with optional aliases:

```text
use std::io::read_stdin as read;
use std::io::ReadStatus as Status;

fn main() -> i32 {
    let mut bytes = [0, 0, 0, 0];
    let status = read(&mut bytes);
    match status {
        Status::Eof(count) => { return count; },
        Status::Full => { return 4; },
        Status::IoError => { return -5; },
    }
}
```

The signature is `read_stdin(buffer: &mut [i32]) -> ReadStatus`.
`ReadStatus` is a compiler-owned nominal move-only enum with `Eof(i32)`, `Full`
and `IoError`; the existing constructor, whole-value transfer and consuming-match
rules apply. All permitted aliases refer to the same compilation-local identity.
A user enum with identical names is a different type, and a user function named
`read_stdin` remains an ordinary function. Existing duplicate-name and alias rules
apply. Importing the function alone admits its result type internally without
binding a local `ReadStatus` name; importing the type alone admits no input function.

There is no prelude, general `std` lookup, direct `std::...` call/type/variant
path, grouped/glob import or separate variant import. Use the imported names in
source. Existing `crate::std` source modules keep their meaning. Checking,
formatting and compilation do not consume program stdin.

The argument uses existing call-only exclusive borrowing of a whole fixed i32
array, supported projected array field, or explicit reborrow. Its checked
capacity C is 0..1024; the operation stages raw bytes privately until capacity,
EOF or a read error:

- `Eof(n)`, where `0 <= n < C`, commits exactly n bytes as i32 values 0..255 and
  preserves every destination cell from n onward
- `Full` commits exactly C bytes without attempting a read past capacity; it does
  not assert that more input exists
- `IoError` leaves every destination cell unchanged, including after earlier
  successful reads; consumed input is not rolled back
- C = 0 returns `Full` after the core charge of 4, without a host read; ordinary
  builtin-frame admission still applies

Each host attempt requests one byte from fd 0 as it exists at operation time.
There is no prefetch, newline handling or encoding conversion. Interrupted reads
retry; other errors, including nonblocking errors, produce `IoError`. Process
startup can repair closed standard descriptors, so closing fd 0 before launch
does not guarantee equivalent reference/native failure behavior. A blocking read
has no wall-clock bound from execution fuel.

The core operation costs **4 + C + A**, where A counts every attempted read,
including EOF, error and EINTR returns. It debits 4 + C before reads and mutation,
preparing all storage before the first attempt, then debits one before each
attempt. This prepays maximum commit work and ordinary width-2 result construction.
Ordinary argument evaluation, loans, calls, return transfers and cleanup retain
their additional charges. A skipped call performs no read or core debit.

Validation, resource or fuel failure before commit leaves the destination
unchanged, even if earlier attempts consumed bytes. After the first destination
store, commit and result materialization contain no fallible helper, allocation,
validation or extra fuel debit. A later builtin return or caller operation can
still exhaust fuel after the successful commit; earlier effects remain.

Input-bearing reference execution supports Linux and macOS on x86_64 and ARM64. Other hosts report
E0608/oir-owned-run, exactly `bounded stdin execution requires Linux x86_64 or ARM64`, at
the admitted input import before entry validation or activation. This applies
to unused function imports and zero-capacity calls. `ReadStatus`-only use remains
portable under the existing project-loading rules; native compilation retains
its Linux x86_64 LLVM/Clang/LLD 19.1.7 at O0 policy. No new main ABI, strings,
file API, general standard library or increased compiler/runtime ceiling is added.

The [expression stdin entry](../fixtures/typed-expression-samples/README.md#bounded-stdin-entry)
uses 129 cells for a 128-byte grammar plus one explicit limit witness. It scans
only the `Eof(n)` prefix; `Full` returns -4 and leaves any 130th byte unread.
Its original parser/scanner wrappers, 15-node arena and 15-entry stacks remain.
The same ELF has returned 39 and 63 for distinct streams in the local 28-case
runner, with public reference/native parity. Syntax and node/stack failures return
-1, invalid arenas -3, input-limit failures -4 and I/O failures -5; overflow remains
E0604. These scalar values use the existing result printer. Full current-source
qualification and exact-head hosted CI remain separate acceptance gates. See
[RFC 0024](../rfcs/0024-bounded-stdin-input.md) for the complete effect contract.

## Bounded stdout and process entry

The individual imports `std::io::write_stdout` and `std::io::WriteStatus` join
the closed builtin catalog, with ordinary aliases and no implicit prelude.
`write_stdout(bytes: &[i32]) -> WriteStatus` consumes no owner: it borrows the
complete existing view, whose capacity is 0..1024. Every cell must be 0..255.
The operation validates and stages all bytes before writing any of them; there
is no encoding conversion, terminator, subslice or used-prefix argument.

`WriteStatus` has `Complete`, `InvalidInput`, and `IoError(i32)` variants.
InvalidInput writes nothing. IoError(n) records bytes already accepted, not
recipient delivery or durability. Empty views return Complete without touching
stdout. One-byte attempts retry EINTR after another fuel debit; zero progress
and other errors stop with IoError. The core cost is `4 + C + A`, including
validation/staging and every attempted write. Borrow/activation/call/return
costs remain separate. The result commit cannot fail after output begins.

```sh
oxid run program.ox --edition=typed-preview --entry-mode=process
oxid compile program.ox --edition=typed-preview --entry-mode=process --backend=llvm --output=program
```

Process entry requires the original root `fn main() -> i32` with no parameters.
Run and Compile share this signature gate (E0600/oir-run); Check remains
library-capable. Values 0..255 become exact process statuses, with no scalar or
JSON stdout trailer. Other values produce E0600 and status 1 if the diagnostic
finishes, otherwise 74. Ordinary calls to main retain normal i32 semantics.
Default `--entry-mode=result` keeps prior output, status and body fuel behavior.
A stdout-function import requires Process for Run/Compile even if unused or
aliased: Result rejects it with E0609/oir-owned-run before effects or emission.
A WriteStatus-only import has no such requirement.

Process Run rejects JSON reporting with E0001 on safe stderr before loading.
Valid Process intent remains sticky for argv errors; missing/unknown entry-mode
values on typed Run also use that text-only channel. `--` and script forwarding
retain their existing boundaries. Compile JSON remains a compiler build report;
Check, Fmt and Compile never establish process signal policy or execute I/O.

Runtime execution supports Linux and macOS on x86_64 and ARM64. Process Run establishes ignored
SIGPIPE before source loading, diagnostic rendering, activation or fuel checks.
Setup failure returns silent 74. Terminal stderr retries Interrupted/positive
short writes and returns 74 on zero/error, preserving any prefix without a
recursive report or stdout fallback. Windows Process Run and process
option errors currently return silent 74 before formatting/loading because
synchronous inherited stderr has not been established; Process Compile uses
ordinary E0608 reporting. Other unqualified terminal targets also fail silently.
Default-mode host behavior is unchanged. Hosted checks remain necessary for
platform-specific claims.

Earlier output cannot be rolled back if a later operation, return or fuel check
fails. The [OXS1 artifact component](../fixtures/typed-expression-samples/README.md)
uses one producer executable and a separate loader plus independent decoder.
Callers publish saved output only after successful production and validation.
See [RFC 0025](../rfcs/0025-bounded-stdout-process-entry.md) for resource-admission
successors and the complete effect contract; no general file API or self-hosting
capability is implied.

## Single-file formatting

```sh
oxid fmt --edition typed-preview input.ox
oxid --edition=typed-preview fmt --check input.ox
```

The experimental formatter writes the complete formatted UTF-8 source to stdout.
It normalizes horizontal spaces and four-space delimiter indentation, preserving
interior line breaks and exact token/comment spelling. Empty files format to
empty output; nonempty output ends in LF. Comments are opaque, including their
internal whitespace and line endings. Compact code stays compact.

`--check` writes no source output: exit 0 means already formatted; exit 1 means
formatting is required, with that message on stderr. All selected formatter
errors exit 2 and use escaped text diagnostics on stderr. `--message-format=text`
is accepted; JSON formatter diagnostics are unavailable. A stdout I/O error may
occur after a prefix was written.

Exactly one regular source file is required. Symlinks to regular files are
allowed; directories, devices, FIFOs and stdin (`-`) are rejected. Use `--` for
dash-prefixed filenames and `./-` for a file named `-`. There is no write-in-place,
recursive, output-path or width option. Default/explicit legacy `fmt` retains
its existing file-writing behavior.

Formatting validates full-file syntax twice, including fixed arrays, borrowed slices,
enum declarations/construction and consuming matches,
and checks token/comment and interior-newline preservation before output.
Brackets count toward delimiter indentation; types/literals format as
`[i32; 2]` / `[1, 2]`, with name-based indexing tight as `a[0]`. It never loads modules, resolves
names, typechecks, executes source or starts native tools. Unresolved imports,
unknown types and other semantic errors therefore do not block syntactically
valid formatting. Malformed input produces no candidate source.

Input and candidate each have a 1 MiB source ceiling and the existing lexer and
parser limits, including 100,000 tokens, 65,536 bytes per token, 100,000 syntax
nodes, 64 expression/block nesting, 256 parameters/arguments, 34 path segments,
1024 array elements/declared length, 256 variants per enum and 256 match arms.
The formatter adds a 128-entry delimiter stack and an 8 MiB work-table ceiling;
the current table uses one byte per source byte. These are logical payload
limits, not whole-process memory or host-I/O guarantees. Full layout policy:
[RFC 0017](../rfcs/0017-bounded-typed-formatter.md).

## Bounded typed projects

The entry file may declare `mod state;`, import original declarations with
`use crate::state::Batch;`, and mark modules, functions, structs or fields `pub`.
Absolute item paths work in direct calls, constructors and nominal types.
Declarations load one bounded tree; they do not execute module initialization.
The [three-file Batch example](../fixtures/typed-project-batch/README.md) combines
an opaque record API, moves, call-only borrowing and loops. Its source-derived
result is 816. Exact execution coverage is recorded in the
[project qualification ledger](../docs/architecture/typed-project-unit4-validation.md).

A declaration `mod state;` in the root maps only to the entry directory's
`state.ox`; `mod jobs;` within state maps only to `state/jobs.ox`. There is no
package search, alternate `mod.ox`, implicit directory discovery or import alias
chasing. Crate imports target original functions and/or nominal types; module
imports, reexports, grouped/glob imports and `self::`/`super::` relative paths
are absent. A function and a nominal type can share a spelling and import together
atomically. The four individual `std::io` imports described above are a closed
compiler-owned exception; they perform no source-file discovery.

A private declaration is accessible to its declaring module and descendants.
A private module restricts its contents to its parent's subtree. Public exposure
is checked structurally even when no current caller uses the function. A public
struct does not expose its fields: construction requires access to every field,
while whole-value move/borrow/return can use an opaque value. Nominal types remain
distinct across modules. [RFC 0015](../rfcs/0015-bounded-typed-projects.md) specifies
the exact namespace, visibility, phase-order and diagnostic contracts.

Root is parsed once before declared children are loaded in depth-first declaration
order. Every loaded body is checked, including unused modules and functions.
One whole-project selection preserves the scalar route unless any owned syntax
occurs. Both routes consume the same declaration/import/visibility index and
produce one complete verified program. There is no per-file fallback. Run and
native compile require an original zero-argument scalar `main` declared in root;
an imported or child `main` never supplies the entry. Check requires no main.

Declared-child filesystem loading is implemented on Linux and macOS, and on
Windows x86_64 with 64-bit little-endian pointers and a local NTFS or ReFS volume. The
Windows compiler can run and build projects using the types and operations
listed in [Windows native programs](../docs/windows-native.md). Module paths
require exact case and regular files under the
canonical root. Child symbolic links, junctions, other reparse points, network
paths and other filesystem types are rejected. The inspected Windows handles are
retained through source reads and compared using 128-bit file IDs. Actual Windows execution qualification is separate from
cross-target compilation checks. Other unsupported hosts report E0005/source.
A module-free root has no discovery host gate, including root-only
visibility/import/absolute-path syntax. Native supports Linux and macOS on
x86_64 and ARM64 with LLVM 19.1.7; project profiles select O0 or O2.
The loader checks a stable filesystem; it does not promise a concurrent-filesystem
snapshot or sandbox.

Explicit file commands share a single budget of 1 MiB, 100,000 non-EOF tokens
including trivia and 100,000 syntax nodes across all loaded modules. A project
loaded through `oxid.toml` applies those limits to each file plus a shared
budget of 8 MiB, 1,600,000 tokens and 800,000 syntax nodes for the entire graph.
Dependencies, unchanged modules reused in a build session and editor buffers
count against the same graph budget. Packaging can further restrict a graph
to the remaining archive budget. Declaration, verification, storage and
execution limits still apply. Modules are capped at 256 including the root,
module depth at 32 edges, and qualified paths at 34 segments including `crate`
and the endpoint.
Shared index requested payload is at most 32 MiB, peak scratch 16 MiB and work
256,000,000 units. Requested payload does not bound capacity, allocator overhead,
RSS, host I/O time or LLVM memory. Exact loader/path and measured resource limits
remain in RFC 0015 and its implementation ledgers.

## Generic functions

A function may declare type parameters, for example
`fn identity<T>(value: T) -> T { return value; }`. Type parameter names occupy the
function's type namespace, including parameter/result types and local annotations.
They are distinct from function and value names. Repeated type parameters and
built-in scalar type names are rejected.

Call arguments infer each type parameter. A call can instead supply every type
argument in declaration order using `function::<Type, OtherType>(arguments)`.
The list is nonempty, permits a trailing comma and accepts value types, including
the caller's type parameters. These type names resolve in the caller's module.
The explicit arguments must satisfy the same bounds and agree with the value
arguments; omitted parameters and inference placeholders are not supported.
Repeated occurrences must agree on the
same type identity, including nominal package and declaration identity. An
unconstrained parameter is affine: passing or returning it moves the value even
when a particular call uses a scalar. `T: Copy` permits repeated uses of scalars
and explicitly checked Copy records;
it does not authorize arithmetic, comparison, field access or conversions on T.
Generic definitions are checked with distinct opaque parameters, including
unused definitions. Unknown or repeated bounds are errors.

Concrete specializations are shared for the same declaration and ordered type
arguments. Name resolution stays in the definition's module and package.
Reference parameters `&T` and `&mut T` infer a supported owned referent; references
cannot be returned or stored as values. Other trait bounds remain unavailable.
Function type arguments cannot be applied to enum variants or functions without
type parameters. Vector builtin operations accept the concrete element types
specified above; the growth operations that copy values require scalar or
checked Copy elements. `alloc::vec::new::<T>()` requires an explicit supported
concrete element or an existing `T: Copy` specialization. Enum type arguments precede the
variant name instead.

A project may create at most 1,024 generic function specializations, with at most
64 newly created instances along an instantiation chain. Each nominal family
also permits at most 1,024 applications with nonempty arguments, including the
opaque applications used to check definitions. Type argument depth is at most
64. Generic checking has a shared 8 MiB working storage limit, including live
constructor inference frames. Other project and native build limits still
apply; exceeding a limit reports a compilation error.

## Generic structs and enums

Struct and enum declarations may declare the same type parameters and
`Copy` bounds as functions. Type applications use `Cell<T>` and
`Result<T, E>` in annotations, fields, payloads and function signatures.
Applications resolve in the module containing that syntax. Their identity
includes the original package/declaration and the complete ordered arguments;
phantom arguments remain part of identity and public API visibility checks.

Constructors infer every type parameter from the struct's field values or the
selected enum variant's payload when arguments are omitted. For example,
`Cell { value: 42 }` and `Option::Some(42)` infer `i32`. Field names determine
which constraints apply; initializer order does not change the inferred type.
Inference recurses through nested nominal applications and checks generic
function bodies using their opaque parameters. Repeated constraints must agree
on the same type identity, and inferred arguments must satisfy declared bounds.

Explicit arguments remain available, as in `Cell::<i32> { value: 42 }` and
`Option::<i32>::Some(42)`. Every explicit argument is required in declaration
order and is checked against the values. A nullary variant or a type parameter
not determined by the selected fields or payload needs explicit arguments,
for example `Option::<i32>::None`. Type annotations and return types do not
provide constructor constraints. An enum constructor's type arguments apply
to its enum, not its variant. Match arms use ordinary variant paths without
arguments and are checked against the matched concrete enum type. Payloads can
transfer owned records, enums, arrays and byte buffers to an arm binding.

Function inference recurses through nominal arguments, including parameters
that affect identity without appearing in stored fields. Every nominal
declaration is checked with opaque arguments even if unused. By-value recursive
layouts, wrong argument counts and unsatisfied bounds are errors. Concrete
layouts are emitted only for complete applications; templates have no runtime
layout. Record field operations retain the existing move, scalar access and
whole-owner borrowing restrictions. Reference returns, stored references and
user-defined traits remain unsupported.

## Enums in structs

Struct fields can store enum values, including generic enum applications:

```text
enum Option<T> { None, Some(T) }
struct Cell<T> { value: Option<T> }

fn main() -> i32 {
    let cell = Cell::<i32> { value: Option::<i32>::Some(42) };
    let Cell { value } = cell;
    match value {
        Option::None => { return 0; },
        Option::Some(number) => { return number; },
    }
}
```

To match an enum field, bind it with `let value = record.item;` or use a
record pattern. Each payload moves once. Only the active variant releases
resources. Nested structs and enums share the 64-level depth limit and
must have finite, acyclic layouts. Borrowing an enum directly and storing
references remain unsupported.

The joint layout pass uses a separate 8 MiB temporary storage budget before
allocating its metadata. Native builds validate each complete incoming value
before transferring fields; generated helper code follows declarations rather
than expanding every path through shared nested types.

## Reference results

A function with one named aggregate reference parameter can return that
reference or a reference to one of its fields. The body must consist of
a single `return` with a borrow of the parameter or a nonempty path
through its record fields. Both `&p.left` and `&*p.left` name a reborrow
of the parameter here. For exclusive access use `&mut p.left` or
`&mut *p.left`. The parameter, return type and returned borrow must have
the same mode. The selected type must match the result exactly.

```text
struct Point { n: i32 }
struct Pair { left: Point, right: Point }
fn left(pair: &Pair) -> &Point {
    return &pair.left;
}
fn value(p: &Point) -> i32 {
    return p.n;
}
fn main() -> i32 {
    let pair = Pair { left: Point { n: 20 }, right: Point { n: 22 } };
    let a = left(&pair);
    let b: &Point = left(&pair);
    if a.n != value(&*b) { return 1; }
    let other = pair.right;
    return a.n + other.n;
}
```

The initializer of a local `let` calls the function with a borrowed owner
or an explicit reborrow. Either argument can name an aggregate field.
For example, `left(&row.pair)` borrows `row.pair.left`. To reborrow that
field through a reference, use `left(&*row.pair)`. The combined path
can contain up to 64 fields. It becomes a local loan of the caller, with
the same lifetime, aliasing and cleanup rules as a direct field borrow.
Argument fields must be visible to the caller. The returned fields are
resolved with the declaring module's permissions. A public signature
can only expose types visible to its callers. The function
creates no runtime frame or independent storage for this selection.
An identity result borrows the whole input. In generic definitions a
call can conservatively keep the entire argument borrowed.

The result can refer to a record, buffer, file or supported vector.
It cannot refer to a temporary, a local owner, a scalar, an enum, a
slice or an indexed element. Multiple inputs, conditional selection,
other statements in the function body, storing references inside
records and immediate use as another call's argument are unsupported.

## Partial record moves

A non-Copy field can move out of a named owned record, including an
immutable binding or a by-value parameter. The field must be visible,
initialized and free of overlapping loans. A disjoint field remains usable.

```text
struct Part { n: i32 }
struct Pair { first: Part, second: Part }
fn sum(pair: Pair) -> i32 { return pair.first.n + pair.second.n; }
fn main() -> i32 {
    let mut p = Pair { first: Part { n: 20 }, second: Part { n: 22 } };
    let first = p.first;
    p.first = p.second;
    p.second = first;
    return sum(p);
}
```

After a move, access to the moved path, any descendant or any enclosing
value fails with E0310. This includes borrowing the whole record. Assigning
a complete value to the missing field or an enclosing mutable place restores
the covered fields. A write inside a missing field cannot restore it. A
whole-owner move still requires replacement of the entire owner.

A use requires initialization on every path reaching it, including loop
backedges and early exits. Generic bodies check the same path relationships
before instantiation. An unconstrained type parameter is treated as move-only.
A `Copy` bound permits repeated reads. Checking a concrete instantiation
also enforces field visibility, exact type identity and loan permissions.

The selected value transfers once. Moving a field does not change the
lifetime of a disjoint loan. Cleanup of the old owner releases only the
resources it still owns, including on early return and runtime failure.
References and indexed elements never grant permission to move a field.

## Record patterns

Use a record pattern to bind fields from a struct. A final `..` omits any
remaining fields. Without it the pattern must name every field.

```text
struct Pair<A, B> { first: A, second: B }
fn take<A, B>(pair: Pair<A, B>) -> A {
    let Pair { first: value, .. } = pair;
    return value;
}
```

Name each selected field once. Fields can appear in any order and can
be renamed, as in `let Pair { second: right, first: left } = pair;`.
Bindings are immutable and their types come from the initializer, including
generic arguments. Qualified struct names and named fields require the same
visibility as in a constructor. Private fields can be omitted.

The initializer runs once. A non-Copy value moves into the pattern, so the
previous binding becomes unavailable even with `..`. A Copy value remains
usable. Selected owned fields transfer to separate bindings. Omitted owned
fields are released in reverse declaration order before the next statement.
No name or reference is introduced for them. `let Pair { .. } = pair;`
selects nothing. `let Empty {} = value;` consumes an empty struct.
Reference initializers, nested patterns and `let mut` patterns are unsupported.

## Grammar

```text
file           := item*
item           := function | struct_decl | enum_decl | module_decl | import_decl
module_decl    := "pub"? "mod" name ";"
import_decl    := "use" import_path ("as" name)? ";"
import_path    := absolute_path | "std" "::" "io" "::" ("read_stdin" | "ReadStatus" | "write_stdout" | "WriteStatus")
absolute_path  := "crate" "::" name ("::" name)*
item_path      := name | absolute_path
function       := "pub"? "fn" name type_parameters? "(" parameters? ")" "->" value_type block
type_parameters := "<" type_parameter ("," type_parameter)* ","? ">"
type_parameter := name (":" "Copy")?
type_arguments := "::" nominal_arguments
nominal_arguments := "<" value_type ("," value_type)* ","? ">"
applied_type   := item_path nominal_arguments
parameters     := name ":" parameter_type ("," name ":" parameter_type)*
scalar_type    := "bool" | "char" | "(" ")" | "f32" | "f64"
               | "i8" | "i16" | "i32" | "i64" | "i128" | "isize"
               | "u8" | "u16" | "u32" | "u64" | "u128" | "usize"
array_element_type := scalar_type
enum_payload_type := "bool" | "i32" | "(" ")" | item_path | applied_type | fixed_array_type
fixed_array_type := "[" array_element_type ";" decimal "]"
slice_type     := "[" (scalar_type | item_path) "]"
value_type     := scalar_type | item_path | applied_type | fixed_array_type
referent_type  := item_path | applied_type | fixed_array_type | slice_type
parameter_type := value_type | "&" referent_type | "&" "mut" referent_type
struct_decl    := "pub"? "struct" type_name type_parameters? "{" field_decls? "}"
field_decl     := "pub"? name ":" value_type
field_decls    := field_decl ("," field_decl)* ","?
enum_decl      := "pub"? "enum" type_name type_parameters? "{" variant_decl ("," variant_decl)* ","? "}"
variant_decl   := name ("(" enum_payload_type ")")?
variant_path   := name "::" name | absolute_path "::" name
match_arm      := variant_path ("(" name ")")? "=>" block
block          := "{" statement* "}"
statement      := "let" "mut"? name (":" value_type)? "=" fallible_value ";"
                | "let" item_path "{" record_bindings? "}" "=" fallible_value ";"
                | name "=" fallible_value ";"
                | field_path "=" expression ";"
                | array_base "[" expression "]" "=" expression ";"
                | fallible_value ";"
                | "return" fallible_value? ";"
                | "break" ";" | "continue" ";"
                | if_statement
                | "while" expression block
                | "match" match_input "{" match_arm ("," match_arm)* ","? "}"
fallible_value := expression "?"?
match_input    := name | item_path type_arguments? "(" arguments? ")"
                | variant_path ("(" expression ")")?
                | item_path type_arguments "::" name ("(" expression ")")?
                | "(" expression ")"
if_statement   := "if" expression block ("else" (block | if_statement))?
expression     := logical_or
logical_or     := logical_and ("||" logical_and)*
logical_and    := comparison ("&&" comparison)*
comparison     := sum (comparison_op sum)?
comparison_op  := "==" | "!=" | "<" | "<=" | ">" | ">="
sum            := product (("+" | "-") product)*
product        := unary (("*" | "/" | "%") unary)*
unary          := ("!" | "-") unary | primary
primary        := "true" | "false" | name | "(" ")" | "(" expression ")"
                | item_path type_arguments? "(" arguments? ")" | decimal | "-" decimal
                | byte_string
                | field_path | item_path type_arguments? "{" field_inits? "}"
                | variant_path ("(" expression ")")?
                | item_path type_arguments "::" name ("(" expression ")")?
                | array_base "[" expression "]" | array_base "." "len" "(" ")"
field_path     := name ("." name)+
array_base     := name | field_path
decimal        := ASCII_DIGIT+
byte_string    := "b" '"' byte_string_contents '"'
field_inits    := name ":" expression ("," name ":" expression)* ","?
record_bindings := ".." ","?
                 | record_binding ("," record_binding)* ("," (".." ","?)?)?
record_binding := name (":" name)?
arguments      := argument ("," argument)*
argument       := expression | borrow_argument
borrow_argument := "&" name | "&" "mut" name
                 | "&" "*" name | "&" "mut" "*" name
```

Identifiers are case-sensitive ASCII letters/underscore followed by ASCII
letters/digits/underscore. Keywords are reserved. Whitespace, `//` line comments,
and non-nested `/* ... */` comments are retained as trivia and ignored by the
parser. Unicode is permitted in comments; Unicode identifiers are not supported.
`as`, `crate`, `self` and `super` remain contextual ordinary identifiers;
`crate` gains path meaning only before adjacent `::` in an item-path position.
The two colons remain separate lexer tokens and both count in the resource
ledger. Trivia may surround the delimiter but cannot split its two bytes.
Public-field recognition requires `pub` followed by a nontrivia identifier.
Optional trailing commas are confined to type parameter/argument lists, struct
field declarations, literal initializers, enum variants and match arms. Function parameters and value call
arguments still reject trailing commas. The two arrow bytes in `=>` must be adjacent. Legacy concise-keyword
aliases are not supported.

In an unparenthesized `if`/`while` condition, the restriction on struct literals
applies through the whole top-level precedence expression: its body brace is not
a constructor brace. Parentheses and direct-call arguments admit literals again;
the resulting condition must still be bool. A field projection has exactly the
form `name.field`; `(s).field`, `(*p).field`, `make().field`, chained fields and
methods are unavailable. A borrow is the complete direct-call argument, never a
general expression or parenthesized place. Standalone block statements are not
part of this grammar.

Scalar values are `bool`, `i32` and unit `()`. The owned addition admits nominal
move-only structs (including bounded record composition), fixed scalar arrays
and the bounded nominal enums described above.
Reference types occur only in function parameters. A file may contain no
functions and does not require `main`; checking is not execution. `main` may
return an owned type when checking, but run and native compile require a
zero-argument main returning bool/i32/unit.

- Function parameters and return types must be explicit
- Locals are initialized immediately, with an optional annotation or inferred
  scalar or owned value type; the initializer sees only earlier locals. Ordinary `let` and
  parameters are immutable; `let mut` enables later same-type statement assignment
- Functions are collected before resolving bodies, so forward direct calls and
  recursive calls resolve. Run uses isolated iterative activations; no termination
  claim follows and recursive programs can exhaust execution limits
- Function names are unique within a module. Parameters, function bodies, branch arms and while bodies have
  lexical scopes. Bindings cannot duplicate a name in the same scope, shadow an
  active ancestor, or shadow a value declaration/import in the current module. Sibling arms and declarations
  following a closed child scope may reuse names; every declaration has its own ID
- An arm-local is visible only after its initializer and within that arm or its
  descendants. It cannot escape to a sibling or the surrounding block
- A bare name denotes a local; functions are not first-class values
- Calls must resolve to declared functions and match their arity and types
- There are no builtins or implicit conversions
- Every function, including unit functions, requires explicit returns on every
  reachable intraprocedural path. `return;` and `return ();` return unit. Statements
  after a return or an if with two returning arms are rejected
- An if condition must be bool. Both arms are checked even for literal conditions.
  A missing else leaves a reachable empty false path. Empty arms are legal. An if
  is a statement with no value or trailing semicolon. Typed projects can chain
  conditions with `else if`. Each condition must be bool, and only the first
  matching arm runs. An optional final `else` handles the remaining case
- Expression statements may discard any supported type

Example:

```text
fn identity(value: bool) -> bool {
    let answer = value;
    return answer;
}
fn main() -> () {
    identity(true);
    return;
}
```

### Exact decimal i32 literals

One or more ASCII decimal digits, optionally preceded by one minus token, denote
an exact i32 in [-2147483648, 2147483647]. Existing trivia may separate minus and
digits: `- /* comment */ 2147483648` is valid. Leading zeroes are decimal, not
octal. `0`, `0000`, `-0` and `-0000` all print `0`. An explicit i32 context and
an unconstrained literal (`let x = 1`) both produce i32; bool/unit contexts give
E0300, with no coercion or truthiness. Other widths are E0202 unknown types.
This provisional single-width default establishes no promotion algorithm.

A minus immediately followed by a decimal token (ignoring trivia) is part of
that signed literal, before the general unary rule is considered. Thus
`-2147483648` and `(-2147483648)` retain exact literal conversion and costs.
General `-(1)`, `-x`, `-f()` and `--1` are checked unary negation; unary `+1`
remains E0101 unsupported. Suffixes, separators, radices, floats,
exponents and non-ASCII digits (`1i32`, `1_000`, `0xff`, `0o7`, `0b1`, `1.0`,
`1e9`, `１`) are E0101/parse. The parser validates the complete numeric token
before conversion; a long invalid suffix is not misreported as a range error.
Digits beyond the i32 range produce E0203/resolve at the complete literal span,
including sign/trivia. A 65,536-byte all-zero token is valid; many digits alone
are not a range error. Full-file checking includes unused functions and unchosen
branches. Exact integer conversion never uses f64 or a bigint.

### Checked i32 arithmetic

Binary `+`, `-`, `*`, `/` and `%` require i32 operands and return i32. `*`, `/` and `%` bind more tightly
than `+`/`-`; each level associates left. Parentheses override precedence. The
left operand is fully evaluated before the right, then the operation executes.
Calls execute exactly once in that order, and the first error stops execution.
`1--2` subtracts the signed literal -2. Prefix `-` takes an i32 expression and
returns i32, at the same precedence as `!`, above multiplication, with prefixes
applied right to left. The decimal-token preference above takes priority:
`--1` negates literal -1, while `-(2147483648)` is E0203 at the positive literal.
The operand is evaluated exactly once; then one arithmetic assignment charge
occurs before checked negation. Negating MIN is E0604 at the outer minus;
`--2147483648` therefore checks successfully and overflows when executed.
Wrong bool/unit/owned operand types are E0300 at the operand. Unchosen branches
retain ordinary short-circuit behavior. No constant folding erases a charge or
an error. Signed literals gain no new node, local, instruction or fuel charge.

Division truncates toward zero; remainder has the dividend's sign (or is zero).
A zero divisor in either operation is E0607/oir-run at its operator. Both
`-2147483648 / -1` and `-2147483648 % -1` are checked overflow.
Every operation checks its result against the i32 range. Overflow is
E0604/oir-run at the operator's one-byte source span, with exit 1 and no partial
result. Host debug and release builds behave identically. No folding, wrapping,
saturation, widening or reassociation occurs: `2147483647 + 1 - 1` and
`0 * (2147483647 + 1)` both overflow. Checking those expressions succeeds without
execution; out-of-range literals still fail E0203 before running. Unchosen arms
do not execute, but every arm is name/type checked. Wrong arithmetic operands
produce E0300 at the first wrongly typed operand. Discarded arithmetic still runs.
The bounded [native preview](native-preview.md) supports these same five checked
operations, with the reference human overflow diagnostic and exit 1. Its stricter
whole-file admission bounds and native I/O failure status 74 still apply.

Casts, shifts, explicit wrapping,
other numeric types and their overflow rules remain unavailable. Literal range
validity remains a separate compile-time rule.

### Scalar comparisons

`==` and `!=` accept matching i32 or matching bool operands. `<`, `<=`, `>` and
`>=` accept i32 only and use signed order. Every result is bool. Unit equality,
mixed-type operands, bool ordering and implicit conversions are unavailable.
E0300 points to the first invalid operand; all declarations and branches are
checked. Equality first validates the left type as i32/bool, then requires the
right type to match it. Ordering requires i32 at each operand.

All six comparisons share one non-associative tier below arithmetic.
`1 + 2 < 4 * 2` is valid. `(1 < 2) == true` explicitly compares bool results.
An unparenthesized second comparator, as in `1 < 2 < 3` or `1 == 2 < 3`, fails
E0100/parse at the second operator's full span. Parenthesized comparisons used
where i32 is required instead fail type checking. The multibyte operators must
be adjacent; comments/whitespace do not join separate punctuation tokens.

Operands execute exactly once, fully left before right, then the comparison
executes. No comparison short-circuits, including discarded results and bool
equality. Operand arithmetic can fail E0604 before comparison; comparison itself
cannot overflow. Unchosen branches remain unexecuted. The reference and bounded native backends share
this table and order; see [RFC 0009](../rfcs/0009-scalar-comparisons.md).

### Boolean logical operators

`!` accepts bool and returns its inverse. `&&` and `||` require bool/bool and
return bool. `a && b` evaluates a once and skips b if a is false; `a || b` skips
b if a is true. Otherwise b is evaluated once and becomes the result. Both
operands are always resolved and type checked, even a statically skipped RHS.
There is no truthiness or conversion from i32/unit. Executed work preserves
left-to-right, first-error and discarded-expression rules. Skipped RHS calls,
arguments and overflow operations have no runtime effect.

`!` binds above arithmetic/comparisons, then `&&`, then `||`. Binary logical
operators associate left at each tier, and prefix `!` nests right. `!a == b`
means `(!a) == b`; `!1 < 2` fails E0300, while `!(1 < 2)` is valid. Existing
comparison chaining restrictions remain. `1 < 2 && 2 < 3` is valid.
Adjacent `!=` remains one token; separated `& &`, `| |`, standalone bitwise
operators and textual `and`/`or` are unavailable. Newly recognized `!` in invalid
grammar positions receives ordinary E0100 rather than unsupported E0101.
See [RFC 0010](../rfcs/0010-boolean-logical-operators.md).

### Initialized mutable scalar locals

`let mut x (: type)? = expression;` introduces an initialized mutable bool/i32/unit
local with a fixed type. `x = expression;` is a statement, not an expression, and
requires an existing mutable bare-name target. Evaluate the RHS completely once
before storing; errors or exhausted store fuel perform no write. Existing if
branches can mutate outer places. Reads, immutable copies and call arguments are
scalar snapshots, and each activation has independent state. Both branches and
all RHSs remain statically checked. Existing lexical scope/shadowing rules apply.

This scalar-local increment adds no uninitialized declaration, mutable parameter,
compound/index assignment, parenthesized target or assignment expression.
Scalar and Copy field assignment on an owned struct is specified separately below. Invalid
positions for `mut` and `=` now receive E0100; immutable targets receive E0304 at
the name with a declaration label, unknown targets E0200, and fixed-type mismatch
E0300 at the RHS with a declaration label. See
[RFC 0011](../rfcs/0011-mutable-scalar-locals.md).

### Ordinary while and operation budget

`while condition { statements }` reevaluates a bool condition before each iteration;
false skips its body. Body-local declarations initialize freshly on every dynamic
execution, using reusable activation slots. Outer mutable places persist and
immutable snapshots remain values. Conditions and bodies are fully checked even
when never executed. Return exits the function, but while itself never proves a
terminal return, even for literal true. No trailing semicolon, while-else,
loop expression or implicit truthiness is introduced.

Reference and guarded native invocations share a total 1,000,000-operation budget
across loops/calls, with E0601 before the next charged operation. This is not a
wall-clock limit or final performance mode. Existing costs and frame/slot limits
remain; loop execution does not accumulate frame storage. See
[RFC 0012](../rfcs/0012-while-runtime-fuel.md) for exact costs, origins, cyclic
verification and native guarded-only representation bounds.

### Unlabeled loop transfers

`break;` exits the nearest enclosing while in the same function. `continue;`
reevaluates its full condition, including calls and lazy logic. Both are
semicolon-only statements, with no values or labels. Statements after any
unconditional transfer, or an if whose arms all transfer, fail E0303 even when
arm outcomes differ. All source paths remain statically checked. Nested while
consumes its own transfers; conservative while false edges and explicit function
return requirements remain unchanged.

Typed block summaries distinguish fallthrough, return, break and continue.
Only falling paths create join edges. In scalar-only modules each transfer lowers to one existing,
precharged Goto at its full statement span, without a subsequent closing-brace
edge. No value/place slots, OIR blocks, runtime frame allocation, new verifier
algorithm or resource limit is added. Out-of-loop transfers give E0204/resolve;
malformed/value/labeled transfer statements give E0100/parse. See
[RFC 0013](../rfcs/0013-loop-control.md).

### Local slice bindings

A local reference can borrow all initialized elements of a fixed array or
a vector with a matching element type. A `ByteBuf` permits a `u8` view.
A slice of records requires a vector of the same nominal `Copy` record.
An annotation such as `let values: &mut [i32] = &mut data;` selects the
slice view. Without an annotation a whole-value borrow retains its original
reference type. A slice parameter or local slice can be reborrowed with `&*values` or
`&mut *values`. A reborrow preserves the parent view's length and offset,
including when the caller supplied a subrange. A local slice cannot restore
the owner's type, resize its storage or acquire greater permissions.

A range initializer such as `let tail = &data[1..end];` infers a slice.
Use `let part = &mut *tail[start..end];` when `tail` is a mutable reference.
The two `i32` bounds are evaluated once, left to right. They must satisfy
`0 <= start <= end <= len` in the current view. Equal endpoints produce an
empty slice. The first selected element has index zero. To select a range
from a field, bind `let values = &row.data;` before `let part = &*values[1..3];`.

The borrow lasts through the declaring block. A range reserves the same
access as a borrow of the entire binding, even for disjoint index ranges.
Disjoint fields remain independent. Returning, breaking and continuing
release local references before their owners, in reverse order.
See [an example](../docs/TYPED_PROJECTS.md#borrow-a-slice-across-statements).

### Nominal owned structs and call-only borrowing

Whole aggregates additionally support [local reference bindings](../rfcs/0068-local-reference-bindings.md).
`let view = &value;` and `let view = &mut value;` retain a borrow until the
declaring block ends. Explicit reborrows use `&*view` or `&mut *view`.
Use `let view = &mut value.field;` to borrow a struct, fixed array, `ByteBuf`,
`File`, or a vector of scalars or `Copy` records. Disjoint fields can be
borrowed independently within the block.
An annotation must match the borrow mode and either preserve the source type
or select a compatible [slice view](#local-slice-bindings). Early
returns and loop exits release references in reverse declaration order before
ending owner storage. A [reference result](#reference-results) creates
a local borrow in the caller. References cannot be stored inside values.
Their lifetimes do not shorten to the last use.

The owned contract is [RFC 0014](../rfcs/0014-owned-structs-call-borrows.md).
Type names have a separate namespace from functions/locals; fields belong to
their declaring struct. All declarations are collected before bodies. Types are
nominal: equal layouts do not make two structs interchangeable. A literal names
every field exactly once, with an exactly matching scalar or complete owned
value expression. Fields evaluate once in written source order; each owned
initializer moves into staging before the next initializer runs, then complete
construction occurs. There are no
defaults, shorthand fields, spread/update syntax or implicit conversions.

| Form | Contract |
| --- | --- |
| `let b = a;`, `consume(a)`, `return a;`, discarded `a;` | Move the complete owned value; the source becomes unavailable |
| `a.field` from an owner | Copy a scalar or checked Copy record, or move a non-Copy field |
| `p.field` from a reference | Copy a scalar or a checked Copy record |
| `a.field = rhs;` | Evaluate RHS first, then require an available mutable owner or exclusive reference permission |
| `let mut a = expr; a = replacement;` | Evaluate replacement fully, then replace the complete value of the same nominal type |
| Reinitialize a moved mutable owner | Allowed by whole replacement; field writes cannot restore a moved owner |
| `a = a;` or `a = relay(a);` | Move the available RHS to separate temporary storage, then replace a |
| `&a` / `&mut a` as an entire call argument | Borrow a complete available owner; exclusive borrowing also requires a mutable binding |
| `&*p` / `&mut *p` as an entire call argument | Explicitly reborrow a reference parameter; exclusive permission requires an exclusive parent |

Empty structs still move. Owned parameters are immutable bindings and may be
moved/returned but cannot be rebound or directly mutated. An exclusive reference
parameter has an immutable binding and permits mutation of its referent.
Unavailable owners fail on reads, moves and borrows. Availability must hold on
every reaching path, including loop backedges and continue. A terminating arm
does not contribute state to a successor it cannot reach. Whole reinitialization
restores availability. Loop-local lifetimes restart each iteration; break,
continue, return and normal block exits end the storage they leave. These are
logical lifetime operations, not user destructors.

Arguments are prepared immediately, left to right: scalar snapshots are saved,
owned arguments move, and borrows acquire their loans before the next argument
runs. Loans last until the owning call returns normally, including evaluation
of later arguments and nested calls. Shared loans may alias each other and allow
reads; they prohibit writes, moves, replacement and exclusive borrowing of that
owner. An exclusive loan excludes every other overlapping loan and direct owner
access. Discarding an argument in the callee does not release its loan early.

Reference argument modes match exactly. An `&T` parameter requires `&a` or
`&*p`; an `&mut T` parameter requires `&mut a` or `&mut *p`. Neither `read(&mut a)`
for `read(p: &T)` nor `write(&a)` for `write(p: &mut T)` is a coercion: both fail
E0300. To obtain shared access from an exclusive reference parameter, explicitly
write `&*p`. Bare forwarding `callee(p)` and `callee(&p)` are unavailable.
Repeated shared children of an exclusive parent are permitted; while they live,
the parent permits only reads and more shared reborrows. An exclusive child
suspends all parent access. A shared parent cannot grant exclusive access.

For example, `take(a.field, &mut a)` saves the earlier scalar before acquiring
the loan; `take(&mut a, a.field)` conflicts at the later read. Likewise,
`a.field = mutate(&mut a);` can complete its inner loan before the final write,
whereas `a.field = consume(a);` fails when the final target is unavailable.
Earlier moves and writes are not rolled back if a later operation fails; an
unpaid store performs no write.

Moving out through a reference, aggregate equality, stored or returned
references, scalar or temporary borrows, general
dereference, reference coercions, mutable parameter bindings and user
destructors remain unavailable.

The [Batch pilot](../fixtures/owned_source/batch.ox) combines nested loops,
break/continue, exclusive reborrowing, shared inspection and owned returns.
Its scalar result is 816. Its command contract is:

```sh
oxid check fixtures/owned_source/batch.ox --edition typed-preview
oxid run fixtures/owned_source/batch.ox --edition typed-preview
oxid compile fixtures/owned_source/batch.ox --edition typed-preview \
  --backend llvm --output ./batch
```

The source program has its own lowering/fuel schedule; the historical raw
adaptation's 1,086 fuel is not its cost.

Strings, null, package imports, module initialization, macros, heap containers, for/loop and other
control flow, other operators, async, closures, generics, FFI, host I/O beyond
the bounded stdin/stdout operations, and undeclared builtins are unavailable. Recognized
unsupported syntax produces E0101; other invalid syntax produces E0100 or a
resolution error. There is no
silent approximation or legacy execution of these features. Now-recognized if/else/while/break/continue
keywords in invalid positions produce ordinary syntax errors (E0100), replacing
the predecessor's unsupported-keyword E0101 for those newly enabled keywords.
The owned parser also recognizes struct/field/borrow syntax. Previously
unsupported forms may therefore receive more precise errors: an `&bool`
parameter changes from E0101/parse at `&` to E0202/resolve at `bool` because only
record, fixed-scalar-array and scalar-slice referents are supported. This does not enable scalar borrowing. Accepted
scalar-only programs retain their behavior; byte-identical diagnostics are not
promised for every formerly unsupported ownership token sequence.

## Compiler representation

The compiler path is UTF-8 source → lossless token tape → spanned AST →
resolved HIR → typed HIR → verified OIR. The source integration selects one
route for the entire parsed project. Any struct or enum declaration, non-scalar named
type annotation/signature, reference parameter, struct literal, field access,
borrow argument, fixed-array type/literal, indexing, length access, enum
construction, match or any admitted compiler-owned `std::io` import selects
owned HIR and owned OIR for every function. This includes unused declarations
and statically skipped paths; comments containing owned spellings do not select
that route. Unknown nominal names also select it
and fail resolution. Scalar-only modules retain the existing scalar pipeline,
diagnostics, costs and native admission. There is no per-file or per-function mixture and
no fallback after an owned parse, resolution, type, verification, runtime or
native-admission failure. It lives in `src/frontend/` independently of the legacy
syntax module and runtime. The token tape retains trivia and invalid tokens; it
is not a complete formatter/LSP CST. Parsing synchronizes at the next top-level
`fn`, `struct` or `enum` for original syntax. After actual project-grammar recognition,
recovery also recognizes project declaration boundaries. Recovery scanning alone
does not activate project grammar; erroneous ASTs never enter name resolution.

AST names are source spans. Numeric AST nodes store exact digits spans and a
literal-only sign; resolution uses checked signed integer accumulation to create
representable i32 HIR constants, retaining full literal origins. MIN is accumulated
negatively, never by negating an unrepresentable positive i32. HIR replaces value
uses with function/local IDs,
allocated deterministically in source order. Local IDs belong to one function.
Signatures resolve before bodies. Successful typed construction has one supported
type for every expression and local; incomplete tables cannot be constructed
outside the checking pass. AST/HIR statement blocks use arenas and ID edges.
Each typed body also records every block's return flow. Lexical resolution and
statement checking use explicit traversal frames. Type inference walks child-before-parent arena entries,
not an unbounded recursive chain. There is no runtime `Value` in this pipeline.

The old AST, parser, lexer and lexical helpers now live in
`src/legacy/syntax.rs`. The extraction preserves their behavior and OXBC 1.0
encoding. The existing single-binary Cargo package and Rust edition are unchanged.

## Verified scalar OIR with cyclic control flow

Every successful check or run lowers actual typed bodies and passes the
independent verifier for its selected route before returning success. This
section describes scalar-only modules; owned modules have the additional
authoritative availability/loan verification described below. Immutable typed views expose
complete types and block return flow; there is no reparsing or legacy adapter.
Raw IR is private to `src/frontend/oir/`; only successful verification constructs
the immutable witness used by the driver. No public IR loader, dump, stable
serialization or optimization contract is added by the scalar representation. The bounded reference
consumer below accepts only that immutable verified witness.

Function-local value slots contain bool, i32 or unit and are classified as
parameters, immutable bindings or expression temporaries. Mutable places have a
separate typed declaration table and PlaceId namespace. A mutable binding uses
one place, without also allocating an immutable binding slot. Assign evaluates a bool/i32/unit constant or
copies a typed operand, computes CheckedI32 from two ordered i32 operands, or
computes CompareScalar from the explicit scalar comparison type table, or
computes NotBool from a bool operand into a bool destination, or snapshots a
mutable place through Load. Ordered block statements distinguish SSA Assign,
Initialize(place, value) and Store(place, value); stores define no SSA value.
Lowering completes the whole initializer/RHS before its initialization/store.
CheckedI32 retains its operator origin separately from the full assignment span.
Both arithmetic operands must have dominating initialized definitions; its
destination must be i32. CompareScalar independently checks each operand ID,
span and allowed type pair, both dominating initialized definitions and a bool
destination. Equality permits i32/i32 or bool/bool; ordering permits i32/i32 only.
Call has a direct DefId, ordered arguments, result slot
and one normal continuation. Return uses an explicitly initialized operand.
Branch has a bool operand and two successors; Goto has one successor. Calls in
conditions and arms remain explicit terminators, never hidden in Branch.

Lowering traverses structured source bodies in lexical depth-first order using
root-directed expression continuations and a checked postorder completion cursor. Conditions lower before Branch; then/else expressions
lower only in their respective paths. A join exists only if some arm falls
through or else is absent. Falling arms end in Goto(join); returning arms do not.
An absent else branches directly to the join. Two returning arms produce no
synthetic join. Table order is not topological: joins may be reserved before
arm-call continuations. Statement-if joins introduce no value. Logical expressions
reserve two blocks (RHS and join), evaluate RHS only on its required path and
define one explicit BoolMerge at the join from the selected left/right input.
The existing expression temporary is the result; no opposite-arm writes occur.

Verification validates aggregate bounds, every signature/reference/type/span and
terminator before following graph edges, including unreachable raw blocks.
Reachability rejects unreachable blocks; arbitrary reachable cycles, including
irreducible raw graphs, are independently verified. Equal Branch targets are legal and their edge multiplicity is handled
consistently for non-merge targets. A BoolMerge requires exactly two distinct
incoming edges matching its input predecessors and is forbidden at function entry.
Direct and mutual recursive call graphs remain legal because calls
to other function entries are not intraprocedural edges.

Parameters are entry definitions and cannot be overwritten. Every other local
has at most one definition globally, including definitions in mutually exclusive
arms. An unused undefined slot is legal; every read needs a dominating definition.
Within one block an assignment must precede a read, including its own RHS. A call
result requires strict dominance by its call block, so it is unavailable in its
own arguments/statements or at a join reachable by bypassing that call. Canonical
single-definition rules also cover BoolMerge destinations. Each fixed two-input
merge independently requires bool destination/input types, valid IDs and origins,
and availability of each input on its own predecessor edge. A call result is
available on that call's normal edge into a merge, never in its own arguments.
The merge destination is available from block entry and in dominated blocks.

Every place has exactly one canonical initialization in its separate table,
including unused places. Initializer/store inputs must be available SSA values.
Each load/store requires earlier same-block or dominating cross-block
initialization. Opposite-arm, self-initialization and pre-init access fail;
stores never establish initialization or weaken unique SSA definitions.
All place IDs/types/origins and store operator spans are checked structurally.

The verifier uses iterative Lengauer–Tarjan simple link/eval with path compression,
then iterative dominator-tree intervals for constant-time dominance queries. There is no blocks-by-locals
matrix, per-block initialization-set cloning or recursive graph traversal.

Every block has a valid terminator; the source checker separately enforces its
conservative return rule. Cyclic raw IR need not reach any Return. It does not establish termination, user-stack safety, executable call
safety, ownership, memory safety or source-to-IR equivalence merely from spans.

All declarations, blocks, assignments, operands and terminators retain original
source spans. Existing function-entry, call-continuation, copy/use and bare-return
origins are preserved. Branch uses its full if statement; its operand uses the
condition expression. Arm entries use full source blocks; arm-end Gotos use their
closing braces. Synthetic joins use the full if statement. Exact Unicode/CRLF
provenance is tested separately from valid file/range/UTF-8 boundaries. For logical
expressions, Branch, RHS-ending Goto, merge and join block use the full expression;
RHS entry uses its operand expression, and both input operands retain their spans.
NotBool and BoolMerge also retain their exact operator origins. Place declarations
and targets retain name spans; Load uses its name-expression span. Initialize
and Store use full statement spans, Store also retains `=`, and their input
operands retain complete initializer/RHS spans.

See [RFC 0003](../rfcs/0003-boolean-branch-cfg.md) for the bounded decision and
[RFC 0002](../rfcs/0002-verified-straight-line-oir.md) for its predecessor.

## Source and diagnostic contract

Each immutable source has a file ID, display path, original UTF-8 bytes and
line-start index. Spans are half-open byte ranges `[start, end)` with that file
ID, including empty EOF spans. Internal span constructors check bounds and UTF-8
boundaries. Offsets are stored as `usize`; source size is bounded before parsing.

Line/column positions are one-based Unicode scalar counts, not display-cell or
LSP UTF-16 counts. LF starts a line, including in CRLF; the CR counts as a scalar
on the preceding line. Tabs and combining marks each count as one scalar. No
source normalization or macro rewriting changes reported offsets.

Text errors go to stderr, with code/stage, primary location, optional secondary
labels and notes. Successful text checking writes a check-only summary to stdout.
JSON mode writes newline-delimited records only to stdout and leaves stderr
empty for ordinary frontend errors:

- Diagnostic: `schema_version: 1`, `edition: "typed-preview"`,
  `kind: "diagnostic"`, `severity: "error"`, `code`, `stage`, `message`,
  `primary`, `secondary`, `notes`
- A location contains `file_id`, `path`, `start`, `end`, `line`, `column`,
  `end_line`, `end_column`. Primary is null for CLI/read/UTF-8/artifact failures
- Secondary labels have `{ "span": location, "message": string }`
- Terminal record: `kind: "check-summary"`, the same schema/edition fields,
  `success`, `errors` (emitted count), and `functions` (count on success, otherwise null)

The JSON envelope is provisional version 1. It is also used for malformed CLI
options when JSON was selected before the separator/script-payload boundary.
It does not imply the requested edition was valid. JSON strings escape all C0
control characters, quotes and backslashes. Text rendering escapes control
characters instead of emitting source-controlled terminal commands.

| Code | Meaning |
| --- | --- |
| E0001 | Invalid CLI options or unavailable operation |
| E0002 | Source file read failure |
| E0003 | Invalid UTF-8 source |
| E0004 | Legacy OXBC input unavailable |
| E0100 | Invalid or incomplete lexical/syntax input |
| E0101 | Recognized unsupported preview syntax |
| E0200 | Unresolved local or direct function name |
| E0201 | Duplicate binding or unsupported shadowing |
| E0202 | Unknown type |
| E0203 | Exact decimal literal outside i32 range (resolve stage) |
| E0204 | Loop transfer outside a while in the same function (resolve stage) |
| E0207 | Private record field access or exposure of a private type |
| E0300 | Binding, argument, scalar/logical operand, condition or return type mismatch |
| E0301 | Call arity mismatch |
| E0302 | Missing explicit terminal return |
| E0303 | Statement after terminal return or loop control transfer |
| E0304 | Mutation or exclusive borrowing of an immutable binding |
| E0305 | Unknown field, field projection on a non-record, or indexing/length on a binding that is neither an array nor a slice reference (type stage) |
| E0310 | Owned value unavailable on a reaching path (ownership stage) |
| E0311 | Access conflicts with an active loan (ownership stage) |
| E0312 | Unsupported reference value use or forwarding form (type stage) |
| E0313 | Shared reference does not permit exclusive access (ownership stage) |
| E0400 | Frontend/lowering resource limit |
| E0500 | Internal OIR lowering/verification/execution invariant failure |
| E0600 | Missing or invalid zero-argument main for run |
| E0601 | Execution fuel exhausted |
| E0602 | Live call-frame limit exceeded |
| E0603 | Live local-slot limit exceeded |
| E0604 | Checked i32 arithmetic overflow at its operator |
| E0607 | Checked i32 division or remainder by zero at its operator |
| E0605 | Owned execution-plan, expanded-cell, requested-byte or allocation limit (oir-owned-run stage) |
| E0606 | Signed array/slice index out of bounds at the complete access or store target (oir-owned-run stage) |
| E0608 | Unsupported bounded I/O or Process execution host, before activation; see the distinct entry/terminal policies above |
| E0609 | Stdout-function inventory requires Process entry (oir-owned-run stage) |

For check, exit 0 means successful type checking, lowering and OIR verification of this
subset; for run it additionally means a bool/i32/unit result (including false, zero and negatives); ordinary source/CLI/resource failures still exit 1. Scalar lowering budget errors use E0400 with stage `oir-lower`; owned source
lowering/verification resource errors use E0400 with stage `oir-owned-lower` or
`oir-owned-verify`. Detected OIR invariant failures use E0500,
explicitly say `internal compiler error`, use the relevant lowering, verification or execution stage,
and exit 2. They retain the same JSON envelope with unsuccessful summary and
`functions: null` for check, or `result: null` for run. An invalid OIR origin is omitted (`primary: null`) rather than
passed to the asserting renderer. Only the first deterministic IR failure is
reported. The compiler does not catch arbitrary panics: earlier producer-invariant
assertions, host allocation failures and broken output pipes remain host-process
failures, not ordinary source type errors.


Owned source failures preserve resolve → type → OIR shape → ownership order.
Unknown/duplicate literal fields are E0200/E0201 at resolution; missing fields
are E0300 at the literal; projected-field lookup is E0305 during typing. E0310,
E0311 and E0313 are derived from authoritative verifier denial context, including
the operation, access role, subject and state. A bad internal temporary, cleanup
event or malformed IR stays E0500; a source span alone does not make it a user
ownership error. Primary locations identify the rejected operation and related
labels identify a valid causal move/loan and declaration. When several independent
owner roots fail, the selected complete diagnostic is deterministic; it need not
be the earliest failure across all roots in textual order.

New owned diagnostic builders retain at most 1,024 message bytes, two 256-byte
labels and two 256-byte notes: at most 2,048 text bytes per diagnostic and 204,800
at the existing 100-diagnostic cap. Names retain at most 64 bytes including any
`...` suffix, cut at a UTF-8 boundary. Missing-field messages show at most the
first eight names in declaration order plus the omitted count. These bounds
apply only to new owned diagnostic text. They exclude preexisting shared
lexer/parser formatting, vector/String capacities, headers, allocator overhead,
rendered JSON/human output, path escaping and total RSS. They are not a bound on
all diagnostic bytes emitted by the frontend.

## Bounded explicit run

The complete file must pass the same compiler/verifier path before execution,
including statically erroneous unchosen branches. Run then requires a declared
`fn main() -> bool`, `fn main() -> i32` or `fn main() -> ()`. Missing main is E0600 without a location;
main parameters produce E0600 at the main name, and an owned result also fails E0600. Checking itself has no entry
requirement. The compiler carries main's resolved DefId; the runner inspects the
verified signature instead of reconstructing names from OIR spans. On unsupported
hosts, a program importing `read_stdin` reports E0608 before these entry checks
or any activation, even when the import is unused.

In default Result mode, text success stdout is exactly `true\n`, `false\n`, `()\n` or a canonical
signed decimal i32 followed by newline; each exits 0. Numeric results are never
used as process exit codes.
Failure writes no partial result. JSON replaces the check-summary with one
`run-summary`: the same schema/edition fields, `success`, `errors`, and `result`
containing `{ "type": "bool", "value": true|false }`, `{ "type": "unit" }`,
`{ "type": "i32", "value": -2147483648 }` (an exactly serialized JSON integer),
or null on failure. No successful check record precedes a failed run. Errors while
validating global edition/format options retain the existing check-summary;
once valid global options select explicit typed run, command-option/operand,
compile, entry and execution errors use run-summary. Check records are unchanged.

In scalar-only modules, each activation has isolated optional bool/i32/unit value and place arrays.
Initialize executes a place's unique static declaration and resets its reused
storage on reexecution; Store requires an initialized place and Load snapshots it
into a unique static SSA value. Nonparameter definitions can execute repeatedly;
parameters remain immutable. A merge reads its input before replacing its result. A failed RHS performs no store. Assign reads before
writing; Branch executes exactly one arm; Goto uses its explicit target.
Calls copy arguments in recorded order and suspend callers until normal return,
then replace that static call result's current value and resume at the explicit continuation. Bare
returns contain explicit unit. Discarded calls still run. There is no folding,
tail-call elimination, memoization or execution of an unchosen arm. Fresh calls
and repeated invocations share no mutable execution state. The activation stack
is iterative; the host call stack does not track source recursion.

For scalar-only modules the execution ceilings are 1,000,000 fuel units, 1,024
live frames and 200,000 live slots. The scalar costs and examples in this section
apply to that route; they must not be reused as owned-module fuel totals. An i32 counts as one slot, with the same instruction costs as bool/unit.
These are slot counts, not bytes; host scalar sizes are measured in the
[i32 validation report](../docs/architecture/i32-literal-validation.md).
Main counts as a frame and every activation counts its complete value+place tables,
including places declared in unchosen arms. Root allocation costs 1 + combined
slot count. Assign/Initialize/Store/Branch/Goto/Return cost 1 each; a Load is one
assignment. `let mut x = 1; x = 2; return x;` has four slots and eleven fuel;
a unary/arithmetic/comparison assignment or block-entry bool merge costs one
(in addition to operand evaluation), charged before reading any operand or
checking overflow. A merge reads only its selected incoming operand and needs
no extra slot or variable-sized scratch. Short-circuiting skips RHS instruction
and call costs, but whole-function allocation includes its temporary slots.
Ungrouped `return !true;` costs 6; `return false && true;` / `return true || false;`
cost 8; `return true && false;` / `return false || true;` cost 10.
For example, `return 1 + 2;`, `return 1 < 2;` and `return true == false;` each
cost exactly eight including root allocation/return;
Call costs 1 + argument count + callee combined value/place slot count. Costs are charged before work.
Checked cost/fuel, frame count and live-slot count are checked in that order,
before allocation. Returning releases the callee's slots. Argument scratch is
bounded by 256 scalar entries; frame-header capacity by the fixed frame cap.

E0601–E0603 point to the next unperformed operation, or main's name for root
allocation. Counter overflow/invariant failure is E0500, distinct from resource
exhaustion. No entry override, program arguments or budget flags are exposed.
Fuel measures deterministic reference work, not wall-clock time, source-level
complexity or a stable profiling ABI. Source reads, compiler work, allocation
success, blocking stdin reads and output-pipe behavior are not bounded by fuel.
This is not an OS sandbox. Full details are in [RFC 0004](../rfcs/0004-bounded-reference-execution.md).

## Owned verification, execution and accounting

Owned source lowering is a producer, never a proof. It emits explicit owner
storage, construction/transfer/replacement/discard, field/index/length operations
and ordered call/loan events. The independent raw verifier checks declarations, scalar CFG
shape/dominance, availability and exact call/loan regions before constructing the
sealed immutable owned witness. Reference and native consumers require that
same witness through an immutable witness-bound plan. No mutable raw program,
standalone plan or source-side acceptance summary can authorize execution.

For each function, let S count scalar locals and mutable places, A all call
argument descriptors, O all owner slots, R incoming references, L loans, C call
sites, and P the sum of each owner's checked recursive width: scalar leaves
count 1, records use `max(1, sum(field widths))`, fixed arrays use `max(1, N)`,
and enums use `1 + max(1, payload widths)`. This includes zero-length and unit
arrays; scalar-only and nullary enums retain width 2. B is the
checked aligned owner arena, including parameters, locals, expression temporaries,
argument staging, call results and inter-owner padding. Let T be 1024 scratch
bytes for each canonical input or output builtin and 0 otherwise; it reserves
private scratch in the same payload allocation, outside all owner extents.
All declared storage is counted, including unused/skipped work. On the qualified
x86_64 representation:

```text
X = S + A + P + 4O + 8R + 12L + 2C
Xphysical = X + 2(R+L)
Dref = 8(S+A) + B + T + 32O + 80R + 112L + 16C
```

X is the logical activation-fuel count. Xphysical includes the existing
reference/loan view metadata and remains the reference expanded-cell admission
count; the metadata and builtin scratch do not add logical activation fuel.

Bounded native admission separately uses whole-program `I = sum(S + A + O + R + L + C)`
and `W = sum(P)`, each at most 8,192, including all argument positions, unused
functions and untaken branches. [RFC 0027](../rfcs/0027-native-admission-inventories.md)
replaces only the native aggregate/live Xphysical gates with these inventories.
This intentionally broadens admission without allocation optimization or changes
to reference storage, logical fuel, LLVM or ABI. The native 1 MiB aggregate/live
explicit-byte checks still include canonical builtin scratch and the conditional
8-byte wrapper fuel cell; all other caps remain.

Reference execution retains 1,000,000 fuel, 1,024 live frames and 200,000 live
scalar slots, and additionally caps live Xphysical at 200,000 and requested runtime
storage at 16 MiB. Requested bytes include reserved frame-header capacity,
active Dref and one 8-byte scalar scratch cell. On the qualified representation
each header is 272 bytes; these formulas are not portable layout promises.
Execution-plan metadata is separately capped at 32 MiB. Owned return storage is
already reserved in the caller's owner arena; no extra variable return scratch
is hidden. Loops reuse activation storage with checked owner generations.

The owned ledger charges before work. Let w be the affected owner's width,
as defined above, and r be the call's number of borrowed arguments:

| Event | Fuel |
| --- | ---: |
| Root activation | `1 + X(root)` |
| Scalar statement/merge, Branch/Goto, StorageLive, scalar field read/write, scalar/borrow preparation | `1` |
| Complete record/array/enum construction, move-initialize, discard, StorageEnd, owned preparation | `1 + w` |
| Each enum match dispatch / selected arm consumption | `1` / `1 + w` |
| Array/slice index read/write, after all operands | `1` before bounds and load/store |
| Array/slice length | `1` before consumer validation and result |
| Bounded stdin core, capacity C and A attempted reads | `4 + C + A`; result construction and commit prepaid |
| Bounded stdout core, capacity C and A attempted writes | `4 + C + A`; validation/staging and infallible result commit prepaid |
| Whole replacement, non-Copy field move or replacement (field width), or checked Copy record read/write | `1 + 2w` |
| Record pattern with K owned fields, including omitted fields | `1 + 2w + K`, after scalar field reads |
| OpenCall | `1 + owned_argument_count` |
| Invoke | `1 + argc + X(callee) + sum(owned_argument_widths) + r(r-1)/2` |
| Scalar return | `1 + P + L + C + R` |
| Owned return | `scalar_return_charge + w(returned_owner)` |

Omitted owned fields incur the same storage and cleanup charges as named
owned fields. Omitted scalars need no field read.

Array literal operands retain their own left-to-right evaluation costs before
construction. Indexed writes evaluate the complete RHS before the index;
operand failure skips the final access charge. Insufficient access fuel wins
before bounds failure and performs no final access. Length still requires a
statically available/readable base. A fixed array has constant N; a borrowed
slice gets its length from the checked backing owner without copying elements.

Return's R term accounts for normal-edge loan release. Explicit lexical storage
ends and frame teardown are distinct charged events, even for moved owners.
Source lowering may introduce several of these events for one expression; a
source move is not one fuel unit. Owned groups forward their result owner without
another owner/event; owned name expressions move through explicit temporaries.
Scalar expressions in owned modules still preserve scalar snapshots and ordered
checked arithmetic, but whole-module calls/storage use the owned ledger.

Reference activation admission checks fuel, frames, scalar slots, expanded cells,
bytes, then allocation. An exhausted charge performs no part of the operation. Earlier
effects remain; abrupt failure promises no rollback, normal-return loan release,
destructor execution or unwinding. Root errors retain entry origins and call
activation errors retain Invoke origins. Existing scalar overflow retains its
operator span.

## Resource and trust bounds

| Resource | Current maximum |
| --- | --- |
| Source bytes | 1,048,576 per file, 8 MiB per manifest graph. Reader stops after the remaining maximum + 1 byte |
| Non-EOF tokens, including trivia | 100,000 per file, 1,600,000 per manifest graph |
| Bytes in one token, including whitespace/comment tokens | 65,536 |
| Syntax nodes counted by parser | 100,000 per file, 800,000 per manifest graph |
| Nested expression parser frames and total expression-tree height | 64 (63 grouping wrappers/operators above a literal) |
| Parameters or call arguments | 256 each |
| Emitted diagnostics | 100 |
| Active statement block frames | 64, counting the function body as frame 1 |
| Scalar OIR combined value/place slots and instructions (including merges) | 100,000 of each per declaring module, 200,000 of each per program. Raw verifier inputs share one module budget |
| OIR blocks | 300,000, aggregate per program |
| OIR successor edges | At most 600,000, two per block |
| Dominator ancestor cells | At most 5,700,000 usize entries (19 levels) |

All limits are engineering defaults for this experimental subset. Token limits
may be reached before source-size or node limits. Expression recursion and total tree height are bounded
at parsing; this includes flat left-associative chains, so 64 literal terms pass
and 65 terms fail E0400. Height tracking uses one usize per expression, at most
800,000 bytes on a 64-bit host (excluding vector capacity). Statement-block nesting has a separate pre-entry bound. AST/HIR arena
ownership avoids recursive block-drop chains; later block/CFG passes are iterative.

Scalar-only lowering preflights exact aggregate expansion before IR/maps are allocated. For
F functions, C calls, I if statements, W while statements, S logical expressions, P parameters,
L lets (including M mutable), A reassignment statements, X expressions and Rb bare
returns: values = P + (L - M) + X + Rb; places = M; combined slots = P + L + X + Rb;
instructions (including merges/init/store/load) = X - C + L + A + Rb;
blocks <= F + C + 3I + 3W + 2S. These are bounded by the existing parser nodes, with only
the block budget raised to three times that limit. Old accepted source programs
are not excluded by a tighter unrelated cap. Call vectors stay capped at 256.

Verification independently checks these limits for arbitrary private raw IR and
checks graph/scratch arithmetic before allocation. Iterative cyclic dominance
uses O(locals + blocks + edges) scratch and O((blocks + edges) log blocks) graph
work. Peak dominator/predecessor tables use 11B + E + 1 usize cells, 31,200,008
bytes at B=300,000/E=600,000 on a 64-bit host, plus about 2.4MB for at most 100,000
combined optional value-definition/place-initialization records. This excludes
raw IR/source, vector headers and allocator costs; only one function's scratch
is live at once. Full verification also walks functions/slots/instructions/operands.
No host allocation-success, OS-sandbox or blocking-I/O guarantee follows.

Owned source additionally applies the following inclusive preflight limits:

| Resource | Maximum |
| --- | ---: |
| Nominal record and enum declarations combined | 4,096 |
| Fields per record / variants per enum | 1,024 / 256 |
| Record fields and enum variants combined | 65,536 |
| Fixed array length / elements per literal | 1,024 / 1,024 |
| Checked declaration-table payload / sum of padded declaration layouts | 8 MiB / 1 MiB |
| Scalar value/place plus owner slots | 100,000 per module, 200,000 per program |
| Statements plus merges | 100,000 per module, 200,000 per program |
| Expanded ownership events | 100,000 per module, 200,000 per program |
| Aggregate blocks | 300,000 |
| Counted ownership-analysis work | 100,000,000 |
| Ownership metadata / peak ownership-flow scratch | 32 MiB / 32 MiB |
| Requested source-produced raw payload | 64 MiB |

Raw verification independently recounts actual nested vectors, rather than
trusting source counts. Expanded events include statements/merges, call argument
descriptors and preparation sites, constructed field operands, every array
constructor operand and complete enum match descriptors/arms. Shared enum
declarations and variants count toward each module's limit and once toward
the program total. Only source programs can use separate module budgets.
Raw inputs share a single 100,000-event limit regardless of file IDs. Work is a
checked inventory-based bound, not CPU instructions or a timeout. Declaration,
raw-output, verifier, plan and consumer ledgers are separate admissions.

The source producer counts before reserving raw output or maps. It makes three
count traversals and one emission traversal per function; count-only cleanup
uses a saved lexical-prefix length rather than walking every exited owner. All
new variable output/map reservations are fallible and append/count parity is
checked in release builds. The raw ledger includes each nested payload and
its containing headers once, including diagnostic-origin fields.

On the qualified x86_64 representation, one active function's requested
producer-map payload is `8B + 16N + 40E + 8O` bytes, where B is its block count,
N its binding count, E its expression count and O its owner count (these B/E
symbols are local to this map formula). Conservative independent source maxima
give 8,800,000 bytes; this does not assert all maxima are jointly attainable.
Fixed iterative traversal capacities are 203 expression frames, 268 body frames
and 65 loop targets. Inclusive source nesting needs at most 127 expression
frames, 253 body frames and 63 loop targets. Their measured fixed representation
is 33,872 bytes, not a compiled-machine-stack or total-memory bound.

Source raw/map ledgers exclude source/AST/typed frontend storage, new bounded
diagnostic text and rendering, checked declaration tables, verifier/plan/consumer
storage, allocator overhead or excess capacity, LLVM processes and total RSS.
The raw 300,000-block resource fixture exceeds the source 64 MiB payload ceiling;
it is raw-only evidence, not a promise that a source program reaches that limit.

Errors stop later compiler phases, and diagnostics beyond the cap are omitted.
No total-error-count claim is made when the cap is reached.

This constrains source parsing and forbids user-program effects during checking;
it is not a general OS sandbox or a memory-safety proof. Filesystem read blocking
and host allocation failures remain outside this resource contract.

## Evidence and deferred work

[Validation evidence](../docs/architecture/typed-preview-validation.md) identifies
the exact snapshot and actual host. Predecessor public CLI fixtures are embedded in
`tests/typed_frontend.rs` and `tests/edition_boundary.rs`. The owned Batch pilot
is registered in `scripts/verify_repo.py` for explicit typed check/run with
`--edition=typed-preview`. Other discovered source files retain their legacy
checks. `tests/typed_owned_boundary.rs` covers the public owned entry and early
failure boundaries; actual final counts and results are recorded in the source
qualification ledger. Unit tests inspect source/diagnostic boundaries,
lossless numeric tokens, resolved IDs and complete type tables.

[OIR validation evidence](../docs/architecture/oir-validation.md) records the
straight-line increment, malformed-IR cases, call-order/provenance checks and
resource/long-chain tests. The straight-line and boolean-CFG increments did not add execution. No
ownership/borrow checking, numeric type system, native backend, typed artifact
schema, self-hosting or AI capability is added by the reference runner. [Boolean CFG evidence](../docs/architecture/boolean-cfg-validation.md)
records the later restricted branch/scope/all-path-return increment and its
dominance, graph and resource checks. The subsequent [reference execution evidence](../docs/architecture/reference-execution-validation.md)
records the bounded opt-in runner and its independent source oracle. The later
[i32 literal evidence](../docs/architecture/i32-literal-validation.md) adds exact
decimal constants/copies, strict i32 types and result serialization. Broader
numeric operations remain separate decisions. [Checked i32 arithmetic evidence](../docs/architecture/i32-arithmetic-validation.md)
records the subsequent +/−/* increment and its runtime overflow policy; no later
roadmap capability is implied.

[Scalar comparison evidence](../docs/architecture/scalar-comparison-validation.md)
records the explicit i32/bool comparison table, non-associative grammar and
reference/native/Python checks. No generalized equality or later operator is implied.

[Boolean logic evidence](../docs/architecture/boolean-logic-validation.md) records
short-circuit value joins, exact path costs and reference/native differential checks.

[While evidence](../docs/architecture/while-validation.md) records cyclic verifier, shared fuel and actual LLVM gates.

[Loop-control evidence](../docs/architecture/loop-control-validation.md) records source transfers and precise fallthrough/exit qualification.


[Owned source qualification](../docs/architecture/owned-source-validation.md)
records preactivation versus actual production CLI results, exact compiler/source
identities, resource gates and source-free native execution. The historical
[raw-consumer report](../docs/architecture/owned-consumers-validation.md) remains
evidence for its own raw fixtures and frozen snapshot. Its counts, fuel and
artifact hashes are not source-integration results. Ownership foundations are
an experimental capability. Stored-reference lifetimes, user-defined
destructors, unsafe/FFI contracts and complete
static-core or v1.0 qualification remain open.

## Experimental source-scale lexical provider

Explicit `--experimental-lexical-provider BUNDLE` on typed-preview check/run/compile
selects an Oxid-authored ASCII streaming lexer for each genuinely loaded source.
Its validated, source-bound token Vec reaches the real Rust parser after a
separately traced canonical lexical comparison. Process compile/run remain
available; Process Run JSON and combination with HIR import/producer selectors
are rejected. Default routing is unchanged and failures have no fallback.
See the [complete LXI1/LXS1 contract](streaming-lexical-provider.md),
[actual source component](../fixtures/typed-streaming-lexer/README.md) and
[qualification boundary](../docs/architecture/streaming-lexical-provider.md).

## Project execution policy

A typed project's `oxid.toml` can select execution independently of its build profile:

```toml
[execution]
policy = "hosted"
```

`hosted` has no cumulative execution-work budget. `bounded` retains the existing
1,000,000-unit budget and is the default when the setting is absent. These units
count language operations and byte work rather than processor instructions.
The fuel schedules and fuel-admission limits elsewhere in this document describe
bounded execution. Both policies retain type, ownership, arithmetic, bounds,
allocation, live-storage and compiler-resource checks.

Each workspace binary chooses its own policy; library dependencies cannot change
the caller's policy. `run`, native `build` and declared project tests use the same
setting. The `dev`/`release` optimization choice is independent. See the
[execution policy contract](../rfcs/0044-project-execution-policy.md).

Hosted native project builds support direct and mutual recursion, including
owned results and call-only reborrows. Calls reserve storage before entering the
callee. Limits and runtime errors are specified in
[hosted native recursion](../rfcs/0058-hosted-native-recursion.md). The bounded
native policy retains its acyclic call-graph and depth requirements.

Hosted native projects permit up to 2,048 scalar and owner slots per function
and up to 1,024 functions. Each module can use up to 32,768 scalar slots and
16,384 basic blocks, with a combined limit of 196,608 slots and 98,304 blocks.
For programs using owned values, compiler inventory items are capped at 65,536
per module and 393,216 per program. Owner width remains limited to 65,536 cells
across the program. A call path can still use at most 1 MiB of planned native
storage, including shared runtime storage.
All declarations count, including dependencies and unused functions. Per-function,
verification, metadata, native storage and output limits also apply. See
[hosted native program sizes](../rfcs/0062-hosted-native-program-size.md).
