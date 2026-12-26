"""Authenticate the standalone scalar compiler's subject inputs as data.

These inputs include deliberately rejected syntax. Authentication checks exact
bytes and the complete acceptance-case inventory; it does not compile or run
an input or qualify the compiler's behavior.
"""
from __future__ import annotations

import hashlib
import json
import os
from pathlib import Path
import re
import stat


PROJECT = "compiler/native"
FIXTURE_ROOT = PROJECT + "/tests/fixtures"
FIXTURE_FILES = ('comments.ox',
 'control.ox',
 'forward.ox',
 'late_syntax_error.ox',
 'late_type_error.ox',
 'minimum.ox',
 'negative_division.ox',
 'scopes.ox',
 'short_circuit.ox',
 'unit.ox',
 'unreachable_error.ox')
FIXTURE_INPUTS = (('compiler/native/tests/fixtures/comments.ox',
  150,
  'e4515fdbeaf3ba9030443e527d7e2bf4ad7820a90b028854606589788eb2ffb6'),
 ('compiler/native/tests/fixtures/control.ox',
  328,
  '6ae5455626507a603ca8d61a56e612cbcd03e7cefedb26f0377976bc811f0935'),
 ('compiler/native/tests/fixtures/forward.ox',
  91,
  '61ce60ef27d417c0a7226558613a8bcfacdc382be7a0acc73699adaf502fa033'),
 ('compiler/native/tests/fixtures/late_syntax_error.ox',
  85,
  '68fdac24bebd494bd8e62a61499c57253770719065afae7d57d3f3ea4f634bad'),
 ('compiler/native/tests/fixtures/late_type_error.ox',
  93,
  'c7db1dd256de2c496e3432cfb500808d0dd52600c94ab28566619cba48dcdb99'),
 ('compiler/native/tests/fixtures/minimum.ox',
  41,
  '5715cd371a6bde7e26435728f45456980214b81bc1ce5f13f5dc2ed002d4fbc3'),
 ('compiler/native/tests/fixtures/negative_division.ox',
  54,
  '7ccacd24af5692e45f227b0ec6d5d0075db1604b510e17fff1cfb10417ad3afd'),
 ('compiler/native/tests/fixtures/scopes.ox',
  166,
  'e91db91f5f252ddd7bd9a08310c04cabc207024954e92416f00c0183cf6e2a4d'),
 ('compiler/native/tests/fixtures/short_circuit.ox',
  131,
  'a789a93f5f10dac69c67389e38ff0bd40f5acf95cb309cea361e9fec6134c990'),
 ('compiler/native/tests/fixtures/unit.ox',
  96,
  '3e651c48ad9db12bf7d44167e12158cce1e0adf98800a6c3ac2db8d88bd58880'),
 ('compiler/native/tests/fixtures/unreachable_error.ox',
  51,
  '1ec8b81b351357a5b5597aad6cfa9fd31e56d949d97bb3bf7d3548313107af11'))
CASES_JSON = ('compiler/native/tests/cases.json',
 83341,
 '41f3a995c32c48c20675e60a77d94a2b9518ab0d52bd406e89cdbc1bcc9eead6')
CASE_NAMES = ('forward',
 'control',
 'scopes',
 'short-circuit',
 'negative-division',
 'minimum',
 'unit',
 'comments',
 'boolean-false',
 'else-if',
 'late-type',
 'late-syntax',
 'unreachable-error',
 'immutable',
 'active-shadow',
 'escaped-scope',
 'function-shadow',
 'call-type',
 'call-arity',
 'condition-type',
 'break-outside',
 'missing-return',
 'positive-minimum-magnitude',
 'missing-main',
 'main-argument',
 'recursive',
 'indirect-recursive',
 'recursive-sum',
 'mutual-recursion',
 'last-live-frame',
 'call-frame-limit',
 'i32-array-inferred',
 'unused-read-stdin',
 'unsupported-import',
 'unterminated-comment',
 'overflow-add',
 'overflow-subtract',
 'overflow-multiply',
 'overflow-negate',
 'division-zero',
 'remainder-zero',
 'division-minimum',
 'remainder-minimum',
 'argument-order',
 'conditional-scopes',
 'basic-comments',
 'nested-if',
 'byte-max',
 'byte-arithmetic',
 'byte-unsigned-order',
 'byte-conversion-roundtrip',
 'byte-conversion-bounds',
 'byte-literal-too-large',
 'byte-mixed-arithmetic',
 'byte-negation',
 'byte-widen-wrong-type',
 'byte-narrow-bool',
 'byte-invalid-suffix',
 'byte-conversion-argument',
 'byte-add-overflow',
 'byte-subtract-overflow',
 'byte-multiply-overflow',
 'byte-divide-zero',
 'byte-remainder-zero',
 'byte-narrow-negative',
 'byte-narrow-too-large',
 'i64-minimum',
 'i64-maximum',
 'i64-precise-arithmetic',
 'i64-negative-division',
 'i64-signed-order',
 'i64-conversions',
 'i64-missing-suffix',
 'i64-literal-too-high',
 'i64-literal-too-low',
 'i64-mixed-comparison',
 'i64-invalid-suffix',
 'i64-widen-wrong-type',
 'i64-add-overflow',
 'i64-subtract-overflow',
 'i64-multiply-overflow',
 'i64-negate-overflow',
 'i64-divide-zero',
 'i64-remainder-zero',
 'i64-divide-minimum',
 'i64-remainder-minimum',
 'i64-int-narrow-low',
 'i64-int-narrow-high',
 'i64-byte-narrow-low',
 'i64-byte-narrow-high',
 'bytes-return-and-pass',
 'bytes-ascii-escapes',
 'bytes-unicode-escapes',
 'bytes-empty',
 'bytes-copy-and-reassign',
 'bytes-maximum-literal',
 'bytes-invalid-escape',
 'bytes-invalid-hex',
 'bytes-invalid-unicode-surrogate',
 'bytes-invalid-unicode-scalar',
 'bytes-invalid-literal-break',
 'bytes-wrong-length',
 'bytes-wrong-index-type',
 'bytes-negative-index',
 'bytes-upper-index',
 'bytes-empty-index',
 'bytes-indexed-write',
 'bytes-write-from-same-array',
 'bytes-immutable-write',
 'bytes-wrong-write-value',
 'bytes-wrong-write-index',
 'bytes-oversize-write-index',
 'bytes-write-evaluates-value-first',
 'bytes-list-value',
 'bytes-list-values-and-calls',
 'bytes-maximum-list',
 'bytes-list-wrong-type',
 'bytes-untyped-empty-list',
 'bytes-list-evaluation-order',
 'record-copy-and-field-update',
 'record-by-value-calls',
 'record-whole-assignment',
 'record-name-as-local-condition',
 'record-trailing-field-comma',
 'record-duplicate-name',
 'record-duplicate-field',
 'record-duplicate-initializer',
 'record-missing-initializer',
 'record-unknown-field',
 'record-wrong-field-type',
 'record-immutable-field-write',
 'record-wrong-field-write-type',
 'record-distinct-nominal-types',
 'record-move-only-not-copied',
 'record-public-signature-with-private-type',
 'record-aggregate-entry-result',
 'record-literal-source-order',
 'range-uses-exclusive-bound',
 'range-zero-iterations',
 'range-snapshots-bounds',
 'range-nearest-break-and-continue',
 'range-i32-upper-bound',
 'range-i64-upper-bound',
 'range-u8-upper-bound',
 'range-all-return-and-unreachable-increment',
 'range-name-reused-after-body',
 'range-array-length',
 'range-index-is-immutable',
 'range-index-not-visible-after-loop',
 'range-mismatched-bounds',
 'range-noninteger-bounds',
 'range-inclusive-is-unsupported',
 'range-index-cannot-shadow-binding',
 'range-evaluates-start-first',
 'range-evaluates-end-before-iteration',
 'character-ascii',
 'character-raw-multibyte',
 'character-nul',
 'character-maximum',
 'character-hex',
 'character-quote-escape',
 'character-backslash-escape',
 'character-comparison',
 'character-record-field',
 'utf8-comment-and-byte-array',
 'character-empty',
 'character-multiple-scalars',
 'character-raw-control',
 'character-bad-hex',
 'character-surrogate',
 'character-too-large',
 'character-no-scalar-digits',
 'character-bad-escape',
 'character-arithmetic',
 'character-no-implicit-cast',
 'character-no-numeric-range',
 'utf8-non-ascii-identifier',
 'u32-maximum',
 'u32-divide',
 'u32-remainder',
 'u32-unsigned-order',
 'u32-checked-mixed-casts',
 'u32-upper-range',
 'u32-record-field',
 'character-to-u32',
 'u32-to-character',
 'character-pre-surrogate',
 'character-post-surrogate',
 'character-u8-conversion',
 'character-round-trips-every-scalar',
 'u32-literal-range',
 'u32-negative-literal',
 'u32-mixed-operands',
 'character-cast-from-bool',
 'u32-add-overflow',
 'u32-subtract-overflow',
 'u32-product-overflow',
 'u32-zero-divisor',
 'u32-zero-remainder-divisor',
 'u32-convert-negative-i32',
 'u32-convert-large-i64',
 'u32-narrow-i32',
 'u32-narrow-u8',
 'character-negative-conversion',
 'character-conversion-surrogate',
 'character-conversion-high-surrogate',
 'character-conversion-upper-bound',
 'character-conversion-before-narrowing',
 'i32-array-reinitialize-after-move',
 'i64-array-parameter-and-result',
 'bool-array-write',
 'char-array-value',
 'u32-array-unsigned-value',
 'array-negative-index',
 'array-end-index',
 'array-rhs-before-index',
 'array-initialization-order',
 'array-wrong-length',
 'array-assignment-wrong-element',
 'array-signature-different-elements',
 'array-nested',
 'array-move-returning-branch',
 'array-move-in-both-branches',
 'array-move-local-to-loop',
 'array-move-branch-join',
 'array-move-before-length',
 'byte-array-move-before-access',
 'array-move-during-index-read',
 'array-move-during-index-write',
 'array-move-in-loop',
 'owned-record-by-value',
 'owned-record-destructure-arrays',
 'owned-record-parameter-and-result',
 'copy-record-destructure',
 'owned-record-reinitialize',
 'record-destructure-distinct-types',
 'record-destructure-missing-field',
 'record-destructure-duplicate-field',
 'record-destructure-duplicate-binding',
 'record-destructure-unknown-field',
 'record-use-after-destructure',
 'record-move-branch-join',
 'record-field-write-after-rhs-move',
 'copy-record-array-field',
 'owned-record-array-field-replacement',
 'enum-unit-and-reordered-arms',
 'enum-wide-scalar-payload',
 'enum-array-payload',
 'enum-record-payload',
 'enum-branch-scalar-fallthrough',
 'enum-unused-payload',
 'enum-returning-branch-move',
 'enum-match-loop-control',
 'enum-match-requires-binding',
 'enum-wildcard-payload-rejected',
 'enum-return-type-mismatch',
 'enum-duplicate-variant',
 'enum-nonexhaustive-match',
 'enum-duplicate-arm',
 'enum-nominal-arm-mismatch',
 'enum-payload-type-mismatch',
 'enum-arm-missing-payload',
 'enum-move-before-second-match',
 'enum-move-branch-join',
 'enum-fallthrough-missing-return',
 'enum-branch-binding-scope',
 'local-slice-annotated',
 'local-slice-subrange',
 'local-slice-empty-at-end',
 'local-slice-wide',
 'local-slice-boolean',
 'local-slice-call-and-return',
 'local-slice-nested-write',
 'local-slice-loop-end',
 'local-slice-field',
 'local-slice-byte-buffer',
 'local-slice-vector',
 'local-slice-copy-record',
 'local-slice-replace-owner',
 'local-slice-grow-vector',
 'local-slice-replace-buffer',
 'local-slice-move-owner',
 'local-slice-write-owner',
 'local-slice-read-owner',
 'local-slice-read-parent',
 'local-slice-write-parent',
 'local-slice-escalate',
 'local-slice-missing-deref',
 'local-slice-wrong-type',
 'local-slice-bad-bound',
 'local-slice-mutable-binding',
 'local-slice-escape',
 'local-slice-stale-after-call',
 'local-slice-unused-reversed',
 'local-slice-unused-past-end',
 'local-slice-nested-past-end',
 'local-slice-negative',
 'slice-whole-array-length',
 'slice-wide-index',
 'slice-boolean-index',
 'slice-empty-length',
 'slice-reborrow',
 'slice-parallel-shared-arguments',
 'slice-loan-ends-before-write',
 'slice-nested-loan-ends-before-move',
 'slice-different-element-type',
 'slice-read-after-move',
 'slice-write-shared-reference',
 'slice-move-during-call',
 'slice-nested-move-during-call',
 'slice-return-reference',
 'slice-index-negative',
 'slice-index-empty',
 'slice-compiler-word-helper',
 'slice-character-index',
 'slice-u32-index',
 'slice-index-upper-bound',
 'slice-project-array',
 'slice-project-existing-slice',
 'slice-project-empty-tail',
 'slice-project-wide-element',
 'slice-project-two-shared-ranges',
 'slice-project-negative-bound',
 'slice-project-reversed-bounds',
 'slice-project-end-outside',
 'slice-project-read-past-view',
 'slice-project-endpoints-evaluate-left-first',
 'slice-project-checks-after-end-evaluates',
 'slice-project-owner-moved-in-bound',
 'slice-project-owner-moved-in-later-argument',
 'slice-project-integer-bound-type',
 'mutable-slice-owner-sees-store',
 'mutable-slice-mutate-and-reborrow',
 'mutable-slice-projected-store',
 'mutable-slice-distinct-writable-owners',
 'mutable-slice-distinct-shared-and-mutable',
 'mutable-slice-nested-call-releases',
 'mutable-slice-scalar-read-before-borrow',
 'mutable-slice-empty-tail',
 'mutable-slice-aligned-wide-store',
 'mutable-slice-loop-updates',
 'mutable-slice-negative-write',
 'mutable-slice-write-past-projection',
 'mutable-slice-write-empty',
 'mutable-slice-store-evaluates-value-first',
 'mutable-slice-immutable-owner',
 'mutable-slice-upgrade-shared-view',
 'mutable-slice-duplicate-exclusive-view',
 'mutable-slice-shared-then-exclusive',
 'mutable-slice-exclusive-then-nested-read',
 'mutable-slice-exclusive-then-index-read',
 'mutable-slice-exclusive-then-nested-move',
 'mutable-slice-project-alias',
 'mutable-slice-project-bound-move',
 'mutable-slice-return-unsupported',
 'mutable-slice-boolean-store',
 'mutable-slice-character-store',
 'mutable-slice-unsigned-store',
 'mutable-slice-byte-store',
 'bitwise-precedence',
 'bitwise-arithmetic-and-boolean-precedence',
 'bitwise-signed-precision',
 'bitwise-byte-width',
 'bitwise-u32-width',
 'bitwise-complement-byte',
 'bitwise-complement-signed',
 'bitwise-slice-and-parentheses',
 'bitwise-evaluates-left-first',
 'bitwise-bool',
 'bitwise-character',
 'bitwise-mixed-width',
 'bitwise-separated-operator',
 'bitwise-complement-bool',
 'shift-precedence',
 'shift-i32-sign',
 'shift-i64-sign',
 'shift-i64-high-bit',
 'shift-u32-zero-fill',
 'shift-u8-truncates',
 'shift-u8-zero-fill',
 'shift-u8-zero-count',
 'shift-short-circuit',
 'shift-negative-count',
 'shift-u8-width-count',
 'shift-i64-width-count',
 'shift-i64-count-before-truncation',
 'shift-largest-u32-count',
 'shift-bool-count',
 'shift-character-value',
 'shift-separated-angle',
 'shift-comment-between-angles',
 'u64-zero',
 'u64-signed-maximum',
 'u64-high-bit',
 'u64-high-bit-next',
 'u64-maximum',
 'u64-unsigned-order',
 'u64-cross-sign',
 'u64-product',
 'u64-division',
 'u64-high-divisor',
 'u64-remainder',
 'u64-remainder-high',
 'u64-shift',
 'u64-count',
 'u64-mask',
 'u64-upper-range',
 'u64-signed-conversions',
 'u64-unsigned-conversions',
 'u64-to-u8',
 'u64-to-i32',
 'u64-to-u32',
 'u64-to-i64',
 'u64-to-u64',
 'u64-to-char',
 'u64-slice',
 'u64-field',
 'u64-vector',
 'u64-vector-record',
 'u64-add-overflow',
 'u64-subtract-overflow',
 'u64-product-overflow',
 'u64-zero-divisor',
 'u64-zero-remainder-divisor',
 'u64-shift-width',
 'u64-count-before-narrowing',
 'u64-negative-i32',
 'u64-negative-i64',
 'u64-reject-i32',
 'u64-reject-u32',
 'u64-reject-u8',
 'u64-reject-i64',
 'u64-reject-char',
 'u64-literal-range',
 'u64-long-literal',
 'u64-suffix',
 'u64-negation',
 'u64-mixed-width',
 'u64-mixed-sign',
 'array-field-write',
 'array-field-length',
 'array-field-index-negative',
 'array-field-write-end',
 'array-field-order',
 'array-field-index-type',
 'array-field-store-type',
 'array-field-borrow-read',
 'array-field-borrow-write',
 'array-field-move-index',
 'array-field-move-store',
 'array-field-ref',
 'array-field-immutable',
 'array-field-shared',
 'array-field-high')


def require(condition, message):
    if not condition:
        raise RuntimeError(message)


def metadata(value):
    return (value.st_dev, value.st_ino, value.st_mode, value.st_nlink,
            value.st_size, value.st_mtime_ns, value.st_ctime_ns)


def read_exact(root: Path, row) -> bytes:
    name, length, digest = row
    path = root / name

    def no_symlink():
        require(not any(parent.is_symlink() for parent in (path, *path.parents)),
                "symlink in scalar compiler fixture input: " + name)

    try:
        no_symlink()
        before = path.stat()
        require(stat.S_ISREG(before.st_mode) and before.st_nlink == 1
                and not before.st_mode & 0o111 and before.st_size == length,
                "nonregular or changed scalar compiler fixture input: " + name)
        descriptor = os.open(path, os.O_RDONLY | getattr(os, "O_NOFOLLOW", 0))
        with os.fdopen(descriptor, "rb") as stream:
            require(metadata(os.fstat(stream.fileno())) == metadata(before),
                    "scalar compiler fixture changed before read: " + name)
            body = stream.read(length + 1)
            after = os.fstat(stream.fileno())
        no_symlink()
        require(metadata(before) == metadata(after) == metadata(path.stat())
                and len(body) == length and hashlib.sha256(body).hexdigest() == digest,
                "scalar compiler fixture body identity mismatch: " + name)
        return body
    except OSError as error:
        raise RuntimeError("unreadable scalar compiler fixture input: " + str(error)) from error


def unique_object(pairs):
    require(len({key for key, _ in pairs}) == len(pairs), "duplicate scalar compiler case field")
    return dict(pairs)


def authenticated_inputs(root: Path, *, required: bool = False):
    require(isinstance(FIXTURE_FILES, tuple) and len(FIXTURE_FILES) == 11
            and all(type(name) is str and re.fullmatch(r"[a-z_]+\.ox", name) for name in FIXTURE_FILES),
            "invalid scalar compiler fixture filename inventory")
    expected = {FIXTURE_ROOT + "/" + name for name in FIXTURE_FILES}
    require(len(expected) == 11, "duplicate scalar compiler fixture filename")
    require(isinstance(FIXTURE_INPUTS, tuple) and len(FIXTURE_INPUTS) == 11
            and all(isinstance(row, tuple) and len(row) == 3 and type(row[0]) is str
                    and type(row[1]) is int and 0 < row[1] <= 65536 and type(row[2]) is str
                    and re.fullmatch(r"[0-9a-f]{64}", row[2]) for row in FIXTURE_INPUTS)
            and {row[0] for row in FIXTURE_INPUTS} == expected,
            "invalid exact scalar compiler fixture-data inventory")
    require(isinstance(CASES_JSON, tuple) and len(CASES_JSON) == 3
            and CASES_JSON[0] == PROJECT + "/tests/cases.json"
            and type(CASES_JSON[1]) is int and 0 < CASES_JSON[1] <= 96 * 1024
            and type(CASES_JSON[2]) is str and re.fullmatch(r"[0-9a-f]{64}", CASES_JSON[2]),
            "invalid scalar compiler case manifest identity")
    selected = (CASES_JSON, *FIXTURE_INPUTS)
    paths = [root / row[0] for row in selected]
    if (not required and not (root / PROJECT / "oxid.toml").exists()
            and not any(path.exists() or path.is_symlink() for path in paths)):
        return None
    return {row[0]: read_exact(root, row) for row in selected}


def parse_cases(inputs):
    try:
        cases = json.loads(inputs[CASES_JSON[0]].decode("utf-8"), object_pairs_hook=unique_object)
    except (ValueError, UnicodeError) as error:
        raise RuntimeError("invalid scalar compiler case manifest: " + str(error)) from error
    require(isinstance(cases, list) and len(cases) == 454
            and all(isinstance(case, dict) for case in cases),
            "scalar compiler acceptance requires all 454 cases")
    require(tuple(case.get("name") for case in cases) == CASE_NAMES
            and len(set(CASE_NAMES)) == 454,
            "scalar compiler acceptance case names or order changed")
    sources, referenced = {}, []
    for case in cases:
        name, kind = case["name"], case.get("kind")
        require(type(name) is str and re.fullmatch(r"[a-z][a-z0-9-]*", name)
                and type(case.get("reference")) is bool and kind in ("value", "reject", "runtime"),
                "invalid scalar compiler case role")
        fields = {"name", "kind", "reference"}
        fields.add("file" if "file" in case else "source")
        if kind == "value":
            fields.add("stdout")
            require(type(case.get("stdout")) is str, "missing scalar compiler value expectation")
        elif kind == "runtime":
            fields.add("error")
            require(type(case.get("error")) is str and bool(case["error"]),
                    "missing scalar compiler runtime failure expectation")
        require(set(case) == fields, "unexpected scalar compiler case fields")
        if "file" in case:
            require(type(case["file"]) is str and case["file"] in FIXTURE_FILES,
                    "unregistered scalar compiler subject input")
            referenced.append(case["file"])
            sources[name] = inputs[FIXTURE_ROOT + "/" + case["file"]]
        else:
            require(type(case["source"]) is str and bool(case["source"]),
                    "missing scalar compiler inline input")
            sources[name] = case["source"].encode("utf-8")
    require(len(referenced) == 11 and set(referenced) == set(FIXTURE_FILES),
            "scalar compiler file fixtures must each be exercised once")
    require({kind: sum(case["kind"] == kind for case in cases) for kind in ("value", "reject", "runtime")}
            == {"value": 192, "reject": 166, "runtime": 96},
            "scalar compiler positive, negative or runtime case census changed")
    return cases, sources


def load_cases(root: Path):
    """Capture every exact case and its source bytes before native acceptance."""
    return parse_cases(authenticated_inputs(root, required=True))


def fixture_data_sources(root: Path) -> set[Path]:
    inputs = authenticated_inputs(root)
    if inputs is None:
        return set()
    parse_cases(inputs)
    return {root / row[0] for row in FIXTURE_INPUTS}
