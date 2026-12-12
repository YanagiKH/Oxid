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

## Errors and limits

The generated header matches the selected function's exact argument list.
`oxid_library_abi_version()` returns `1`; keep the matching header and metadata
when loading a library with a different source signature.

| Status | Meaning |
|---|---|
| `0` | The result was written or delivered to the callback. |
| `1` | Integer overflow. |
| `2` | Division or remainder by zero. |
| `3` | Execution allowance exhausted. |
| `4` | Null or misaligned output pointer, or a null callback. |

In the default interface, errors leave the output unchanged. Supply live, writable storage
of the type and alignment specified in the generated header. Each invocation
has its own allowance, shared with its helper calls. `--fuel` selects `0` through `1000000`, with `1000000`
as the default.
`dev` uses O0 and `release` uses O2; both retain these checks.

Helpers can use `bool`, `i32`, `()`, conditions, loops and direct calls, including
declared source modules. Oxid code cannot receive function pointers, use references, own host resources, perform I/O or recurse through this interface. For an installable CPython extension using
this bounded scalar ABI, see [Python packages](PYTHON_PACKAGES.md). See the
[ABI contract](../rfcs/0074-scalar-native-libraries.md) for publication and limits.
