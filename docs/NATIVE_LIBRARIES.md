# Call Oxid from C, Rust and Python

Oxid can build a shared library that runs inside another program. This
command supports x86_64 and ARM64 on Linux and macOS 11 or newer, and Windows
MSVC x64, with LLVM 19.1.7. Exported functions take `i32` arguments and return
`i32` or `bool`. They report errors without terminating the caller.

Save this as `pricing.ox`:

```rust
pub fn line_total(price: i32, quantity: i32, divisor: i32) -> i32 {
    return price * quantity / divisor;
}
```

Build a new version directory:

```sh
mkdir -p dist
oxid --edition typed-preview library --export crate::line_total \
  --profile release --output dist/pricing-v1 pricing.ox
```

The directory contains `liboxid_library.so` on Linux, `liboxid_library.dylib`
on macOS or `oxid_library.dll` with `oxid_library.lib` on Windows. Every build
includes `oxid_library.h` and `metadata.json`. Keep the matching files together.
Use a fresh directory for each version. The compiled library runs independently
of Oxid and its source files.

To export a function from a module, declare the module with `pub mod` and the
function with `pub fn`. Pass its full path, for example
`--export crate::pricing::line_total`.

## Build a library package

The [parcel rate example](../apps/parcel-rates) builds one package and
calls it from C, Rust and Python. Each client reads the same input and
processes up to 128 quotes per call.

In an Oxid library project, save the `line_total` function in `src/lib.ox`
and use this `oxid.toml`.

```toml
[project]
name = "pricing"
version = "1.0.0"
edition = "typed-preview"
kind = "lib"

[build]
profile = "release"
```

Run these commands from the package directory.

```sh
oxid lock
oxid check --frozen
oxid library --frozen --export crate::line_total --rust --output pricing-v1
```

The build uses the package entry file and its dependencies. The export must
belong to the selected package. To call a dependency, expose a public wrapper
in that package. All loaded modules must meet the scalar library restrictions.
Use bounded execution. Pass `--profile dev` to override the package profile.

From a workspace root, add `--package pricing` to select a single library.
The workspace lock still covers every member. The build checks `oxid.lock`
before invoking LLVM. Use `--locked` to require the lock, `--offline` to use
local inputs, or `--frozen` for both.

Each source in `metadata.json` has a package number, a path relative to that
package and a SHA-256 digest. Package zero is the selected library. Files with
the same path in different dependencies have different package numbers.

## Static libraries

Use `--kind static` to link Oxid code into a C or Rust executable.

```sh
oxid --edition typed-preview library --kind static --export crate::line_total \
  --profile release --output dist/pricing-static pricing.ox
```

LLVM's `llvm-ar` creates `liboxid_library.a` on Linux and macOS and
`oxid_library.lib` on Windows. The same header and calling convention apply.
Pass the archive's path to the C linker. In Rust, use
`#[link(name = "oxid_library", kind = "static")]` and add its directory with
`-L native=dist/pricing-static`.

## C

Save as `client.c`:

```c
#include "oxid_library.h"
#include <inttypes.h>
#include <stdio.h>

int main(void) {
    int32_t total = 0;
    int32_t status = oxid_library_call_v1(1250, 3, 2, &total);
    if (status != OXID_LIBRARY_OK) return 1;
    printf("%" PRId32 "\n", total);
    return 0;
}
```

```sh
case "$(uname -s)" in
  Darwin) library_origin='@loader_path' ;;
  Linux) library_origin='$ORIGIN' ;;
esac
cc -I dist/pricing-v1 client.c -L dist/pricing-v1 -loxid_library \
  "-Wl,-rpath,$library_origin/dist/pricing-v1" -o c-client
./c-client
```

On Windows, run the build and client commands in the Visual Studio x64 Native
Tools Command Prompt. Link the `.lib` file and place the client beside the DLL.

```bat
clang -I dist\pricing-v1 client.c dist\pricing-v1\oxid_library.lib -o dist\pricing-v1\c-client.exe
dist\pricing-v1\c-client.exe
```

## Rust

Save as `client.rs`:

```rust
#[link(name = "oxid_library")]
unsafe extern "C" {
    fn oxid_library_call_v1(price: i32, quantity: i32, divisor: i32, out: *mut i32) -> i32;
}

fn main() {
    let mut total = 0;
    let status = unsafe { oxid_library_call_v1(1250, 3, 2, &mut total) };
    assert_eq!(status, 0);
    println!("{total}");
}
```

```sh
rustc --edition=2021 client.rs -L native=dist/pricing-v1 \
  -C "link-arg=-Wl,-rpath,$library_origin/dist/pricing-v1" -o rust-client
./rust-client
```

On Windows, put the Rust executable beside the DLL as well.

```bat
rustc --edition=2021 client.rs -L native=dist\pricing-v1 -o dist\pricing-v1\rust-client.exe
dist\pricing-v1\rust-client.exe
```

### Generate Rust bindings

Add `--rust` to create `oxid_library.rs` beside the C header. For example,
build the pricing function as a static library:

```sh
oxid --edition typed-preview library --rust --kind static \
  --export crate::line_total --profile release --output dist/pricing-rust pricing.ox
```

Save as `total.rs`:

```rust
#[path = "dist/pricing-rust/oxid_library.rs"]
mod pricing;

fn main() {
    // Link the archive built alongside this module.
    let pricing = unsafe { pricing::Library::linked() };
    assert_eq!(pricing.call([1250, 3, 2]), Ok(1875));
    assert_eq!(pricing.call([1250, 3, 0]), Err(2));
}
```

```sh
rustc --edition=2021 total.rs -L native=dist/pricing-rust
```

Use one matching Oxid library per executable. Libraries share symbol names
even when argument types differ. Before calling `Library::linked()`, ensure
that the linker and, for shared libraries, the loader select the trusted
library built with this module. Keep it loaded for the lifetime of all handle
copies and returned results. The file hashes in `metadata.json` help check the pair.

The module fixes the argument count at compile time. Pass `[]` for a function
with no arguments. The build flags select the method:

| Flags | Example | Result |
|---|---|---|
| `--rust` | `pricing.call([1250, 3, 2])` | An integer or Boolean, or the error status |
| `--rust --callback` | `pricing.visit([1250, 3, 2], \|total\| println!("{total}"))` | Calls the closure once on success. A Rust panic that unwinds resumes after the native call returns. |
| `--rust --host-function crate::price` | `library.call_with([3], lookup)` | Calls a Rust closure during the calculation. Return `None` to stop with status 5. |
| `--rust --batch` | `pricing.batch(&[[1250, 3, 2]], &mut totals)` | Writes one `i32` per row. On failure, `BatchError` gives the status and completed row count. |
| `--rust --owned-batch` | `pricing.owned_batch(&[[1250, 3, 2]])` | Returns a read-only array or an error status. |

With `--batch`, inputs and outputs stay owned by Rust. Pass an output slice with one
slot per input row. A length mismatch leaves the output untouched. Boolean
rows produce `0` or `1`.

## Python

Save as `client.py` and run `python3 client.py`:

```python
import ctypes
import sys
from pathlib import Path

name = {"win32": "oxid_library.dll", "darwin": "liboxid_library.dylib"}.get(
    sys.platform, "liboxid_library.so"
)
library = ctypes.CDLL(str((Path("dist/pricing-v1") / name).resolve()))
call = library.oxid_library_call_v1
call.argtypes = [ctypes.c_int32, ctypes.c_int32, ctypes.c_int32,
                 ctypes.POINTER(ctypes.c_int32)]
call.restype = ctypes.c_int32
total = ctypes.c_int32()
status = call(1250, 3, 2, ctypes.byref(total))
if status != 0:
    raise RuntimeError(f"Oxid call failed with status {status}")
print(total.value)
```

All three clients print `1875` and call the same shared-library bytes.

## Boolean results

An export such as `pub fn is_positive(value: i32) -> bool` produces
`oxid_library_call_bool_v1(int32_t value, uint8_t *out)`. Use `uint8_t` in C,
`u8` in Rust, or `ctypes.c_uint8` in Python. On success, the output byte is
`0` for `false` or `1` for `true`. A CPython package built with the Oxid
backend returns `False` or `True` directly.

## Look up values in the calling program

Use `--host-function` when Oxid needs a value from the caller during a
calculation. For example, an invoice can ask your application for the price
of each item. Save this as `invoice.ox`.

```oxid
pub fn price(item: i32) -> i32 {
    return 100 + item;
}

pub fn invoice(count: i32) -> i32 {
    let mut total = 0;
    let mut item = 0;
    while item < count {
        total = total + price(item);
        item = item + 1;
    }
    return total;
}
```

```sh
oxid --edition typed-preview library --export crate::invoice \
  --host-function crate::price --rust --kind static --output invoice-v1 invoice.ox
```

In an ordinary build, three items cost 303. In this library, every call to
`price` runs the function you supply. Save this Rust client as `bill.rs`.

```rust
#[path = "invoice-v1/oxid_library.rs"]
mod oxid_library;

fn main() {
    let library = unsafe { oxid_library::Library::linked() };
    let prices = [700, 250, 125];
    let lookup = |item: i32| prices.get(item as usize).copied();
    assert_eq!(library.call_with([3], lookup), Ok(1075));
    assert_eq!(library.call_with([4], lookup), Err(5));
}
```

```sh
rustc --edition=2021 bill.rs -L native=invoice-v1
./bill
```

The host function must be a different public Oxid function with one `i32`
parameter and an `i32` result. The export must call it directly or through
a helper. Oxid checks the original body even when you supply a host function.
Choose one of `--host-function`, `--callback`, `--batch` and `--owned-batch`.

For [C](../tests/fixtures/native_library/host.c) and
[Python](../tests/fixtures/native_library/host.py), use `oxid_library_host_v1`.
Pass the export arguments, your function, an optional context and a writable
`int32_t` output. A Boolean export writes 0 or 1. Each lookup receives the
context, an input and a temporary result pointer. Write one integer and
return zero. A nonzero return stops the call with status 5 and leaves the
final output unchanged. Previous actions by your function still take effect.

Lookups run synchronously on the calling thread. Keep callbacks and context
alive until return. Use separate state for concurrent calls or synchronize
access to shared state. Never retain a result pointer or let an exception
cross the C boundary. The Rust binding resumes an unwinding panic after the
native call returns. Oxid counts its own work, so the host must bound any
blocking work inside a lookup.

## Receive a result in a callback

Use `--callback` to pass each successful result to a function in your program.
Build the same `pricing.ox` in a fresh directory.

```sh
oxid --edition typed-preview library --callback --export crate::line_total \
  --profile release --output dist/pricing-visitor pricing.ox
```

Compile this C client with the header and library in `dist/pricing-visitor`.

```c
#include "oxid_library.h"
#include <inttypes.h>
#include <stdio.h>

static void add(void *context, int32_t value) {
    int64_t *total = context;
    *total += value;
}

int main(void) {
    int64_t total = 0;
    int32_t status = oxid_library_visit_v1(1250, 3, 2, add, &total);
    if (status != OXID_LIBRARY_OK) return 1;
    printf("%" PRId64 "\n", total);
    return 0;
}
```

This prints `1875`. The callback runs exactly once on the calling thread
before a successful call returns. An error skips the callback. A null callback
returns status `4`. The context is optional and stays yours. Keep the callback,
context and library alive until the call returns. Oxid stores neither pointer.

The last two arguments are a C function pointer and a context pointer.
The callback receives that context and an `int32_t` value, including `0` or
`1` for Boolean results. In Python use `ctypes.CFUNCTYPE(None, ctypes.c_void_p,
ctypes.c_int32)`. In Rust use `extern "C" fn(*mut std::ffi::c_void, i32)`.
Handle errors inside the callback. Never let a panic or exception cross the
C boundary. Calling the library again starts an independent invocation.

## Process a batch and release its buffers

Use `--batch` to calculate several results in one call. A completion function
can free the buffers even if a calculation fails.

```sh
oxid --edition typed-preview library --batch --export crate::line_total \
  --profile release --output dist/pricing-batch pricing.ox
```

Compile this C client with the header and library in `dist/pricing-batch`.
It prints `1875` and `900`.

```c
#include "oxid_library.h"
#include <inttypes.h>
#include <stdio.h>
#include <stdlib.h>

static void finish(void *context, int32_t status, uint64_t completed) {
    int32_t *totals = context;
    for (uint64_t i = 0; i < completed; ++i)
        printf("%" PRId32 "\n", totals[i]);
    if (status != OXID_LIBRARY_OK)
        fprintf(stderr, "Failed at row %" PRIu64 "\n", completed);
    free(totals);
}

int main(void) {
    const int32_t items[] = {1250, 3, 2, 450, 2, 1};
    int32_t *totals = malloc(2 * sizeof(*totals));
    if (!totals) return 1;
    return oxid_library_batch_v1(items, 6, 2, totals, finish, totals);
}
```

Pass the arguments in row order, the number of input integers, the number of
rows, a separate output array, the completion function and its context. Each
row takes `OXID_LIBRARY_ARITY` inputs and produces one `int32_t`. Boolean results
are `0` or `1`. Use aligned arrays with room for all rows. Empty arrays may be
null. A function with no parameters takes zero inputs for any number of rows.

Each batch shares one execution allowance. On error, only the first
`completed` results have been written. A null completion function returns
status `4` and leaves cleanup to the caller. Otherwise `finish` runs once on
the calling thread before return, including on invalid lengths, empty batches
and errors. It receives the context, the return status and the number of
completed rows. It can release both arrays and the context. Keep the function
and library loaded until return and handle any exceptions inside the callback.
Use separate buffers and contexts for concurrent calls.

## Keep a batch after the call

Use `--owned-batch` when the results must outlive the inputs. The library
asks the caller for storage, calculates every row and returns one read-only
array. A failed calculation frees that storage and leaves the result empty.

```sh
oxid --edition typed-preview library --owned-batch --rust --export crate::line_total \
  --profile release --output dist/pricing-owned pricing.ox
```

In Rust the generated module allocates the rows and releases them on drop.
You can move the result to another thread.

```rust
#[path = "dist/pricing-owned/oxid_library.rs"]
mod pricing;

fn main() {
    let library = unsafe { pricing::Library::linked() };
    let totals = library.owned_batch(&[[1250, 3, 2], [450, 2, 1]]).unwrap();
    std::thread::spawn(move || assert_eq!(&*totals, &[1875, 900])).join().unwrap();
}
```

In C start with a zero-initialized owner. The allocator receives a row count.
Return storage for that many `int32_t` values, aligned and separate from the
input and owner. Return null if allocation fails.

```c
#include "oxid_library.h"
#include <stdlib.h>

static void *reserve(void *context, uint64_t rows) {
    (void)context;
    return malloc(rows * sizeof(int32_t));
}
static void discard(void *context, void *data, uint64_t rows) {
    (void)context;
    (void)rows;
    free(data);
}

int main(void) {
    int32_t args[] = {1250, 3, 2, 450, 2, 1};
    oxid_results_v1 totals = {0};
    int status = oxid_library_owned_batch_v1(args, 6, 2, &totals, reserve, discard, NULL);
    if (status) return status;
    int valid = totals.rows == 2 && totals.data[0] == 1875 && totals.data[1] == 900;
    oxid_library_release_v1(&totals);
    return !valid;
}
```

Provide both callbacks, including for an empty batch. Zero rows need no
allocation. The maximum is 1,000,000 rows and all rows share the fuel limit.
A Boolean result occupies one `int32_t` per row, either `0` or `1`.

Release each successful nonempty result before unloading the library.
Keep the callbacks, allocator state and memory alive until release. A second
release of the same empty owner is harmless. Do not copy the owner or use
its data after release. Transfer it between threads only with exclusive
access and a thread-safe allocator. Callbacks must return normally.

The [Python example](../tests/fixtures/native_library/owned.py) shows how
to keep the `ctypes` callbacks and buffers alive through release.

## Errors and limits

Use the generated header for the selected function and delivery mode.
`oxid_library_abi_version()` returns `1`; keep the matching header and metadata
when loading a library with a different source signature.

| Status | Meaning |
|---|---|
| `0` | The call completed successfully. |
| `1` | Integer overflow. |
| `2` | Division or remainder by zero. |
| `3` | Execution allowance exhausted. |
| `4` | Invalid buffer, batch length or callback pointer. |
| `5` | The host function rejected an input or the allocator for `--owned-batch` returned null. |

In the default interface, errors leave the output unchanged. Supply live, writable storage
of the type and alignment specified in the generated header. Each invocation
has its own allowance, shared with its helper calls. `--fuel` selects `0` through `1000000`, with `1000000`
as the default.
`dev` uses O0 and `release` uses O2; both retain these checks.

Helpers can use `bool`, `i32`, `()`, conditions, loops and direct calls, including
declared source modules. Oxid code cannot receive function pointers, use references, own host resources, perform I/O or recurse through this interface. For an installable CPython extension using
this bounded scalar ABI, see [Python packages](PYTHON_PACKAGES.md). See the
[ABI contract](../rfcs/0074-scalar-native-libraries.md) for publication and limits.
