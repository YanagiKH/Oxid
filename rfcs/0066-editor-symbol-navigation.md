# Editor definition navigation and symbol lists

Status: experimental

The [typed language server](0065-typed-language-server.md) supports
`textDocument/definition`, `textDocument/documentSymbol` and `workspace/symbol`.
These requests read the same project settings and open buffers as diagnostics.
They perform no execution, native compilation or source writes.

## Jump to a definition

Function calls navigate to the source function's name. The ordinary declaration
index resolves package aliases, module paths, import aliases and visibility.
Function source locations are retained before generic instantiation, so a
navigation result names the original declaration. Built-in functions without a
source declaration, unresolved names and private functions outside the caller's
scope have no result. Namespace or resource failures remain request errors.

Parameter, ordinary `let` and range-index uses navigate within their source
function and lexical block. A local is available after its initializer. A range
index is available inside its loop body. Type names in annotations, type
parameters, and record names in constructors link to their declarations.
Enum variant names in constructors and `match` arms link to the variant inside
its declaring enum. A field read or assignment resolves every segment of its
dotted path against the checked receiver type. Generic record fields link to
the original declaration. Field access navigation requires successful source
type checking and honors field visibility. Navigation also works with visible
imports.

Definitions use UTF-16 ranges from the current buffers. Invalid positions and
unsynchronized documents fail the request. A request retains one source session
per admitted entry and returns at most 32 distinct locations; a larger result
set reports the limit rather than publishing an incomplete result.
Aggregate source visits use the same 1024-file and 8 MiB limits as diagnostics.

## Find references

Use `textDocument/references` on the name of a function, enum variant or local
binding, or on a field of a record. Selecting a variant in a declaration, constructor or `match` arm
finds uses of that variant across the project. Generic instantiations share
the original declaration. Equal names in other enums stay separate. Set
`context.includeDeclaration` to include the declaration in the results.

Field searches use the checked receiver type for each step in a dotted path.
They include field initializers, destructuring patterns, assignments and
borrowed fields. Selecting a shorthand binding searches for the local variable.
A request for more than 512 locations reports an error without a partial list.

## Document and workspace symbols

Document symbols list source functions, modules, structs and their fields, enums
and their variants. Private declarations are included in their own source files.
Fields and variants carry their declaring type's name. The response uses the LSP
`SymbolInformation` form with precise name locations.

Symbol lists use retained parsed declarations without requiring successful body
type checking. Structural syntax must still parse. A body type error therefore
does not hide the rest of a well-formed file's outline.

Workspace search visits every project/workspace entry in the configured folders,
including dependencies and declared tests. Identical source declarations reached
through several entries appear once. Equal names in different files remain
distinct. The query is a case-sensitive substring of at most 128 UTF-8 bytes.
Workspace search requires a typed project or workspace folder; standalone files
support document symbols and definition requests.

One symbol request uses the existing aggregate package, edge and source limits.
It returns at most 4096 symbols with an 8 MiB aggregate name/path/container budget.
Exhaustion reports a request error; narrow a workspace query to reduce results.
Output retains the transport's bounded JSON publication limit.

Bulk symbol locations use a fallible UTF-16 checkpoint index every 256 source
bytes. Each lookup scans at most one checkpoint suffix rather than repeatedly
walking the file prefix. UTF-8 boundaries, CRLF, LF and bare CR follow the same
coordinate contract as diagnostics.

## Verification

The public stdio tests in `tests/typed_language_server.rs` cover parameter and
local identity, function calls, aliases, private targets, unsaved declaration
positions, UTF-16 positions and outlines during body type errors. Workspace
tests distinguish equal names in different members and query unsaved names.
Cross-file tests retain the current Linux-only source-loading scope. Other
language-server synchronization and compiler checks remain required.
