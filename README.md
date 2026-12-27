<p align="center">
  <img width="216" height="200" alt="Oxid logo" src="https://github.com/user-attachments/assets/c1de7268-a168-408c-8790-f5088c50e480" />
</p>

<h1 align="center">Oxid</h1>

<p align="center">
  <strong>Write scripts, automate everyday work and build native tools with Oxid.</strong>
</p>

<p align="center">
  <a href="https://github.com/YanagiKH/Oxid/actions/workflows/ci.yml"><img alt="Repository CI" src="https://github.com/YanagiKH/Oxid/actions/workflows/ci.yml/badge.svg" /></a>
  <a href="https://github.com/YanagiKH/Oxid/releases"><img alt="Release" src="https://img.shields.io/github/v/release/YanagiKH/Oxid?include_prereleases" /></a>
  <a href="LICENSE"><img alt="License: MIT or Apache-2.0" src="https://img.shields.io/badge/license-MIT%20OR%20Apache--2.0-blue" /></a>
</p>

<p align="center">
  <a href="README.md">English</a> · <a href="README_ZH.md">繁體中文</a> · <a href="README_JP.md">日本語</a>
</p>

<p align="center">
  Run a <code>.ox</code> file directly or build a standalone executable from a typed project.<br />
  One download includes the interpreter, compiler and project tools. Running scripts requires no Rust installation.
</p>

<p align="center"><strong>v1.0 · Scripts and native projects</strong></p>

```oxid
fun double(n) => n * 2;

fun main() {
    for n in [1, 2, 3] {
        say n |> double;
    }
}
```

Save this as `double.ox` and run `oxid run double.ox`. It prints `2`, `4`, and `6`, one per line. `fn`, `let`, and `print` are also available alongside `fun`, `var`, and `say`.

## Try it

[Install Oxid](docs/INSTALLATION.md), then create a project:

```bash
oxid new hello
cd hello
oxid run src/main.ox
oxid build
oxid run .oxid/bin/hello.oxb
oxid test
```

Both run commands print `Hello from Oxid`. The build packs the script and its top-level imports into one `.oxb` file.

[Quickstart](docs/QUICKSTART.md) · [Syntax](docs/SYNTAX.md) · [Command reference](docs/COMMANDS.md)

## What you can do today

Start with a single script. Use a project when you need dependencies, tests or a native executable.

### Language and data

- **Concise or familiar syntax:** use `fun` / `fn`, `var` / `let`, `say` / `print`, and other aliases in the same program
- **Functions and control flow:** expression-bodied functions, `if` / `when`, `while` / `loop`, `for … in`, `break`, `continue`, and `|>` pipelines
- **Built-in values:** numbers, strings, booleans, null, arrays, and records with property or string-key access
- **Text and JSON:** split, join, and replace text; parse and serialize JSON with deterministic record-key ordering
- **Source macros:** expand one-line parameterized macros before parsing, with cached preprocessing
- **Lazy tasks:** `async` / `work`, `await`, `spawn`, task state inspection, and memoized results; `join_all` runs tasks sequentially

### Run, package, and manage dependencies

- **Direct execution:** run `.ox` files, use the REPL, or rerun a file with `watch` as project files change
- **Portable AST artifacts:** bundle top-level imports into `.oxb`, emit the same representation as `.oxa`, and inspect format versions, counts, and checksums
- **Module loading:** resolve relative imports and dependency aliases, with source locations retained in artifacts; imports inside functions still need their source files at runtime
- **Locked dependencies:** local paths and full-commit-pinned HTTPS Git sources, recursive resolution, `oxid.lock`, and locked / offline / frozen modes. Native projects on Linux and macOS can [publish and fetch packages over HTTPS](docs/TYPED_PROJECTS.md#private-registry-libraries). Choose an exact version or a compatible range, verify the checksum, then rebuild offline from `oxid.lock` and the local cache.

### Project tools

- **Starter projects:** `new` / `init`, plus HTTP and Discord scaffolds
- **Everyday checks:** syntax checking, syntax-based `lint`, source formatting, [editor diagnostics, completion for nested fields and floating-point methods, and reference searches](docs/TYPED_PROJECTS.md#edit-with-live-diagnostics), and running project tests and examples
- **Manifest scripts:** reusable commands with quoted arguments, launched without a command shell
- **Project inspection:** `doctor`, generated API documentation, and benchmark reports for startup, parsing, packaging, and runtime operations

### Files, networking, and other languages

- **Local I/O** supports text files, directory listings, clocks and environment variables. Native projects also support binary streams, background reads and [exclusive file locks](docs/TYPED_PROJECTS.md#reading-and-writing-file-buffers).
- **External programs:** launch processes, collect exit codes or standard output, and call Python, Java, or Go through process adapters
- **C/C++ and host adapters:** four linked native helpers plus generated Python, Java, Go, C, and C++ adapters that launch Oxid
- **Local HTTP and Discord logic:** Connect to [IPv4 servers](docs/TYPED_PROJECTS.md#connect-to-an-ipv4-server), [accept local clients](docs/TYPED_PROJECTS.md#accept-local-tcp-connections) or set timeouts for HTTP routes. On Linux, [resolve hostnames in the background and verify TLS certificates](docs/TYPED_PROJECTS.md#verify-a-tls-server-on-linux), [run SQLite queries in the background](docs/TYPED_PROJECTS.md#run-a-query-in-the-background) or try the [HTTPS counter](apps/counter-service/README.md#use-https-on-linux). Discord commands need a separate gateway connection.

[Syntax](docs/SYNTAX.md) · [Runtime API](docs/API.md) · [Packages](docs/PACKAGES.md) · [Project tools](docs/COMMANDS.md) · [Interop](docs/INTEROP.md) · [HTTP / Discord](docs/WEB_AND_BOTS.md)

Try the [examples](examples/) to see these features in use. To run code in another language, install its runtime or build tools.

## Know the limits

Run scripts with `oxid run file.ox`. A packaged `.oxb` file needs a compatible Oxid interpreter. A native executable runs on a compatible system without Oxid.

Check the operating system and CPU before distributing a program. See the guides for [Linux and macOS](docs/TYPED_PROJECTS.md) and [Windows x64](docs/windows-native.md).

Use `&T` to read a borrowed value and `&mut T` to change it. After [moving one field](docs/TYPED_PROJECTS.md#moving-one-field), you can still use the others. A function can also [return a reference to a field](docs/TYPED_PROJECTS.md#returning-a-field-by-reference). Learn about [ownership and borrowing](spec/typed-preview.md) and [using `match` on a function result](docs/TYPED_PROJECTS.md#generic-structs-and-enums). With [Result](packages/core_types/README.md), `let value = read()?;` gives you the value or returns the error to the caller.

Set the entry file, dependencies and tests in `oxid.toml`. [Split larger programs into modules](docs/TYPED_PROJECTS.md#split-a-large-program-into-modules) and expose the functions callers need. See [project settings](docs/TYPED_PROJECTS.md).

Use a fixed array for a known number of values. If the collection grows, see the [vector examples](examples/typed-vectors/). Use a [box](packages/boxed/README.md) to keep one value on the heap and pass ownership to another function. For linked nodes, see the [tree and graph example](docs/TYPED_PROJECTS.md#link-nodes-in-a-tree-or-graph).

Use `&values[1..4]` to read elements 1, 2 and 3 without copying the array. [Name a slice](docs/TYPED_PROJECTS.md#borrow-a-slice-across-statements) to use it again, or use [`for value in values`](docs/TYPED_PROJECTS.md#collection-loops) to visit each element.

When reading a file in chunks, a character may span two reads. The [UTF-8 decoder](packages/utf8_stream/README.md) keeps the unfinished bytes for the next read.

Use `oxid test --list` to find tests, `oxid test --filter smoke` to select by name and `oxid test --doc` to run examples marked `oxid,test` in library documentation.

Run only trusted programs and review dependencies. Generated C/C++ process adapters require trusted paths. See the [security policy](SECURITY.md) for private vulnerability reporting.

## Build from source

For a [native project](docs/TYPED_PROJECTS.md), run `oxid new hello --edition typed-preview` and enter the `hello` directory.
Use `oxid check`, `oxid run` and `oxid test` to check, run and test the project.
Use `oxid lock` to record dependencies and `oxid build --frozen --profile release` to build from the locked inputs. With `oxid build --session`, press Enter after each edit to rebuild. Oxid reuses checked code for programs whose source files and dependencies are unchanged. In programs that use only scalar values, Oxid can also reuse type checks for unchanged functions.
Run `oxid profile .oxid/bin/hello` to see elapsed time and peak memory. On Linux, run `oxid build --profile release --instrument-functions` followed by `oxid profile --functions .oxid/bin/hello` to [see time per function](docs/TYPED_PROJECTS.md#find-where-time-is-spent).
Native builds require LLVM 19.1.7 and system development tools.
See the [offline guide](docs/OFFLINE.md) for installation and rollback.

Requires stable Rust and a C/C++ compiler. Run these commands in a Unix-like shell:

```bash
git clone https://github.com/YanagiKH/Oxid.git
cd Oxid
cargo build --release --locked
./target/release/oxid run examples/hello.ox
```

See [installation](docs/INSTALLATION.md) for Windows, release archives, Cargo installation, and Docker.

## Explore and contribute

[Documentation](docs/README.md) · [Architecture](docs/ARCHITECTURE.md) · [Contributing](CONTRIBUTING.md) · [Issues](https://github.com/YanagiKH/Oxid/issues)

Visual guides: [quickstart](docs/assets/quickstart.svg), [execution path](docs/assets/architecture.svg), [language bridges](docs/assets/interop.svg), and [Web / Discord](docs/assets/web-discord.svg).

Bug reports with a small runnable example, clearer diagnostics, tests, and documentation fixes are welcome. See the [contribution guide](CONTRIBUTING.md) for the checks to run before opening a pull request.

Licensed under [MIT](LICENSE) or [Apache-2.0](LICENSE-APACHE).

The [byte counter](apps/byte-count/README.md) shows how to split a command-line tool into local packages. The [frame filter](apps/frame-filter/README.md) reads four bytes at a time, verifies each checksum and writes the filtered records to standard output. You can [build both tools and their tests offline](compiler/native/SCOPE.md) without installing Rust.

Read fields with the [JSON library](packages/json/README.md) or look up values by name in a [UTF-8 text map](packages/text_map/README.md).

Use the [file worker](apps/file-worker/README.md) to count bytes, retry missing files and cancel jobs. Pass `--jobs 4 --timeout-ms 2000` to read up to four files at once with a two-second limit per file. On Linux, [retry a command](apps/retry/README.md) with a time limit for each attempt.

Call a [native Oxid library](docs/NATIVE_LIBRARIES.md) from C, Rust or Python. The [parcel rate example](apps/parcel-rates/README.md) uses `--rust` to generate Rust bindings and `--batch` to price several parcels at once. [Convert Rust functions](docs/TYPED_PROJECTS.md#convert-standalone-rust-functions) that use `i32` and `bool`, including mutable locals and loops. Use `--modules` for private modules or `--cargo-lib` to [convert a Cargo library with local dependencies](docs/TYPED_PROJECTS.md#convert-a-cargo-library-and-its-local-dependencies).

Build a [Python extension](docs/PYTHON_PACKAGES.md) to import an Oxid function. Set `batch = true` to pass rows from a list or a two-dimensional NumPy `int32` array. Add `result_view = true` to read the results as a [read-only array](docs/PYTHON_PACKAGES.md#read-results-without-copying-them-to-a-list).

Train a neural network with [CPU tensors](apps/cpu-training/README.md) and save the model. Use [tensor views](apps/cpu-training/tensor/README.md#read-a-tensor-without-copying-it) to slice or reverse data without copying it. You can also [define custom gradients](apps/cpu-training/tensor/README.md#custom-gradients) or run inference with `graph::no_grad()`.

For larger datasets, [stream batches](apps/streaming-training/README.md) from disk and resume from a saved epoch. Use `--prefetch` to read ahead or `--interleave FILE` to alternate rows from two files.

Try a [recurrent network](apps/sequence-training/README.md) that estimates two moving averages from four readings.
