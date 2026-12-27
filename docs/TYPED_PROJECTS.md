# Native projects

Use Oxid's typed mode to check code, test local packages and build native
executables. Native project builds target Linux and macOS on x86_64 and ARM64.
Windows MSVC x64 supports process entry with binary streams and binary file I/O
in result programs. Both entry modes support hosted native builds.
Native builds require LLVM, Clang and LLD 19.1.7 for the build host;
Oxid selects that host's native target automatically.

To call an Oxid function directly from C, Rust or Python, see
[native libraries](NATIVE_LIBRARIES.md). The experimental `oxid library`
command builds a shared or static library from a file or library project.
You can also supply a function from the calling program, such as a price
lookup, for Oxid to use during a calculation.
For standard Python wheel and source-distribution builds that call the native
function directly, see [Python packages](PYTHON_PACKAGES.md).

## Create and run

```sh
oxid new hello --edition typed-preview
cd hello
oxid check
oxid run
oxid test
oxid build
./.oxid/bin/hello
```

The executable runs without the Oxid compiler or project sources. The generated
`oxid.toml` selects typed mode for later commands, so you only specify the edition
when creating the project.

## Windows projects

Windows MSVC x64 supports a single project without dependencies on a local NTFS or ReFS
drive. Open the Visual Studio x64 Native Tools Command Prompt with the Windows
SDK and complete LLVM 19.1.7 toolchain available:

```bat
oxid new hello --edition typed-preview
cd hello
oxid check
oxid run
oxid test
oxid build --profile release
.oxid\bin\hello.exe
```

New Windows projects select result entry. For an existing project, set
`entry-mode = "result"` under `[build]`. Native programs support `bool`, `i32`
and `()` functions, conditions and `while` loops. For a long-running native
program, set `policy = "hosted"` under `[execution]`. Use
`std::fs::File` with byte arrays or slices for [binary files](../spec/typed-preview.md#native-files).
Declared tests use bounded pure functions and require a no-argument `fn main() -> i32`:
zero passes and any other value fails. Checking and reference execution retain
their existing language scope.

Use the exact letter case declared by each module. Child modules cannot pass
through symbolic links or junctions. Network paths, other filesystems,
multi-package dependencies, workspace projects and source bundles are unsupported.
See [Windows native programs](windows-native.md)
for tool setup and the [module contract](../spec/typed-preview.md#bounded-typed-projects)
for source limits and path rules.

## Everyday commands

| Command | Result |
|---|---|
| `oxid check` | Check the project without running it. |
| `oxid run` | Run its entry point. |
| `oxid test [--filter NAME] [--jobs N]` | Run tests declared in `oxid.toml`. |
| `oxid test --doc` | Run examples in library documentation. |
| `oxid test --list` | List selected test names without running them. |
| `oxid build` | Build an executable under `.oxid/bin/` using project settings. |
| `oxid build --profile release` | Build with native optimization enabled. |
| `oxid build --timings` | Show how much time each build stage takes. |
| `oxid fmt src/main.ox` | Print formatted source; add `--check` to check formatting. |
| `oxid fmt --check` | List files in the project that need formatting. |
| `oxid fmt --write` | Apply formatting to project source files. |
| `oxid doc` | Generate public API documentation under `.oxid/doc/`. |
| `oxid lsp --stdio` | Check, format and navigate your code in the editor. |
| `oxid lock` | Record local dependency inputs in `oxid.lock`. |
| `oxid doctor --native` | Check the native tools, SDK and project configuration. |

Use `oxid test --jobs 4` to run up to four tests at a time. The runner reports results in the usual order. Omit `--jobs` to run tests one at a time.
Use `oxid test --filter smoke` to run tests with `smoke` in their name.
In a workspace, `--filter apps/server::smoke` selects by member path and test name.
Combine `--list` with `--filter` to see the matching tests before running them.

To test that Oxid rejects an invalid program, declare the test with its expected
diagnostic code in `oxid.toml`.

```toml
[tests]
use_after_move = { path = "tests/use_after_move.ox", compile-error = "E0310" }
```

`oxid test` checks this source without running it. The test passes when the
compiler reports exactly the expected name resolution, type or ownership error
in the declared file. Missing files and syntax errors still fail the test.

The commands find `oxid.toml` above the current directory. Build failures preserve
the previous executable. `fmt` with a file path prints its result to stdout.
Use `oxid build --timings --workspace` to measure a workspace build.
Both project formatting commands cover the entry, its modules and the tests
declared in `oxid.toml`. Add `--workspace` to select every member or `-p NAME`
to select one.

### Split a large program into modules

Run `oxid check`, `oxid run` and `oxid build` from the project directory so
Oxid reads `oxid.toml`. Each source file can contain up to 1 MiB and 100,000
tokens, including comments and whitespace. A project can load up to 256 files,
8 MiB and 1,600,000 tokens across the entry, its modules and dependencies.
Passing a source file directly keeps the smaller limits for the entire input.
See the [compiler limits](../spec/typed-preview.md#bounded-typed-projects) for
syntax, verification and native build limits.

## Measure a native program

Build the program first. Use `oxid build --timings` to see how long compilation
takes. Then run the executable with `oxid profile` to measure its runtime.

```sh
oxid build --profile release
oxid profile .oxid/bin/hello
oxid profile --json hello.json .oxid/bin/hello
```

On Windows, use `.oxid\bin\hello.exe`. Supply the path to an executable you
trust. Relative paths start in the working directory. Pass the program's
arguments after `--`, for example `oxid profile .oxid/bin/reader -- "input file.txt"`.

The program runs once with the current working directory, environment and
standard streams. Its exit code is returned to the caller. On Linux and macOS,
a program terminated by a signal returns 128 plus the signal number.

The summary goes to standard error. Use `--json` with a new file name to keep
the report separate from program output. An existing file stops the command
before the program starts. The report omits arguments and environment values.

| JSON field | Meaning |
|---|---|
| `elapsed_us` | Elapsed microseconds including process startup and time spent waiting. |
| `user_cpu_us` | CPU microseconds spent running user code. |
| `system_cpu_us` | CPU microseconds spent in the operating system. |
| `peak_resident_bytes` | Peak resident memory reported by the OS, or peak working set on Windows. |
| `exit_code` | Exit code, or `null` when a signal ended the program. |
| `signal` | Unix signal number, or `null` for a normal exit. |

CPU time includes all threads and can exceed elapsed time. Peak memory
includes startup overhead. On Linux and macOS the OS may include work done by
children the program waited for. Windows reports the launched process alone.
Repeat runs with identical inputs on the same machine when comparing builds.

### Find where time is spent

On Linux, build with `--instrument-functions` and run the program with
`--functions`. Each invocation runs your program once.

```sh
oxid build --profile release --instrument-functions
oxid profile --functions .oxid/bin/hello
oxid profile --functions --json calls.json .oxid/bin/hello
```

The table lists functions by time spent inside each one, starting with the
slowest. The JSON report adds a `functions` array.

| Field | Meaning |
|---|---|
| `name`, `file`, `line` | Function name and location of its definition |
| `calls`, `completed` | Calls started and calls that returned |
| `self_ns` | Elapsed nanoseconds excluding calls to other measured functions |
| `total_ns` | Elapsed nanoseconds including those calls |

For example, if `main` takes 10 ms and spends 7 ms in `read_data`, its own
time is 3 ms. A recursive call contributes to the total of each caller.
Only completed calls add time. Waiting for I/O and work done by runtime
helpers count toward the calling function. Generic specializations can
produce separate rows for the same source definition.

The program keeps its usual output and exit code. The profiler collects
counters when the process exits normally. A signal can prevent collection.
Use `--reproducible` when building to keep local directory names out of the
report. Rebuild without `--instrument-functions` to measure normal performance.

## Edit with live diagnostics

Configure your editor's language server command as `oxid lsp --stdio` and use
the `oxid` language ID for `.ox` files. The server reads `oxid.toml`, checks open
buffers together with their modules and dependencies, and reports type and
ownership errors before saving. It also provides document formatting. LLVM is
not required, and checking does not run your program or write formatted source.

With Neovim 0.11 or later, add this to your configuration:

```lua
vim.filetype.add({ extension = { ox = 'oxid' } })
vim.lsp.config('oxid', {
  cmd = { 'oxid', 'lsp', '--stdio' },
  filetypes = { 'oxid' },
  root_markers = { 'oxid.toml', '.git' },
})
vim.lsp.enable('oxid')
```

Use `:lua vim.lsp.buf.format()` to format the current buffer. Save it normally
when ready. For standalone files, add `--edition`, `typed-preview` to the command
arguments. Files must already exist on disk; untitled buffers are unsupported.

Use `:lua vim.lsp.buf.definition()` to jump from a function call or a local
variable use to its declaration. `:lua vim.lsp.buf.document_symbol()` lists the
current file's declarations. In a project or workspace, use
`:lua vim.lsp.buf.workspace_symbol('name')` to search declarations by name.
These operations read unsaved buffers too; import aliases and function privacy
follow the compiler's ordinary namespace rules.

Use `<C-x><C-o>` in Neovim for name completion. Suggestions include keywords,
functions, types, import aliases and variables visible in the current block.
They follow unsaved text and replace the name around the cursor.
Type `crate::` or `crate::helper::` for visible module names, functions and types.
This also works with unsaved declarations, partial names and unfinished `use`
declarations, including an existing `as alias`.
Type `State::` for a local or imported enum to list its variants. You can also
use its full path, such as `crate::response::State::`.

Type `point.` to complete fields of a record parameter (`Point`, `&Point`, or
`&mut Point`), or a local initialized directly with `Point { ... }`. Field names
follow unsaved declarations and module visibility. Partial names replace the
whole identifier, including when the cursor is in its middle.

A local can also take its type from a function. If `first` returns `&Point`,
type `point.` after `let point = first(&pair);` to see the visible fields.
Inside `first`, type `return &pair.` to choose the field to borrow. This
also works with mutable borrows. A call returning `f32` or `f64` gives
the local the corresponding floating-point methods.

For a record inside another record, type `row.place.point.` to list the
fields of `point`. Each field must be visible where you type. Type aliases
introduced by `use ... as ...` are resolved in the module that declares the
field. Use concrete record types for the intermediate fields. The final
record may have explicit scalar type arguments.

For generic records, specify the scalar type arguments. For example, type
`point.` after declaring a parameter `point: &Point<i32>` or a local such as
`let point = Point::<i32> { x: 20, y: 22 };`. Local names, imports, aliases
and full paths such as `crate::model::Point<i32>` all work. The editor skips
field suggestions when it would have to infer type arguments.

After `let distance = 9.0f32;`, type `distance.` to list `sqrt()`, `to_bits()`,
`to_f32()` and `to_f64()`. The editor shows each result type and keeps any
parentheses you already typed. This also works for `f32` and `f64` parameters
and visible fields such as `row.position.x.`.

Workspace checks include every member and declared test entry. Dependencies are
resolved offline; prepare Git dependencies with ordinary project commands first.
Manifests and lockfiles are read from disk. Diagnostics reflect editor source
buffers and do not replace `oxid check --frozen` for saved-input verification.
Use Go to Definition on a named type, a record or field in a constructor or
destructuring pattern, or a variant in a constructor or `match` arm. In a
type-correct project, you can jump to each field in a read, assignment or
borrow, such as `&settings.display`. Type arguments and type parameters link to
their declarations. Navigation follows visible imports and reads unsaved source. See the [language server contract](../rfcs/0065-typed-language-server.md)
and [navigation scope](../rfcs/0066-editor-symbol-navigation.md).

Hover over a function call to see its signature, or over a parameter, local
binding or record field to see its declaration. Hover reads unsaved changes in
open project files.

When calling a function in your project, use your editor’s signature help to
see its parameter names and types. The editor highlights the parameter at your cursor.

Use Rename Symbol on a local variable, parameter or pattern binding to update
its declaration and uses. A rename is refused if the new name would make a
reference resolve to another variable.

Use Find References on a function or one of its calls to see calls and imports
that resolve to the same declaration, including calls through import aliases.
Select an enum variant to find its constructors and `match` arms, including
uses through aliases and different type arguments. Select a record field to
find initializers, patterns, reads, assignments and borrows. Field searches
require the project to pass type checking. Select a parameter, local variable
or pattern binding to see where that binding is used in its function.

## Inspect a Rust project before porting it

With the project's Cargo toolchain installed, run `oxid migrate rust`. You can also
pass a project directory or its `Cargo.toml`. The report lists workspace members,
targets and direct dependencies. It flags build scripts, procedural macros and
native library interfaces, and gives file and line locations for constructs
such as unsafe blocks, trait bounds, mutable globals and async functions.
It checks target files and local modules for paths to threads and synchronization
in `std`, `core` and `tokio`, including grouped and renamed imports. The report
shows the first location for each kind of finding in each file. Review aliases,
macro expansions and generated code separately. Add
`--message-format=json` to save the details for another tool. The command reads
Cargo metadata offline. It leaves the project files unchanged and does not
build Rust code.

### Convert standalone Rust functions

Save these Rust functions in `range.rs`.

```rust
pub fn clamp(x: i32, low: i32, high: i32) -> i32 {
    if x < low { low } else { at_most(x, high) }
}

fn at_most(x: i32, high: i32) -> i32 {
    if x > high { high } else { x }
}
```

```sh
oxid migrate rust --emit-oxid range.rs
```

The command prints a complete, type-checked Oxid module. Save it to a new
`range.ox` file alongside your entry file. Add `mod range;` and call
`crate::range::clamp(9, 0, 5)` to get `5`. The converter reads a single file
without running Cargo or compiling the Rust code. Start with valid Rust and
compare both versions with your own tests.

Use `i32` and `bool` parameters and results, comparisons, logical operators
and a final expression or `return`. Public functions stay public. Functions can
call each other directly by name within the same file, including recursive
calls and calls to functions declared later.

Use `let mut` for a local that changes. The converter supports assignments,
`if`, `while`, integer ranges such as `for i in 0..n`, `break` and `continue`.
A conditional result needs both `if` and `else` branches. For example, save
this function in `total.rs`.

```rust
pub fn total(n: i32) -> i32 {
    let mut sum = 0;
    for i in 0..n {
        if i % 2 == 0 { continue; }
        sum += i;
    }
    sum
}
```

```sh
oxid migrate rust --emit-oxid total.rs --checked-arithmetic
```

The converted `total(6)` returns `9`. Use `--checked-arithmetic` to translate
addition, subtraction, multiplication, division, remainder and negation of
variables. This also covers `+=`, `-=`, `*=`, `/=` and `%=`. Oxid checks
integer overflow in optimized builds. Review code that depends on Rust's
wrapping or panic behavior before porting it.

If a library splits helpers into private modules, pass its root file with
`--modules`. For example, save the following as `lib.rs` next to `range.rs`.

```rust
mod range;
use crate::range::clamp as limit;

pub fn percent(value: i32) -> i32 {
    limit(value, 0, 100)
}
```

```sh
oxid migrate rust --emit-oxid --modules lib.rs
```

The resulting Oxid module exports `percent`. Calling `percent(120)` returns
`100`. Helpers in private modules get unique private names. Direct calls can
use local names, `crate::`, `self::`, `super::` and named function imports.

Use inline modules or one file per module (`name.rs` or `name/mod.rs`).
A conversion can include up to 32 modules nested up to eight levels deep.
Use regular files and directories. Public root modules, re-exports, wildcard
or grouped imports, external crates and custom file paths need manual review.

The command rejects the entire input if a function needs manual changes.
Examples include methods, indirect calls, calls to external functions,
mutable parameters, borrowed values, inclusive ranges, labeled loops, lifetimes,
trait bounds, unsafe blocks, attributes, documentation comments and macros. Ordinary
comments are omitted. Each file can contain up to 64 KiB of source, 256 Rust
tokens and 24 nested groups.

### Convert a Cargo library and its local dependencies

For a library that calls other crates in the same workspace, select the package
that exposes the functions you want to use. For example, if `pricing` calls a
local `rates` library, run this from the workspace root.

```sh
oxid migrate rust --emit-oxid --cargo-lib pricing/Cargo.toml --checked-arithmetic
```

Save the output as `pricing.ox`. If the library exported `pub fn total`, add
`mod pricing;` to the Oxid entry file and call `crate::pricing::total` with the
same arguments. Public functions in the selected library root keep their names.
Other functions become private helpers. Cargo dependency aliases and custom
library names work, and a shared dependency is included once.

Use a trusted workspace with a current `Cargo.lock` and dependencies available
offline. The command reads Cargo's locked dependency graph. It does not run
build scripts or tests. It converts the library target, leaving binaries,
tests and development dependencies out of the output.

The same function and module rules apply. Up to 16 Rust 2018, 2021 or 2024
libraries can participate. Use unconditional path dependencies between workspace
members and keep each library source inside its package. Public modules in a
dependency can supply functions. Build scripts, procedural macros, native links,
optional dependencies and target-specific dependencies need manual review.
If any library fails conversion, the command reports the error and emits no code.

## Generate API documentation

```sh
oxid doc
```

Open `.oxid/doc/index.html` in a browser to read the project's public functions,
generic parameters, structs and enums. Place `///` descriptions directly above
declarations or fields, and use `//!` at the start of a module. Descriptions are
shown as plain text; private declarations and function bodies are omitted.

Use `oxid doc --workspace` for every workspace member or
`oxid doc --package math` for one member. The selected APIs share one page at
the workspace root. Locking options such as `--frozen` also apply. All selected
packages are checked before replacing a page; checking or file publication
failures preserve the previous page. The command generates documentation without running the program.

Use `oxid doc --versioned --frozen` to keep a separate HTML page for the
package version in `oxid.toml`. For a workspace member, run
`oxid doc --versioned --package math --frozen`. Open or share
`.oxid/doc/versions/math/1.2.3/index.html`, using your package name and version.

### Test library examples

In `src/lib.ox`, mark a runnable example with `oxid,test` and return zero
from `main` when the example succeeds.

````oxid
/// Double an integer.
/// ```oxid,test
/// fn main() -> i32 {
///     if double(21) == 42 { return 0; }
///     return 1;
/// }
/// ```
pub fn double(value: i32) -> i32 { return value * 2; }
````

Run `oxid test --doc` in the library, or `oxid test --doc --workspace` to
check every library in a workspace. Use `--list` to see file names and line
numbers, then `--filter lib.ox` to select examples. Add `--frozen` to verify
the locked dependencies offline.

Each example runs separately in the library root with a step limit. Use
`///` or `//!` on every line in the library or its public modules. Keep
`main` inside the example and use the library's existing modules. Ordinary
`oxid` blocks are for display only. Generating API pages never runs examples.

## Project settings

```toml
[project]
name = "hello"
edition = "typed-preview"
entry = "src/main.ox"

[build]
backend = "llvm"
profile = "dev"
entry-mode = "process"
reproducible = true

[tests]
smoke = "tests/smoke.ox"
```

A process entry is `fn main() -> i32`; return zero for success.
`reproducible = true` uses project-relative paths in native error messages.

Use `std::io::write_stderr(&bytes)` to write messages to
standard error. It returns `WriteSomeStatus::Written(count)` or
`WriteSomeStatus::Error(code)`. Handle short writes by passing the remaining
bytes in the next call. `std::io::write_some` writes to standard output.

Import `enable_termination_notifications` and `termination_requested` from
`std::process`. Call `enable_termination_notifications()` from a process entry
to receive SIGINT and SIGTERM on Linux and macOS, or Ctrl+C and Ctrl+Break in a
Windows x64 console. If it returns true, poll
`termination_requested()` between work items and return from `main` to close
files and release other owned values.
Import `wait_for_termination` from `std::process` to wait when there is no work
ready. Pass a timeout in milliseconds. It returns true after a notification and
false when the wait expires. A zero timeout polls immediately. Negative timeouts
and calls before enabling notifications return false immediately.

Enable notifications before using `std::process::wait_for_stdin(1000)` to wait
up to one second for input. On Windows x64, redirect input from a file or pipe.
The wait returns true when a read can proceed, including when the input closes. A timeout, termination notification,
or unavailable input returns false. Check `termination_requested()` to decide
when to exit. Pass zero to check immediately.

## Start and stop a child process

On Linux with glibc 2.34 or newer, import `spawn`, `try_wait` and `terminate`
from `std::process`. Pass an absolute executable path with arguments separated
by zero bytes. A final separator adds an empty argument.

```oxid
let command = b"/usr/bin/printf\0%s\\n\0hello world";
let started = spawn(&command);
```

Match `started` as `std::fs::OpenResult`. The `Opened` case contains an owned
`File` representing the child. The program receives the current directory,
environment and standard streams. It starts directly without a shell or
a PATH search. The command can contain up to 64 arguments and 4,095 bytes
including separators. Use a trusted executable and validate arguments
before assembling the command. Reject embedded zero bytes in individual
arguments.

| Call | Result |
| --- | --- |
| `try_wait(&mut child)` | `ReadSomeStatus::Error(11)` while running. `Data(code)` after exit. Repeated calls return the same code. |
| `terminate(&mut child)` | `FileStatus::Ok` after sending SIGTERM or if the child has already exited. |
| `close(&mut child)` | Kills a still-running child with SIGKILL and waits for it. Dropping the handle does the same. |

A child terminated by a signal returns 128 plus the signal number. Other
errors carry the operating system error number. Error 38 means this build
lacks child process support. The process must keep the default SIGCHLD
disposition and leave child collection to Oxid. Only the direct child is
managed. See [Retry a command](../apps/retry/README.md) for timeouts,
graceful shutdown and cancellation.

## Reading environment variables

In a process entry, import `std::env::read_variable` and
`std::io::ReadSomeStatus`. Pass the variable's name and a separate mutable byte buffer.

```oxid
let name = b"TERM";
let mut value = b"                                ";
let received = read_variable(&name, &mut value);
```

`Data(n)` means the first `n` bytes are available. An empty value returns
`Data(0)`. A missing variable returns `Eof`. The buffer stays intact if the
name is invalid or the value does not fit. Names are ASCII and may contain up
to 255 bytes. The largest value this call copies is 32 KiB.

## Measuring elapsed time

Import `monotonic_millis` from `std::time`. Save a reading before your work
and subtract it from a later reading to get elapsed milliseconds as an `i64`.
Check both readings for `-1`, which means the clock is unavailable. It works
on Linux and macOS with x86-64 or ARM64, and on Windows with x86-64. Changes
to the system date and time do not affect the readings.

For timestamps, import `unix_millis` from `std::time`. It returns an `i64`
counting milliseconds since midnight UTC on January 1, 1970. The smallest
`i64` value means the clock is unavailable.

To write timestamped JSON events, use the logging package. [Structured logging](../packages/logging/README.md).

Use `sleep_millis(100)` from `std::time` to pause the current thread for
about 100 milliseconds. It returns true when the wait completes. Zero completes
immediately. A negative duration or a failed wait returns false.
On Windows, use the default result entry for native programs that use these functions.

## Drawing repeatable random numbers

Add the [seeded random library](../packages/random/README.md) as a dependency
and use `seeded(42u32)` to create a generator. Call `below(&mut generator, 100u32)`
to draw a number from 0 to 99. Reuse the seed to repeat the same sequence. Call
`std::random::try_u32()` for a seed from the operating system. It returns a nonnegative `i64` or `-1` when unavailable.

## Reading and writing file buffers

Use `open_regular_read(&path)` from `std::fs` to read a regular file.
It returns `OpenResult::Opened(file)` or an error. On Linux and macOS it
rejects named pipes immediately, even when the path is a symbolic link.
Use `open_read(&path)` when you want to read from a pipe.

Use `std::fs::open_async(&path)` to read a regular file while your program
does other work. The file opens synchronously. A worker then reads up to
16 KiB at a time. Call `try_read_some(&mut file, &mut bytes)` to check for
data. If it returns `ReadSomeStatus::Error(11)`, the buffer is unchanged.
Do other work or call `read_some` to wait for the next bytes. To wait up
to 500 milliseconds without consuming data, call
`wait_readable(&mut file, 500)`. It returns `FileStatus::Ok` when a read
can report bytes, EOF or a file error. A timeout returns
`FileStatus::Error(11)`.

Read only the first `n` bytes after `ReadSomeStatus::Data(n)`. Keep reading
until `ReadSomeStatus::Eof`. Closing the file stops further reads and waits
for any read in progress. Each program can keep up to eight such files open.
See the [file operations](../spec/typed-preview.md#native-files) for limits
and errors.

Use `open_append(&path)` from `std::fs` to add bytes at the end of a file.
It creates the file when needed and preserves existing contents.

Use `create_new(&path)` to acquire a new file without overwriting an existing
one. The existence check and creation happen together. An existing file returns
`OpenResult::Error(17)` on Linux, macOS and Windows.

Use `std::fs::try_open_locked(&path)` when several processes update the same
local file. It opens a regular file for reading and writing, creating it if
needed and keeping existing bytes. If a competing process holds the lock,
the call returns `OpenResult::Error(11)` without waiting for the lock.
Retry later or report that the file is busy.

Keep the returned `File` open while working. Call `sync_all` if you need to
flush writes, then `close` to release the lock. Leaving scope also releases
it. All writers should use the same locking protocol. Keep the file in place
while it is locked. Replacing the path can let another process lock a
different file.

Add the [file I/O library](../packages/file_io/oxid.toml) as a local dependency
and import `read_exact` and `write_all` through its dependency name. `read_exact`
fills a mutable byte slice or reports how many bytes it read before EOF.
`write_all` continues until the slice is written or a write makes no progress.
Both functions report the number of bytes transferred and the system error code
if an I/O error occurs.
`copy` uses a nonempty buffer you provide, reads until EOF and returns the
number of bytes written. It leaves both files open and reports read or write
failures with the byte count so far.

For an asynchronous file, use `read_exact_until` from the same library.
Pass a deadline in milliseconds from `std::time::monotonic_millis`.
`TimedRead::Complete` means the buffer is full. Both
`TimedRead::TimedOut(n)` and `TimedRead::EndOfFile(n)` leave the first
`n` bytes available to you. After a timeout you can resume with the rest
of the buffer and a new deadline. `TimedRead::Error(error)` includes
`error.transferred` and `error.code`. See the
[file worker](../apps/file-worker/README.md#limit-time-spent-reading-each-file)
for a command-line example.

## Connect to an IPv4 server

Run the [local listener](#accept-local-tcp-connections) below in one
terminal, then run this client in another. It returns 0 when connected,
1 when it runs out of retries, or 2 on failure. The socket closes when
the function returns.

```oxid
use std::fs::FileStatus;
use std::fs::OpenResult;
use std::net::connect_ipv4;
use std::net::poll_connect;
use std::time::sleep_millis;

fn main() -> i32 {
    let address = b"127.0.0.1:7878";
    let started = connect_ipv4(&address);
    match started {
        OpenResult::Opened(handle) => {
            let mut stream = handle;
            let mut tries = 500;
            while tries > 0 {
                let status = poll_connect(&mut stream);
                match status {
                    FileStatus::Ok => { return 0; },
                    FileStatus::Error(code) => { if code != 11 { return 2; } },
                }
                sleep_millis(10);
                tries = tries - 1;
            }
            return 1;
        },
        OpenResult::Error(code) => { return 2; },
        OpenResult::MemoryLimit => { return 2; },
        OpenResult::AllocationFailed => { return 2; },
    }
}
```

After a successful poll, use `std::fs::read_some` and `std::fs::write_some`
on the stream. To stop a pending attempt, call `std::fs::close(&mut stream)`.
Use a numeric IPv4 address and a port from 1 to 65535. This client sends
[plain TCP](../spec/typed-preview.md#outbound-tcp) traffic. Keep passwords
and other private data off the connection.

### Verify a TLS server on Linux

For an encrypted connection, replace both uses of `connect_ipv4` in the
client above with `connect_tls_ipv4`. Set the address to a TLS server whose
certificate lists that IP address. For example, use `b"127.0.0.1:8443"`
with the [HTTPS counter](../apps/counter-service/README.md#use-https-on-linux)
if its certificate includes `IP:127.0.0.1`.

For a server with a DNS name, use `std::net::connect_tls_host` instead.
Pass the name and port together, for example `b"api.example.com:443"`.
Oxid looks up the name with the system resolver, connects to the first IPv4
address and verifies the certificate against the original name. The lookup
can block. Use the numeric API for certificates issued to an IP address.

To keep working while the system looks up a name, call
`std::net::connect_tls_host_async` with the same address. Call
`std::net::poll_connect` on the returned file until it succeeds. Error 11
means the lookup, connection or TLS handshake is still pending. Other errors
end the attempt. Close the file to cancel. If all eight lookup slots are
busy, opening the file returns error 11. Try opening it again later.

Install the OpenSSL 3 development headers before building the client.
OpenSSL checks the system trust store. For a private server, set
`SSL_CERT_FILE` to a PEM file containing the trusted CA certificate.
Wait for `poll_connect` to succeed before sending data. Error 71 means the
handshake failed. Check the certificate chain, expiration and server name or IP address.
See [TLS client behavior](../spec/typed-preview.md#tls-clients-on-linux).

## Accept local TCP connections

Use `std::net::listen_loopback(port)` to listen on `127.0.0.1`. Choose a
free port between 1 and 65535. Only programs on the same machine can
connect. Other local users can connect too, so authenticate clients before
sharing private data.

Try the [counter service](../apps/counter-service/README.md) to handle several
HTTP requests at once and save updates between restarts.

This program waits up to five seconds for a connection on port 7878.
It returns 0 after accepting one client, 1 on timeout, or 2 on failure.

```oxid
use std::net::listen_loopback;
use std::net::try_accept;
use std::fs::OpenResult;
use std::fs::FileStatus;
use std::fs::wait_readable;

fn main() -> i32 {
    let bound = listen_loopback(7878);
    match bound {
        OpenResult::Opened(handle) => {
            let mut listener = handle;
            let ready = wait_readable(&mut listener, 5000);
            match ready {
                FileStatus::Error(code) => {
                    if code == 11 { return 1; }
                    return 2;
                },
                FileStatus::Ok => {},
            }
            let incoming = try_accept(&mut listener);
            match incoming {
                OpenResult::Opened(client) => { return 0; },
                OpenResult::Error(code) => { return 2; },
                OpenResult::MemoryLimit => { return 2; },
                OpenResult::AllocationFailed => { return 2; },
            }
        },
        OpenResult::Error(code) => { return 2; },
        OpenResult::MemoryLimit => { return 2; },
        OpenResult::AllocationFailed => { return 2; },
    }
}
```

Use `std::fs::read_some` and `std::fs::write_some` on an accepted client.
Both return immediately. Keep any unsent bytes after a short write.
Error 11 means the operation would block. Handle another client or try
again later. Use `wait_readable` on a client to wait for data or EOF.
Closing the listener leaves accepted clients connected. See the
[socket rules](../spec/typed-preview.md#loopback-tcp).

### Serve HTTPS on Linux

Install the OpenSSL 3 development headers before building Oxid or your native
program. Use `std::net::enable_tls(&mut listener, &path)` before the first
`try_accept`. The path points to a PEM file containing a certificate chain
and its matching unencrypted private key. Keep this file outside your project.
Only start accepting clients after `FileStatus::Ok`. On error, close the
listener. See the [HTTPS example](../apps/counter-service/README.md#use-https-on-linux).

Handshake progress happens during reads and writes. On error 11, give other
clients time to run and retry the operation. Retry a pending write with the
same bytes. Close the connection if the handshake fails or the deadline
expires.

### Use SQLite on Linux

Install SQLite 3.31 or later and its development headers before building
Oxid or a native program. On Debian or Ubuntu the package is `libsqlite3-dev`.
Open a file with `std::sqlite::open`. For a temporary database, pass
`b":memory:"`.

```oxid
use std::sqlite::open;
use std::sqlite::execute;
use std::sqlite::query_i32;
use std::fs::OpenResult;
use std::fs::FileStatus;
use std::io::ReadSomeStatus;

fn main() -> i32 {
    let path = b":memory:";
    let opened = open(&path);
    match opened {
        OpenResult::Opened(handle) => {
            let mut database = handle;
            let create = b"CREATE TABLE items(id INTEGER PRIMARY KEY)";
            let created = execute(&mut database, &create);
            match created {
                FileStatus::Ok => {},
                FileStatus::Error(code) => { return 2; },
            }
            let count = b"SELECT count(*) FROM items";
            let rows = query_i32(&mut database, &count);
            match rows {
                ReadSomeStatus::Data(value) => { return value; },
                ReadSomeStatus::Eof => { return 3; },
                ReadSomeStatus::Error(code) => { return 4; },
            }
        },
        OpenResult::Error(code) => { return 1; },
        OpenResult::MemoryLimit => { return 1; },
        OpenResult::AllocationFailed => { return 1; },
    }
}
```

Use one trusted SQL statement per call. The interface does not bind parameters.
Keep user input out of SQL text. `execute` takes a statement without result
columns. `query_i32` reads one integer or returns `Eof` for an empty result.
Extra rows, multiple columns and out-of-range values return errors.

Use `BEGIN IMMEDIATE`, `COMMIT` and `ROLLBACK` to group writes. A busy
database returns an error so your application can retry later. See the
[shared counter](../apps/counter-service/README.md#use-sqlite-on-linux)
and the [SQLite API](../spec/typed-preview.md#sqlite-connections).

### Run a query in the background

Use `start_query_i32` for a single integer or `start_execute` for a statement
without result columns. Once a statement starts, you can handle other work
before calling `poll`. This example returns 42.

```oxid
use std::fs::FileStatus;
use std::fs::OpenResult;
use std::io::ReadSomeStatus;
use std::sqlite::open;
use std::sqlite::poll;
use std::sqlite::start_query_i32;
use std::time::sleep_millis;

fn main() -> i32 {
    let path = b":memory:";
    let opened = open(&path);
    match opened {
        OpenResult::Opened(handle) => {
            let mut database = handle;
            let sql = b"SELECT 6 * 7";
            let started = start_query_i32(&mut database, &sql);
            match started {
                FileStatus::Ok => {},
                FileStatus::Error(code) => { return 2; },
            }
            while true {
                let result = poll(&mut database);
                match result {
                    ReadSomeStatus::Data(value) => { return value; },
                    ReadSomeStatus::Eof => { return 3; },
                    ReadSomeStatus::Error(code) => {
                        if code != -1 { return 4; }
                        sleep_millis(1);
                    },
                }
            }
            return 5;
        },
        OpenResult::Error(code) => { return 1; },
        OpenResult::MemoryLimit => { return 1; },
        OpenResult::AllocationFailed => { return 1; },
    }
}
```

Each connection accepts one statement at a time. Use separate connections
for concurrent work. Up to eight can use background workers. If you need
to stop a query, call `std::sqlite::cancel(&mut database)` and keep polling
until the result arrives. See [background statements](../spec/typed-preview.md#background-statements)
for error codes and transaction behavior.

## Build profiles

```sh
oxid build --profile dev
oxid build --profile release
```

`dev` builds without optimization (`-O0`); `release` enables optimization
(`-O2`) for both the program and its runtime. Both preserve checked arithmetic,
bounds checks and the selected execution policy. `bounded` is an alias for `dev`.
Source-level line information can be enabled separately with `--debug-info`.

For programs using owned values, `release` omits function bodies that cannot be
reached from the entry point. Every declared function still undergoes the full
type, ownership and native resource checks. `dev` retains the complete output.

The command-line profile overrides `[build] profile` in the selected package.
Omitting both uses `dev`. A workspace uses each selected member's setting;
`--profile` overrides every selected member. Dependency settings do not change
the importing application's profile. All profiles write the same output path,
so copy an executable elsewhere if you need to keep both builds.

Profiles also work with `--incremental` and `--reproducible`. Switching between
`dev` and `release` selects a different cached program object. Switching between
`dev` and `bounded` can reuse the same object.
[Build profile details](../rfcs/0040-native-build-profiles.md).

### Export a native library

In a package with `kind = "lib"`, build a shared library from a public function
that takes `i32` arguments and returns `i32` or `bool`.

```sh
oxid lock
oxid library --export crate::line_total --output pricing-v1 --frozen
```

For workspace selection, static libraries, Rust bindings and Python calls,
see [Call Oxid from C, Rust and Python](NATIVE_LIBRARIES.md).

## Debug a program

```sh
oxid build --debug-info
gdb .oxid/bin/hello
```

In GDB, use `break main`, `break src/main.ox:2`, `run`, `next` and `backtrace`
to stop in Oxid source and inspect the call stack. Source files must be available
to show their text. The executable still runs after those files are removed.
Use `info args`, `info locals` and `print name` to inspect scalar parameters and
initialized local variables. This includes integer widths, floating-point values,
booleans and characters. Variables follow their source block's scope.

Set `debug-info = true` under `[build]` to keep line information enabled.
`--debug-info` and `--no-debug-info` override the selected package's setting;
workspace builds apply the command-line choice to every selected member.
Both `dev` and `release` support it. Optimized builds can fold or remove source
lines, functions and values. A value without a recoverable machine location
appears as `<optimized out>`; this can also happen to an SSA value in `dev`.
Nonempty, non-generic Copy records with only numeric scalar fields also support
`print point`, `print point.x` and `ptype point`, including by-value parameters
and independently modified copies. Records containing booleans, characters,
unit, nested values or resources are omitted as a whole. Other owned values and
references are not yet described for variable inspection.

`--reproducible` keeps debug paths relative to the project or workspace root.
Run the debugger from that root after moving the project, or configure its source
search path. Debug and non-debug builds use different cached program objects.

## Local dependencies

```toml
[dependencies]
math = "../math"
```

The library needs its own typed project manifest and a `src/lib.ox` entry.
Import public items with `use crate::math::answer;`. Each package keeps its own
module root and visibility.

On Linux and macOS, dependencies can use a Git URL pinned to a complete commit hash:

```toml
[dependencies]
codec = "git+https://github.com/example/codec.git#0123456789012345678901234567890123456789"
```

Replace the example URL and hash with a real library, then run `oxid lock` to
fetch it and record its inputs. Later `--locked`, `--offline` and `--frozen`
commands use cached checkouts without fetching. Different commits can coexist
under different aliases. Git checkouts with local changes are preserved and
refused. Workspaces share one cache under the workspace root. Source bundles
include cached Git libraries as local dependencies.
See [Git dependencies](../rfcs/0059-typed-git-dependencies.md).

After changing dependency manifests or source code intentionally, run
`oxid lock --update`. Normal commands verify an existing lock. `--locked`
requires one; `--frozen` also requires offline operation. Application and test
source bodies remain editable.

## Private registry libraries

Use a private file registry on Linux or macOS to share versioned libraries
between projects.

Create a new registry directory:

```sh
oxid registry init /home/me/oxid-registry
```

Give the library a name and version in its `oxid.toml`:

```toml
[project]
name = "math"
version = "1.2.0"
edition = "typed-preview"
kind = "lib"
entry = "src/lib.ox"
```

From the library root, record its inputs and publish:

```sh
oxid lock
oxid publish --registry file:///home/me/oxid-registry
```

Use `--package NAME` to select a workspace library. Publishing checks the full
author lock and the library's declared tests without running their bodies.
Use dependencies from the same registry when publishing. The published library
records the dependency versions from your lockfile.

To publish directly to a private HTTPS registry, use its base URL and the
name of the environment variable containing your publish token.

```sh
oxid publish --registry https://packages.example.com/ox --token-env OXID_PUBLISH_TOKEN
```

The server accepts each version once. Oxid downloads the result and checks it
against the original archive before printing its SHA-256. Share that checksum
with consumers. If the upload was accepted but the check failed, inspect the
published version before trying again.

To host a small private registry, initialize its storage with `oxid registry init`
and point a TLS-enabled Python WSGI server at
[`scripts/private_registry.py`](../scripts/private_registry.py). From the
repository root, set `OXID_COMPILER` to the absolute path of your Oxid executable
and `OXID_REGISTRY_ROOT` to the registry directory. Supply different random
bearer tokens of at least 32 characters in `OXID_READ_TOKEN` and
`OXID_PUBLISH_TOKEN`. Anyone with the publish token can publish any new version.
For example, with Gunicorn installed and a certificate for your hostname, run

```sh
gunicorn --chdir scripts --bind 127.0.0.1:8443 --certfile "$CERT_FILE" --keyfile "$KEY_FILE" --timeout 210 'private_registry:create_app()'
```

This example listens on the loopback address. Allow only the server account
to write the registry. The catalog is available at `/packages.txt`. Use a
read token for search and download. Keep both tokens outside the project.

Find packages by name or prefix. The search lists the newest available version
of each match and skips releases that have been yanked.

```sh
oxid registry search file:///home/me/oxid-registry math
```

To let people browse your registry over HTTPS, export its catalog and serve
the resulting file at an HTTPS address.

```sh
oxid registry catalog file:///home/me/oxid-registry > packages.txt
oxid registry search https://packages.example.com/ox/packages.txt math
```

HTTPS search uses curl. If your server requires a bearer token, put it in
an environment variable and pass the variable's name with `--token-env`.

```sh
oxid registry search https://packages.example.com/ox/packages.txt math --token-env OXID_REGISTRY_TOKEN
```

You can fetch an exact release directly into your project or workspace on Linux
and macOS. Get the SHA-256 from the publisher through a trusted channel. Replace
`<sha256>` with the 64 lowercase hexadecimal digits in your `oxid.toml` and set
`MATH_SHA256` to the same value in your shell.

```toml
[dependencies]
math = { registry = "https://packages.example.com/ox", package = "math", version = "1.2.0", sha256 = "<sha256>" }
```

```sh
oxid registry fetch https://packages.example.com/ox math 1.2.0 --sha256 "$MATH_SHA256" --token-env OXID_REGISTRY_TOKEN
oxid lock
oxid run --frozen
```

For a compatible release, use the same range in the project and the fetch
command. For example, `^1.2.0` selects the newest available version from
`1.2.0` up to but excluding `2.0.0`. Use the checksum of that release.

```toml
[dependencies]
math = { registry = "https://packages.example.com/ox", package = "math", version = "^1.2.0", sha256 = "<sha256>" }
```

```sh
oxid registry fetch https://packages.example.com/ox math '^1.2.0' --sha256 "$MATH_SHA256" --token-env OXID_REGISTRY_TOKEN
oxid lock --update
oxid run --frozen
```

If a newer compatible release appears, verify its checksum with the publisher
before updating both the manifest and the fetch command. A mismatch stops
the download. A withdrawn version stays available to existing locked builds.
The [private registry](../scripts/private_registry.py) serves the version list
at `/versions/math.txt`. For a static mirror, generate that file with
`oxid registry versions file:///home/me/oxid-registry math` after publishing
or withdrawing a release.

Omit `--token-env` for public downloads. Fetch each dependency with its own
checksum, including libraries used by other libraries. The lock command tells
you which release is missing. Reading a manifest never starts an HTTPS download.
Commit `oxid.lock` so another checkout can restore the entire locked graph.

```sh
oxid registry repair-cache https://packages.example.com/ox --all --token-env OXID_REGISTRY_TOKEN
oxid run --frozen
```

To mirror a published release, serve your registry's `packages/` directory
over HTTPS and share the SHA-256 printed by `oxid publish`. On the receiving
machine, create a local registry and mirror the release and its dependencies.

```sh
oxid registry init /home/me/oxid-registry
oxid registry mirror file:///home/me/oxid-registry math 1.2.0 \
  https://packages.example.com/ox --sha256 "$MATH_SHA256"
```

Add `--token-env OXID_REGISTRY_TOKEN` for a private HTTPS server.

Choose an alias, package name and version for each dependency.

```toml
[dependencies]
math = { registry = "file:///home/me/oxid-registry", package = "math", version = "^1.2.0" }
old_math = { registry = "file:///home/me/oxid-registry", package = "math", version = "1.1.0" }
```

Use public items through `crate::math` or `crate::old_math`. The range `^1.2.0`
selects the newest available release at or above 1.2.0 and below 2.0.0. The
range `^0.2.0` stays within 0.2.x. Run `oxid lock` to cache the selected releases
and fix their versions. Run `oxid lock --update` to select newer releases.
Restore the previous manifest and lock to roll back to its cached versions.

Registry maintainers can remove a release from future range selections and
restore it later.

```sh
oxid registry yank file:///home/me/oxid-registry math 1.2.0
oxid registry unyank file:///home/me/oxid-registry math 1.2.0
```

Existing locks and explicit exact-version dependencies can still use the
release. Its source archive stays available for existing builds and rollbacks.

`--locked`, `--offline` and `--frozen` never fetch a missing release, even from a
local registry. Plain `doc`, `doctor` and editor requests also use cached releases
only. Cached source changes are refused and preserved. Trust the registry
directory you select: hashes check integrity against the selected inputs, not
the publisher's identity. Keep `oxid.lock` in version control.

To restore a damaged or missing cached release from its registry, run the
following inside the project or workspace. The command uses the version and
checksum recorded in `oxid.lock` and replaces the cached copy after verification.

```sh
oxid registry repair-cache file:///home/me/oxid-registry math 1.2.0
oxid run --frozen
```

To restore every locked release from the same registry, use
`oxid registry repair-cache file:///home/me/oxid-registry --all`. Each release
is checked against `oxid.lock` before its replacement is installed.

If the file registry has moved or is unavailable, pass its HTTPS mirror to
`repair-cache`. Use the original file registry URI from `oxid.lock`.

```sh
oxid registry repair-cache file:///home/me/oxid-registry math 1.2.0 \
  --from https://packages.example.com/ox --token-env OXID_REGISTRY_TOKEN
```

`oxid package --frozen` includes cached registry libraries as local sources.
The extracted source bundle can be checked and built offline without the
registry or original cache. See the [private registry contract](../rfcs/0075-typed-private-registry.md)
for artifact, identity and resource limits.

## Workspaces

Put this in a shared root's `oxid.toml`:

```toml
[workspace]
edition = "typed-preview"
members = ["apps/client", "apps/server", "libs/protocol"]
default-members = ["apps/client"]
```

```sh
oxid check --workspace
oxid run --package client
oxid test --workspace
oxid lock
oxid build --workspace --frozen
```

At the root, commands select the default members. Inside a member, commands
select that member. `--workspace` selects every member; `--package` or `-p`
selects a member by name or relative path. The shared lock covers all members.
Libraries are checked during workspace builds. Each binary gets its own output.

Use `oxid build --workspace --jobs 4` to build up to four members at a time.
The default is one. Values above four use four workers. Oxid checks all selected
members before invoking native tools and prints results in selection order.
You can combine `--jobs` with `--session`, `--frozen` and `--incremental`.

## Repeatable builds

```sh
oxid build --frozen --reproducible --incremental
```

`--reproducible` uses paths relative to the project or workspace root in native
runtime errors. With the same compiler, LLVM/SDK, settings and environment,
moving an unchanged relative source layout preserves executable bytes.
`--no-reproducible` overrides the manifest setting.

`--incremental` reuses a matching native program object. Sources and locks are
still checked, and the runtime and executable are rebuilt. The cache reports
`hit`, `miss` or `unavailable`. [Build details](../rfcs/0039-reproducible-native-builds.md).

For a series of edits, keep the compiler running in your terminal.

```sh
oxid build --session --profile release
```

The first build starts immediately. Save your edits and press Enter to rebuild.
Close standard input to exit with the last build's status. The same command
works with `--workspace` or `--package NAME` and enables native object reuse.

Each build reloads the manifests, dependencies, lock and sources. Oxid reuses
a parsed module when its path, position and bytes still match. Unchanged
programs can reuse their checked code if the dependency graph, names and
build settings still match.

After an edit, Oxid can reuse type checks for unchanged functions,
including those that use records, enums, borrows, loops, generics and
vectors. For example, changing a price in one function lets its callers
keep their type checks. Editing the body of a generic function checks
each use of that function with its concrete types.

Oxid rechecks the program when a declaration, a function returning a
reference or the set or order of concrete types changes. It always checks
names, visibility and ownership after an edit. Diagnostics use the current
line numbers.

A session shares up to 64 MiB of generated code and 64 MiB of function data
equally among the executable dependency graphs. Oxid compresses large
generated programs in memory to fit more of them in the cache. If a result
still exceeds its share, the build succeeds and the next request recomputes
it. Closing the session discards both caches.

For scripts, add `--message-format=json`. Wait for a `build-session` record
before sending a blank line (LF or CRLF). Read `success` for the outcome,
`parsed_modules` and `reused_modules` for parsing, and `reused_graphs` for
complete programs reused. The `reused_functions` count covers type checks
reused when rebuilding individual programs. Each concrete instance of a
generic function counts separately. It excludes programs counted
in `reused_graphs`. Module counts include each copy of a shared dependency
in the graphs checked for the workspace lock.

## Share source packages

Use Linux or macOS on x86_64 or ARM64 to create and extract source packages.

```sh
oxid lock
oxid package --frozen --output application.oxpkg.tar
oxid package --verify application.oxpkg.tar
oxid package --extract application.oxpkg.tar --output restored
```

To restore a package from an HTTPS server, use its URL in place of the archive
path and supply the publisher's SHA-256 checksum.

```sh
oxid package --extract https://packages.example.com/application.oxpkg.tar --sha256 "$PACKAGE_SHA256" --output restored
```

HTTPS downloads use curl. Add `--token-env OXID_REGISTRY_TOKEN` if the server
requires a bearer token. Use `--verify` with the same URL and checksum to
check the archive before extracting it.

A source package includes the project, local dependencies, declared tests and
matching lock. Extraction requires a new directory. Enter the project root
printed by extraction, then run `oxid build --frozen` to rebuild offline.
Cached Git and private-registry libraries are included as local sources, so the
restored project does not require Git, a registry or the original cache.
Creation never fetches dependencies.
Use `--sha256 HEX` with verify or extract to compare a separately supplied hash.
[Package details](../rfcs/0038-typed-source-packages.md).

To include test data or other files, list their paths relative to `oxid.toml`.

```toml
[package-files]
"tests/data/example.bin" = true
```

For complete applications, try [Byte count](../apps/byte-count/README.md) or
[Frame filter](../apps/frame-filter/README.md), which passes owned records,
arrays and nested enum values between local packages.
Try [UTF-8 normalize](../apps/utf8-normalize/README.md) to validate and transform
text using a shared [owned UTF-8 library](../packages/utf8_text/README.md).

Use a streaming decoder when a character can span two file or network reads.
[Streaming UTF-8](../packages/utf8_stream/README.md).
See the [language reference](../spec/typed-preview.md) for supported syntax.

## Look up values by key

Use a [text map](../packages/text_map/README.md) for UTF-8 names or an
[integer map](../packages/int_map/README.md) for numeric IDs. Both support
insertion, replacement, lookup, removal and reading entries in key order.
Try the [tea price example](../examples/typed-text-map/src/main.ox).

## Link nodes in a tree or graph

Use an [arena](../packages/arena/README.md) to keep nodes in one growable
collection. A node can store a `Handle` to another node. Moving the arena
or adding more nodes keeps existing handles valid. Removing a node makes
its old handle return `None`, even when a new node takes its place.

The [tree example](../examples/typed-arena/src/main.ox) stores a score and
two child handles in each node. Run `oxid run` in `examples/typed-arena` to
sum the scores.

## Range loops

Use `for` to visit each integer before the end of a range:

```oxid
fn main() -> i32 {
    let values = [10, 20, 12];
    let mut total = 0;
    for index in 0..values.len() {
        total = total + values[index];
    }
    return total;
}
```

Both bounds must have the same integer type. Oxid evaluates them once, from
left to right. The index is immutable and available inside the loop body.
Empty and reversed ranges run no iterations. `break`, `continue` and `return`
perform the usual resource cleanup. Inclusive ranges and general iterators
are not available yet.

## Collection loops

Use `for value in values` when you need each value. The same loop works with
arrays, borrowed slices and vectors of numbers or other copyable elements.

```oxid
fn total(values: &[i32]) -> i32 {
    let mut sum = 0;
    for value in values {
        sum = sum + value;
    }
    return sum;
}

fn main() -> i32 {
    let prices = [10, 20, 12];
    return total(&prices);
}
```

The loop copies one value at a time. It reads the length once, so it skips
newly appended values. A change to a later element is visible when the loop
reaches it. If you shorten a vector, break out of the loop before it tries
to read a removed element. Use a [range loop](#range-loops) when you need
the index.

## Generic functions

Write a function once and let its arguments choose the type:

```oxid
fn identity<T>(value: T) -> T {
    return value;
}

struct Number { value: i32 }

fn main() -> i32 {
    let number = identity(Number { value: 42 });
    return number.value;
}
```

Type parameters can stand for scalar or owned values, including records, enums,
fixed arrays and byte buffers. Passing an owned value transfers ownership.
Use `T: Copy` when the function needs to read the same scalar value more than
once. `Copy` does not provide arithmetic or comparison operators.

Type arguments are inferred from arguments. You can also specify every type
parameter in declaration order, for example `identity::<Number>(Number { value: 42 })`.
Use explicit type arguments when a parameter cannot be inferred from the inputs.
Type names at a call resolve in the caller's module. Generic functions work with
`check`, `run`, tests and native builds. Recursive calls require the `hosted`
execution policy for native builds. User-defined traits are not available yet.

## Borrow a slice across statements

Give a slice a name to read or edit several elements without copying the data.
Use `&[T]` for shared access and `&mut [T]` for exclusive access.

```oxid
fn main() -> i32 {
    let mut scores = [19, 22];
    if true {
        let values: &mut [i32] = &mut scores;
        values[0] = values[0] + 1;
    }
    return scores[0] + scores[1];
}
```

The result is `42`. The block releases the slice before the last line reads
`scores`. You can also borrow a vector or a byte buffer this way. Finish using
the slice in its block before resizing the original container.

Select part of a collection with `start..end`. The end is excluded.

```oxid
fn main() -> i32 {
    let scores = [7, 19, 23, 8];
    let pair = &scores[1..3];
    return pair[0] + pair[1];
}
```

This also returns `42`. The first element of `pair` is `scores[1]`.
Inside a function that receives a slice `items`, use `let view = &*items;`
to borrow it again or `let first = &*items[0..1];` for just the first
element of a nonempty slice. Use `&mut *items` to edit a mutable slice.
[Slice rules](../spec/typed-preview.md#local-slice-bindings)

## Generic structs and enums

Owned vectors can store finite user-defined enums with scalar or owned payloads,
including UTF-8 `Text`, byte buffers and files. Use `new`, `len`, `capacity`,
`try_reserve`, `push_reserved`, `pop_last`, `truncate` and `take` from `alloc::vec`.
`push_reserved` moves its enum argument into reserved space; `pop_last` moves
the last value out. Reserve capacity before pushing, and check that the vector
is nonempty before popping. Truncation releases resources in the removed values.
Built-in status enums use the same operations. The vector itself always moves
when passed by value.

An enum variant can hold a vector, for example
`enum Batch { Empty, Records(Vec<Message>) }`. Construct
`Batch::Records(messages)` to move the vector in. Match
`Batch::Records(records)` to move it back out.

Enum vectors do not support indexing, element references, slices, elements
that contain another owned vector, recursive element layouts or custom
destructors. `#[derive(Copy)]` on enums remains unsupported.

Use the [boxed value library](../packages/boxed/README.md) to put one
value on the heap. `try_box(value)` returns an owner or gives back the
original value with the allocation error. `replace` returns the old value,
and `into_inner` takes the value out and releases its storage.

A generic field can store records in `Vec<Packet<T>>` or enum values in
`Vec<Event<T>>`. Each element needs a finite layout. Moving an element
into a vector transfers ownership of any file or buffer it contains.

Give reusable data types their own type parameters.

```oxid
struct Cell<T> { value: T }
enum Option<T> { None, Some(T) }

fn wrap<T>(value: T) -> Option<Cell<T>> {
    return Option::Some(Cell { value: value });
}

fn main() -> i32 {
    match wrap(42) {
        Option::None => { return 0; },
        Option::Some(cell) => { return cell.value; },
    }
}
```

You can match a function result directly. Oxid calls `wrap` once and moves
the returned cell into the `Some` arm. Each arm can use any data borrowed
only for the call.

To return early when a value is absent, put `?` at the end of a `let`
initializer. The expression runs once. This function returns `None` if
there is no cell and otherwise binds `cell` to the value inside `Some`.

```oxid
fn number(input: Option<Cell<i32>>) -> Option<i32> {
    let cell = input?;
    return Option::Some(cell.value);
}
```

For [Result](../packages/core_types/README.md), `?` unwraps `Ok` and
returns `Err` immediately. The error type must match the function's
return type. You can also write `let mut total: i32 = read()?;` or
`save()?;` when only failure matters. Use `match` to recover from an error or change its type.

Write `Cell<i32>` in a type annotation. Constructors infer type arguments from
field values or the selected enum payload: `Cell { value: 42 }` and
`Option::Some(42)`. This also works through nested structs and enums, including
inside generic functions. Match arms use the type of the matched value.

Specify every argument in declaration order when values cannot determine the
type, for example `Option::<i32>::None` or `Cell::<i32> { value: 42 }`.
Annotations and return types do not supply missing constructor arguments;
repeated occurrences of a type parameter must agree.

Each declaration and ordered argument list defines a distinct type, even when
its fields have the same layout. An owned enum payload transfers ownership to
its match binding. Reading the same generic field twice by value requires
`T: Copy`. Different record fields may be
[borrowed together](../rfcs/0067-disjoint-field-borrows.md), including nested
fields and fields that own buffers or vectors. A record can move once its field
references have ended. Whole values can also have [local reference bindings](../rfcs/0068-local-reference-bindings.md)
such as `let current = &mut value;`. A local reference lasts until its declaring
block ends; `return`, `break` and `continue` also end the scopes they leave.
Forward it to a helper with `&*current` or `&mut *current`.

### Returning a field by reference

Use a reference result to read or update a field without copying it.
Here `first` lends the left point to `add_right`. The right point stays
readable, and the caller can use the entire pair again when `add_right`
returns.

```oxid
struct Point { x: i32 }
struct Pair { left: Point, right: Point }

fn first(pair: &mut Pair) -> &mut Point {
    return &mut pair.left;
}

fn add_right(pair: &mut Pair) -> () {
    let point = first(&mut *pair);
    point.x = point.x + pair.right.x;
    return;
}

fn main() -> i32 {
    let mut pair = Pair { left: Point { x: 20 }, right: Point { x: 22 } };
    add_right(&mut pair);
    return pair.left.x;
}
```

Give the function one reference parameter and return that parameter or a
path through its fields in a single `return` statement. Use `&` for a shared
view or `&mut` for exclusive access throughout the signature and return.
Bind the result with `let`. If a record named `row` contains a `Pair`,
you can pass that field directly with `let point = first(&mut row.pair);`.
This borrows `row.pair.left` and leaves `row.pair.right` available.
If `row` is already a mutable reference, write `first(&mut *row.pair)` instead.

See [reference results](../spec/typed-preview.md#reference-results) for
the supported types and lifetime rules.

### Moving one field

Move one field out of a record and keep using the others. This example swaps
two points without copying either one.

```oxid
struct Point { x: i32 }
struct Pair { left: Point, right: Point }

fn main() -> i32 {
    let mut pair = Pair { left: Point { x: 20 }, right: Point { x: 22 } };
    let saved = pair.left;
    pair.left = pair.right;
    pair.right = saved;
    return pair.left.x + pair.right.x;
}
```

After `let saved = pair.left;`, you can still read `pair.right`.
Fill both fields before passing the whole pair to a function. A reference
lets you inspect a record, but you need to own it to take a non-Copy field.

### Keeping selected fields

Use `..` at the end of a pattern to skip the fields you do not need.
Here `first: number` names the first field `number`.

```oxid
struct Pair<A, B> { first: A, second: B }

fn main() -> i32 {
    let pair = Pair { first: 42, second: [1, 2] };
    let Pair { first: number, .. } = pair;
    return number;
}
```

This consumes `pair`. Any skipped buffers and files are released before
the next statement. To keep the original record, read its scalar fields or
borrow the owned values you need.

### Replacing a field

Assign a new value of the same type to a mutable field. This example
replaces both coordinates while keeping a reference to the size.

```oxid
struct Point { x: i32, y: i32 }
struct Size { width: i32 }
struct Picture { origin: Point, size: Size }

fn main() -> i32 {
    let mut picture = Picture { origin: Point { x: 0, y: 0 }, size: Size { width: 2 } };
    let size = &picture.size;
    picture.origin = Point { x: 20, y: 20 };
    return picture.origin.x + picture.origin.y + size.width;
}
```

The new value is evaluated first. Replacing a buffer releases the old
allocation and replacing an open file closes the old handle. A reference to
the field you replace must go out of scope before the assignment.

## Long-running programs

Add this setting to a typed binary's `oxid.toml` to run without a cumulative work budget:

```toml
[execution]
policy = "hosted"
```

It applies to `oxid run`, native builds and declared project tests. Existing
projects without the setting keep the `bounded` policy. Changing `dev` or
`release` affects optimization; it does not change the execution policy.

Each workspace binary selects its own policy. Libraries cannot change their
caller's policy. Both choices retain arithmetic, bounds, ownership, allocation
and live-memory checks. Current compiler, storage and call-depth limits remain.
See the [execution policy contract](../rfcs/0044-project-execution-policy.md).

Hosted projects can set the shared allocation budget in bytes:

```toml
[execution]
policy = "hosted"
heap-limit = 67108864 # 64 MiB
```

The default is 16 MiB. The budget counts buffer capacity and allocation metadata,
including both buffers during growth. It applies to byte buffers and the
collections built from them, across dependencies in the same program. A value
of `0` prevents nonempty allocations. `run`, project tests and native builds use
the same setting; libraries do not override the calling program's budget.
Process memory also includes code, stacks and other runtime storage. Allocation
can still fail when the operating system cannot provide memory.

## Program arguments

```sh
oxid run -- input.bin output.bin
.oxid/bin/application input.bin output.bin
```

Import `arg_count`, `arg_bytes` and `ArgStatus` from `std::env` to read them.
Index 0 is the executable name. User arguments start at 1. `arg_bytes` copies
bytes into a mutable byte slice and reports the required length when that slice
is too short. Linux and macOS preserve the original bytes. Windows provides
UTF-8 and replaces unpaired UTF-16 surrogates with `U+FFFD`. Arguments after
`--` are passed to the program as given.
See the [argument API](../rfcs/0049-program-arguments.md) for status handling.
