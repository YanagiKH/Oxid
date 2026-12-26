# Build the compiler written in Oxid

The compiler in `compiler/native` accepts a subset of Oxid and emits LLVM on
Linux and macOS. Build it with the development version of `oxid`. Its offline
kit can rebuild the same compiler with Python, Clang and LLD. See the
[build commands and supported syntax](../compiler/native/SCOPE.md).

From the root of an unpacked, trusted scalar compiler kit, set
`OXID_LLVM_BIN` to the LLVM 19.1.7 tools directory and run the following command.

```sh
python3 -I compiler/native/rebuild.py ./rebuilt-compiler --clang "$OXID_LLVM_BIN/clang"
```

The command verifies the kit, compares consecutive builds and runs a test
program before writing `rebuilt-compiler`. The executable supports the
[scalar compiler language subset](../compiler/native/SCOPE.md).

On Linux with glibc 2.34 or newer, use the rebuilt compiler to build
[retry](../apps/retry/README.md). Set `OXID_SOURCE` to the Oxid source
directory and run these commands from the unpacked kit.

```sh
python3 -I compiler/native/build.py "$OXID_SOURCE/apps/retry/src/main.ox" ./retry \
  --compiler ./rebuilt-compiler --clang "$OXID_LLVM_BIN/clang" \
  --entry-mode process --profile release
./retry --attempts 2 -- /usr/bin/printf 'hello\n'
```

The published Oxid 0.9 executable uses the Rust implementation. Run the
downloaded executable directly. Rebuilding that implementation requires Rust and
a C/C++ compiler.

## What `oxid bootstrap` verifies

1. The Rust frontend parses `stdlib/frontend/bytecode.ox` and `compiler/main.ox`.
2. Rust's OXBC writer serializes that AST to the file historically called stage 0.
3. The same Rust codec decodes and re-encodes it twice, producing stages 1 and 2.
4. All three serialized artifacts must be byte-identical.
5. The runtime interprets the decoded compiler demonstration, which checks a
   fixed representative textual instruction sequence.
6. Required text is checked in `compiler/providers.toml`; this does not dispatch
   compiler providers or prove that a declared provider was used.

The Oxid-authored textual emitter is not connected to `compile_file`'s binary
OXBC writer. Neither the demonstration nor serialization equality proves that
an Oxid compiler can compile arbitrary supported source or rebuild itself.

## Compatible commands and files

Existing command names and outputs are retained:

```bash
oxid bootstrap
oxid bootstrap --check
oxid self-compile --check
oxid emit --check
oxid self-host --check
oxid frontend
```

`bootstrap`, `self-compile`, `emit`, and `self-host` all enter the same artifact
round-trip path. Without `--check`, that path writes:

```text
.oxid/bootstrap/stage0.oxb
.oxid/bootstrap/stage1.oxb
.oxid/bootstrap/stage2.oxb
.oxid/bootstrap/compiler.oxb
.oxid/bootstrap/manifest.json
```

The manifest's version/count/checksum and equality fields describe serialized
artifacts. They are not compiler provenance or independent self-hosting evidence.
`--check` skips writing those output artifacts; repository source preprocessing
may still use its ordinary cache.

CI compares the serialized compiler demonstration across its configured host
matrix. This is useful portable-format regression coverage. It is distinct from
comparing native binaries built for the same target.

## Required future self-hosting evidence

Real self-hosting requires production provider dispatch with execution tracing
and no hidden stage-0 fallback; a compiler capable of arbitrary supported inputs;
a seed producing C1; C1 rebuilding the same compiler source as C2; and C2
producing C3. C2/C3 comparison must hold with the same target, dependencies, and
options. A clean environment without Rust/Cargo must rebuild the designated
compiler and standard library from a published Oxid seed. None of those gates
is satisfied by the current serialization round-trip.

## Explicit lexical component use

The experimental [source-scale lexical route](architecture/streaming-lexical-provider.md)
now provides a separate actual provider seam. An Oxid streaming lexer supplies
source-bound tokens to the real typed-project parser, with per-module execution
receipts, explicit canonical Rust lexical comparison and no fallback. The target
is the complete existing v2 producer source closures and the new lexer itself.
Parsing, semantic analysis, ownership, OIR and backend authority remain Rust-owned.
This component-use gate does not satisfy the C1/C2/C3 or Rust-free rebuild gates
above; the legacy providers.toml substring check is unchanged.
