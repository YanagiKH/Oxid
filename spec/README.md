# Oxid language reference

Choose a language edition in `oxid.toml`. You can also set the edition for
one command with `oxid check main.ox --edition typed-preview`.

| Edition | Use it for | Reference |
|---|---|---|
| `typed-preview` | Static type checks, ownership, generics, native programs and libraries | [Language and diagnostics](typed-preview.md) · [Native builds](../docs/TYPED_PROJECTS.md) |
| `legacy-0.9` | Existing scripts and serialized programs | [Language behavior](legacy-0.9.md) · [Modules](legacy-modules.md) |

A command-line edition takes precedence over the project's edition.
Without either setting, Oxid uses the legacy edition. Keep the edition
explicit when sharing a project. The typed edition remains experimental.

## Check language behavior

The [typed examples](typed-conformance.json) pair small programs with the
relevant section of the [language reference](typed-preview.md). Each program
specifies a value, a compile-time or runtime error, or process behavior. The
examples cover selected language features. They do not establish a stable
edition.

Run the suite from the repository root with Python 3, the development
compiler and [LLVM 19.1.7](native-preview.md). Choose a new output directory
outside the repository.

```sh
python3 -B scripts/verify_language_conformance.py target/release/oxid \
  --output ../oxid-language-results
```

The suite checks each project and runs it with the interpreter. It then
builds both native profiles and runs the relocated programs after removing
the temporary source project. A rejected source must fail to build in both
profiles. Diagnostics must point to the specified expression or token.

`result.json` records the commands, output, return codes and file hashes.
Look up the failing name in the examples to reproduce a difference. The
`at` field marks where a diagnostic starts. Positions use one-based lines
and columns. Each Unicode scalar counts as one column. For a diagnostic in
a second module, set `at_file` to `helper.ox`. The default is `main.ox`.
The JSON byte offsets count UTF-8 bytes from the start of that file.

Process examples run with `entry-mode = "process"`. The `args` list contains
the arguments after `oxid run --`. For a native executable, pass the same
arguments directly. The example records standard input and output as pairs
of hexadecimal digits so you can distinguish raw bytes and line endings.
The `exit` field gives the exact process exit status.

## Version compatibility

The Oxid language edition controls parsing, type checking and execution
rules. The toolchain version identifies the installed compiler. A change
of build profile keeps the same edition, checked arithmetic and bounds checks.

Legacy artifacts use OXBC format 1.0 and serialized AST version 1. Both
`.oxa` and `.oxb` currently contain that representation. The artifact format,
project lockfile version and [native library ABI](../docs/NATIVE_LIBRARIES.md)
have independent version numbers. See the [compiler guide](../docs/COMPILER.md)
for the artifact format.

When updating a project, keep the old lockfile and executable until the
same tests pass with the replacement compiler. Rebuild native libraries
with their matching headers and bindings. Check the [feature list](../docs/feature-status.json)
and [language changes](../rfcs/README.md) when migrating source.
