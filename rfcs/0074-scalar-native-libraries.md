# RFC 0074: Returning scalar native libraries

Status: experimental.

Typed libraries expose a C ABI callable by C, Rust and Python without launching
the Oxid executable at call time. The example below builds a Linux shared
library. [Native libraries](../docs/NATIVE_LIBRARIES.md) covers static linking
and platform-specific filenames.

```sh
oxid --edition typed-preview library --export crate::line_total \
  --output dist/pricing-v1 src/lib.ox
```

The output parent must exist. This command publishes a new, immutable directory
with exactly `liboxid_library.so`, `oxid_library.h`, and `metadata.json`. An
existing file, directory or symlink at the destination is an error. Failed
admission, compilation, linking, metadata writing or publication preserves every
previously published version. Publication uses Linux `renameat2` with
`RENAME_NOREPLACE` on the same filesystem; files are complete before the directory
becomes visible. This is atomic publication, not a power-loss durability claim.

LLVM is the default backend; optional `--backend llvm` is accepted. Profile
`dev` is default and selects O0; `release` selects O2. `bounded` remains an alias
for `dev`. Execution is bounded in every profile. `--fuel` accepts a decimal
integer from zero through the existing scalar `MAX_FUEL`, currently 1,000,000;
that constant supplies the default and ceiling. No manifest setting or ordinary
executable default is changed. Standalone files require an explicit typed edition.
A library project declares its edition in the manifest. For workspace builds,
`--package` selects a library and the lock covers the workspace. Both forms
reject entry modes, experimental input providers, other backends and unknown
options. See the [native library specification](../spec/typed-preview.md#scalar-native-libraries)
for supported hosts, lookup functions, callbacks and batch delivery.

Select one function by its `crate::` path. Each path component is an ASCII
identifier up to 64 bytes. Each module on the path and the function itself must
be explicitly public. The function takes `i32` parameters and returns `i32` or `bool`.
Use the declaration's path when the file also imports it under an alias.
Modules and ordinary imports can supply scalar helpers. Generic declarations
are unsupported.
Every loaded declaration participates in admission, including unused functions.
Helper bodies admit only bool, i32 and unit scalars, bounded while loops, direct
calls and existing scalar control flow. Resources, references, arrays, wider
scalars, floats, characters, I/O, recursion and hosted execution are unsupported.

The default header declares fixed-width types, a version function and one
call symbol. For an `i32` result:

```c
uint32_t oxid_library_abi_version(void); /* 1 */
int32_t oxid_library_call_v1(/* source i32 parameters in order, */ int32_t *out);
```

For a `bool` result, the call symbol is `oxid_library_call_bool_v1` and the
output is `uint8_t *out`. A successful call writes `0` for `false` or `1` for
`true`. The distinct symbol lets a loader reject a mismatched output type.

With `--callback`, the exported function is `oxid_library_visit_v1`.
After the source arguments it takes `void (*visit)(void *, int32_t)` and
`void *context`. Metadata records the callback signature in `callback`.
A null visitor fails before execution. A null context is allowed. On success,
the visitor receives the unchanged context and the result (0 or 1 for bool)
exactly once, synchronously on the calling thread. The host owns both pointers,
keeps them valid until return and must prevent unwinding across this boundary.
No pointers escape into Oxid source or persist after the call. Each reentrant
host call starts a new allowance. Host callback execution is outside the
Oxid execution budget. Source-level indirect calls remain unsupported.

The mutually exclusive `--batch` option exports the following entry point.

```c
int32_t oxid_library_batch_v1(const int32_t *args, uint64_t arg_count,
    uint64_t rows, int32_t *out,
    void (*finish)(void *, int32_t, uint64_t), void *context);
```

The header defines `OXID_LIBRARY_ARITY`, the number of parameters. Metadata
includes the `finish` signature. One synchronous invocation accepts a
completion obligation for the supplied context if and only if `finish` is
non-null. A null function returns 4 immediately. Once accepted, exactly one
call to `finish(context, status, completed)` precedes return on the same
thread, even on failure. No buffer or context access follows this callback.
It may free those resources and must return normally. The return code equals
the callback status. The library retains no pointers.

Before charging fuel or accessing either array, check that `arg_count`
equals `rows` times the arity and that each byte extent fits signed 64 bits.
Require four-byte alignment and non-null pointers for nonempty arrays.
The caller supplies live, disjoint storage for that many row-major inputs
and `rows` writable outputs. Rows run in order, each paying the scalar entry
cost from a single shared allowance. Each successful row writes one i32
(including 0 or 1 for bool). Stop on the first failure. Only the first
`completed` outputs are written. Empty batches succeed with zero completions.

`--owned-batch` selects a separate contract. The exports are
`oxid_library_owned_batch_v1` and `oxid_library_release_v1`, recorded in
metadata as `symbol` and `release`. The public owner holds an i32 data pointer,
a u64 row count, the caller's context and the deallocator, in that order.
Initialize it to zero. A live owner is unique. Do not copy it, edit its
fields, or reenter an allocation with the same owner.

Before allocation, check the owner address and alignment, an empty data
pointer, both callback addresses, the row count (at most 1,000,000), the
argument count and the input array address and alignment. Empty requests
succeed without invoking either callback. For nonempty input, request
storage for exactly one i32 per row. The allocator provides fresh, aligned
storage disjoint from the arguments and owner. The library returns any
non-null storage to the paired deallocator exactly once, immediately on
failure or on explicit release after success. Row order and fuel match
`--batch`. Only complete results become visible through the owner.

The caller must keep the library, context and callbacks live until release.
Release clears the owner before invoking the deallocator, so repeated
release through the same empty owner succeeds without another callback.
Access after release is invalid. A synchronized transfer may move the owner
to another thread if its allocator and context support that thread. No
callback may throw or unwind through the library.

The concrete header describes the selected interface. Header and
metadata must accompany the matching library; the ABI version alone is not a
substitute for checking its signature. Status values are:

| Value | Meaning |
| --- | --- |
| 0 | all requested results written or delivered |
| 1 | checked integer overflow, including MIN/-1 division or remainder |
| 2 | division or remainder by zero |
| 3 | shared invocation fuel exhausted |
| 4 | null or misaligned required buffer, invalid batch length, occupied owner, or null callback |
| 5 | allocator returned null in the owned batch interface |

In the default interface, `out` remains caller-owned and must otherwise identify live, writable, naturally
aligned `int32_t` or `uint8_t` storage as declared in the header. Its memory
validity cannot be established from an arbitrary C address. Every nonzero status
leaves that storage unchanged. Valid
negative i32 results remain successful values. Output validation precedes fuel
debit and source invocation. Errors return to the host without a process exit,
diagnostic write, signal-policy change or stored pointer.

The source seal resolves the selected original declaration while the frozen
index exists, binds its checked DefId and exact signature, authenticates the
complete scalar OIR and creates a separate `CheckedScalarLibrary`. CLI ordinals,
raw OIR, source-name guesses and LLVM text substitution cannot construct it.
The old `CheckedSourceProgram`, index rows, OIR carriers and native settings keep
their previous layouts.

A separate emitter gives internal functions a private LLVM `{status, value}`
return convention. Failed calls return their status before result extraction or
continuation. Arithmetic is guarded before LLVM operations that can be undefined.
One invocation owns one fuel word; nested calls receive the same pointer. The
existing scalar tariff is retained: entry activation `1 + slots`, one unit per
merge, statement and ordinary terminator, and `1 + arguments + callee slots` per
call terminator. No callee resets the budget. Block exit labels preserve boolean
phi predecessors across new fuel, arithmetic and call-status branches.

Library linking does not compile or link the executable C runtime. There is no
global resource heap, process setup, print helper, `noreturn` failure helper,
longjmp substitute or thread-local state. Program objects use PIC; the linker
produces a shared ELF64 artifact without CRT/default-library injection
(`-nostdlib`), and an export map hides every symbol except the
two public functions. Internal function identities remain numeric/private, so
independently loaded artifacts do not share body symbols. Existing executable
compilation, caching, runtime selection and publication paths are unchanged; this
library route does not read or populate the native object cache.

The source/index caps and all existing scalar-native limits remain unchanged:
256 functions, 64 parameters, 256 slots per function, 8,192 aggregate/live slots,
4,096 aggregate blocks, depth 32 and the existing 100,000 static fuel upper bound
for acyclic functions. A library-only source bank accounts the sealed export and
constructor transports. Driver, option payloads, header-builder roles, maximum
64-parameter header capacity, publication/hash/serializer/path roles, and the
emitter's real fixed graph/status/formatter bank are additive payments within the
original 32 MiB retained/16 MiB scratch index budgets. The controller subtracts
its complete outside payment before source construction; the sealed descriptor
carries the lowered limits into native emission. Count/render admits the actual
IR length before one fallible reservation and rejects excess capacity. Header
capacity is also checked. Disjoint phases are conservatively summed, so no
unstated overlay or spare legacy envelope pays later header/publication storage.
The work meter charges graph/shape nodes, the existing scalar admission-helper
tariff, both emission passes and formatted text bytes. These are repository-owned
logical resource models, not allocator-backend, LLVM-process, machine-stack, RSS
or elapsed-time guarantees. Formatting carriers follow the existing pinned
scalar model.

Metadata records the selected source path/signature, stable statuses, actual
target, canonical profile, bounded fuel, library/header/IR/compiler hashes and
each retained module's relative path/source hash. It is streamed from the already
loaded source owner; source text is never reopened for compilation or metadata.

Native ABI validation must exercise the actual same shared-library bytes from
C, Rust and Python. Required cases include checked arithmetic boundaries, nested
errors with unchanged output, null/misaligned output, exact fuel exhaustion,
loops, short-circuit control flow, concurrent calls, independent load/unload,
symbol visibility and unchanged host signal/descriptor state. Source checking
alone does not establish these native behaviors. Ownership of arbitrary Oxid resources,
asynchronous callbacks and packaged Python native extensions remain outside this
experimental contract.
