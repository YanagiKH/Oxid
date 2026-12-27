#!/usr/bin/env python3
from __future__ import annotations

import hashlib
import json
import os
import re
import stat
import subprocess
import sys
import tempfile
import tomllib
import xml.etree.ElementTree as ET
from pathlib import Path

from verify_feature_status import verify_feature_status
from verify_fixture_data import fixture_data_sources as predecessor_fixture_data_sources
from verify_bounded_byte_storage import fixture_data_sources as byte_storage_fixture_data_sources
from verify_typed_vector_fixture_data import fixture_data_sources as typed_vector_fixture_data_sources
from verify_copy_record_fixture_data import fixture_data_sources as copy_record_fixture_data_sources
from verify_owned_record_vector_fixture_data import fixture_data_sources as owned_record_vector_fixture_data_sources
from verify_typed_formatter import verify as verify_typed_formatter
from verify_native_compiler_fixture_data import fixture_data_sources as native_compiler_fixture_data_sources


ROOT = Path(__file__).resolve().parents[1]

OWNED_TEXT_FIXTURE_DATA = (
    ("examples/typed-owned-text/tests/reject/moved-text.ox", 339,
     "db08b59ca6f6db3ab3ccb3c8eb895cdca48ee943eb9ad4b3c10e284d265d4ae0"),
    ("examples/typed-owned-text/tests/reject/private-bytes.ox", 118,
     "da3414761377dd29ca4bd675eed764c129e21d74b5dd422e62fa7a314795bfd7"),
    ("examples/typed-owned-text/tests/reject/returned-borrow.ox", 115,
     "6a75df1de672eb374b66254f3dd72dc6b4affb2be3ffa70c0e299563cf352bf7"),
    ("examples/typed-owned-text/tests/reject/self-append.ox", 159,
     "de3d0d6de585e85771d3a77ffa554f50fd8795bdcab6dcd57c45d852cfe506da"),
)


def owned_text_fixture_data_sources(root: Path) -> set[Path]:
    """Authenticate only the four exact rejection sources, never their neighbors."""
    expected = {"examples/typed-owned-text/tests/reject/" + name + ".ox" for name in
                ("moved-text", "private-bytes", "returned-borrow", "self-append")}
    if (not isinstance(OWNED_TEXT_FIXTURE_DATA, tuple) or len(OWNED_TEXT_FIXTURE_DATA) != 4
            or any(not isinstance(row, tuple) or len(row) != 3 or type(row[0]) is not str
                   or type(row[1]) is not int or row[1] < 0 or type(row[2]) is not str
                   or re.fullmatch(r"[0-9a-f]{64}", row[2]) is None for row in OWNED_TEXT_FIXTURE_DATA)
            or {row[0] for row in OWNED_TEXT_FIXTURE_DATA} != expected):
        raise RuntimeError("invalid exact owned-text fixture-data inventory")
    paths = {root / name for name in expected}
    if (not (root / "examples/typed-owned-text/oxid.toml").exists()
            and not any(path.exists() or path.is_symlink() for path in paths)):
        return set()

    def metadata(value):
        return (value.st_dev, value.st_ino, value.st_mode, value.st_nlink,
                value.st_size, value.st_mtime_ns, value.st_ctime_ns)

    def no_symlink(path):
        if any(parent.is_symlink() for parent in (path, *path.parents)):
            raise RuntimeError("symlink in owned-text fixture-data input: " + str(path))

    try:
        for name, length, digest in OWNED_TEXT_FIXTURE_DATA:
            path = root / name
            no_symlink(path)
            before = path.stat()
            if (not stat.S_ISREG(before.st_mode) or before.st_nlink != 1
                    or before.st_mode & 0o111 or before.st_size != length):
                raise RuntimeError("nonregular or changed owned-text fixture-data input: " + name)
            descriptor = os.open(path, os.O_RDONLY | getattr(os, "O_NOFOLLOW", 0))
            with os.fdopen(descriptor, "rb") as stream:
                if metadata(os.fstat(stream.fileno())) != metadata(before):
                    raise RuntimeError("owned-text fixture-data changed before read: " + name)
                body = stream.read(length + 1)
                after = os.fstat(stream.fileno())
            no_symlink(path)
            if (metadata(before) != metadata(after) or metadata(path.stat()) != metadata(before)
                    or len(body) != length or hashlib.sha256(body).hexdigest() != digest):
                raise RuntimeError("owned-text fixture-data body identity mismatch: " + name)
        return paths
    except OSError as error:
        raise RuntimeError("unreadable owned-text fixture-data input: " + str(error)) from error


def fixture_data_sources(root: Path) -> set[Path]:
    """Explicit DATA successors; predecessor registrations stay intact."""
    previous = predecessor_fixture_data_sources(root)
    current = byte_storage_fixture_data_sources(root)
    if previous & current:
        raise RuntimeError("byte-storage DATA overlaps predecessor inventory")
    vectors = typed_vector_fixture_data_sources(root)
    if vectors & (previous | current):
        raise RuntimeError("typed-vector DATA overlaps predecessor inventory")
    copies = copy_record_fixture_data_sources(root)
    if copies & (previous | current | vectors):
        raise RuntimeError("Copy record DATA overlaps predecessor inventory")
    owned_vectors = owned_record_vector_fixture_data_sources(root)
    if owned_vectors & (previous | current | vectors | copies):
        raise RuntimeError("owned-record vector DATA overlaps predecessor inventory")
    text = owned_text_fixture_data_sources(root)
    if text & (previous | current | vectors | copies | owned_vectors):
        raise RuntimeError("owned-text DATA overlaps predecessor inventory")
    compiler_inputs = native_compiler_fixture_data_sources(root)
    if compiler_inputs & (previous | current | vectors | copies | owned_vectors | text):
        raise RuntimeError("scalar compiler DATA overlaps predecessor inventory")
    return previous | current | vectors | copies | owned_vectors | text | compiler_inputs

RUNNABLE_GROUPS = ("tests", "examples", "tools", "apps")
RUNNABLE_PACKAGE_FILES = (
    "packages/demo/package.ox",
    "packages/demo/src/main.ox",
    "packages/demo/src/interop.ox",
    "packages/demo/tests/smoke.ox",
    "packages/workflow_preview.ox",
)
# Exact typed fixture inventory; all other checked-in .ox files retain their
# existing legacy checks. Never exclude an entire fixture directory.
TYPED_SOURCE_FILES = ("fixtures/owned_source/batch.ox", "fixtures/typed-byte-storage/main.ox")
# These are real manifest applications. Only the enumerated source members
# enter their package graph; neighboring files retain ordinary source checks.
TYPED_MANIFEST_PROJECTS = {
    "apps/byte-count": (
        "apps/byte-count/src/main.ox",
        "apps/byte-count/tests/counts.ox",
        "apps/byte-count/packages/counts/src/lib.ox",
        "apps/byte-count/packages/report/src/lib.ox",
    ),
    "apps/frame-filter": (
        "apps/frame-filter/src/main.ox",
        "apps/frame-filter/tests/codec.ox",
        "apps/frame-filter/packages/codec/src/lib.ox",
        "apps/frame-filter/packages/output/src/lib.ox",
    ),
    "apps/byte-reverse": (
        "apps/byte-reverse/app/src/main.ox",
        "apps/byte-reverse/binary/src/lib.ox",
        "apps/byte-reverse/reverse/src/lib.ox",
    ),
    "packages/utf8_text": (
        "packages/utf8_text/src/lib.ox",
    ),
    "apps/utf8-normalize": (
        "apps/utf8-normalize/app/src/main.ox",
        "apps/utf8-normalize/contracts/src/main.ox",
    ),
    "examples/projects/owned_enum_payload_acceptance/ready": (
        "examples/projects/owned_enum_payload_acceptance/ready/src/main.ox",
        "examples/projects/owned_enum_payload_acceptance/ready/src/flow.ox",
    ),
    "examples/projects/owned_enum_payload_acceptance/failed": (
        "examples/projects/owned_enum_payload_acceptance/failed/src/main.ox",
        "examples/projects/owned_enum_payload_acceptance/failed/src/flow.ox",
    ),
    "examples/projects/owned_enum_payload_acceptance/values": (
        "examples/projects/owned_enum_payload_acceptance/values/src/main.ox",
    ),
    "examples/projects/owned_enum_payload_acceptance/library": (
        "examples/projects/owned_enum_payload_acceptance/library/src/lib.ox",
        "examples/projects/owned_enum_payload_acceptance/library/src/model.ox",
    ),
    "examples/typed-unicode-range": ("examples/typed-unicode-range/src/main.ox",),
    "packages/float_vector": ("packages/float_vector/src/lib.ox",),
    "examples/typed-float-vector": (
        "examples/typed-float-vector/src/main.ox",
        "examples/typed-float-vector/tests/vector.ox",
    ),
    "examples/typed-vectors": (
        "examples/typed-vectors/src/main.ox",
        "examples/typed-vectors/tests/vectors.ox",
    ),
    "examples/copy-records": (
        "examples/copy-records/src/main.ox",
        "examples/copy-records/tests/copies.ox",
    ),
    "examples/copy-record-vectors": (
        "examples/copy-record-vectors/src/main.ox",
        "examples/copy-record-vectors/tests/records.ox",
    ),
    "examples/owned-record-vectors": (
        "examples/owned-record-vectors/src/main.ox",
        "examples/owned-record-vectors/tests/messages.ox",
    ),
    "examples/typed-owned-text": (
        "examples/typed-owned-text/src/main.ox",
        "examples/typed-owned-text/tests/text.ox",
    ),
    "packages/matrix": ("packages/matrix/src/lib.ox",),
    "examples/typed-matrix": ("examples/typed-matrix/src/main.ox", "examples/typed-matrix/tests/contracts.ox"),
    "apps/cpu-training": (
        'apps/cpu-training/checkpoint/src/lib.ox',
        'apps/cpu-training/checkpoint/src/pipeline.ox',
        'apps/cpu-training/checkpoint/src/training.ox',
        'apps/cpu-training/checkpoint/storage/src/lib.ox',
        'apps/cpu-training/tensor/src/codec.ox',
        'apps/cpu-training/tensor/src/data.ox',
        'apps/cpu-training/tensor/src/data/checkpoint.ox',
        'apps/cpu-training/tensor/src/data/sampler_checkpoint.ox',
        'apps/cpu-training/tensor/src/data/session.ox',
        'apps/cpu-training/tensor/src/graph.ox',
        'apps/cpu-training/tensor/src/lib.ox',
        'apps/cpu-training/tensor/src/model.ox',
        'apps/cpu-training/tensor/src/model/checkpoint.ox',
        'apps/cpu-training/tensor/src/model/session.ox',
        'apps/cpu-training/tensor/src/optimizer.ox',
        'apps/cpu-training/tensor/src/optimizer/checkpoint.ox',
        'apps/cpu-training/tensor/src/view.ox',
        'apps/cpu-training/trainer/src/main.ox',
        'apps/cpu-training/trainer/src/options.ox',
        'apps/cpu-training/trainer/src/report.ox',
        'apps/cpu-training/trainer/src/training.ox',
        'apps/cpu-training/trainer/tests/optimizers.ox',
        'apps/cpu-training/trainer/tests/tensor.ox',
    ),
    "apps/minibatch-training": (
        'apps/minibatch-training/src/main.ox',
        'apps/minibatch-training/src/options.ox',
        'apps/minibatch-training/src/report.ox',
        'apps/minibatch-training/src/training.ox',
        'apps/minibatch-training/tests/data.ox',
    ),
    "apps/streaming-training": (
        'apps/streaming-training/src/main.ox',
        'apps/streaming-training/src/checkpoint.ox',
        'apps/streaming-training/src/options.ox',
        'apps/streaming-training/src/report.ox',
        'apps/streaming-training/src/training.ox',
        'apps/streaming-training/tests/reader.ox',
        'apps/streaming-training/tests/seek.ox',
        'apps/streaming-training/reader/src/lib.ox',
    ),
    "apps/sequence-training": (
        "apps/sequence-training/src/main.ox",
        "apps/sequence-training/src/checkpoint.ox",
        "apps/sequence-training/src/network.ox",
    ),
    "apps/counter-service": (
        "apps/counter-service/src/main.ox",
        "apps/counter-service/src/http.ox",
        "apps/counter-service/src/storage.ox",
        "apps/counter-service/src/db.ox",
        "apps/counter-service/src/requests_test.ox",
    ),
    "apps/retry": (
        "apps/retry/src/main.ox",
        "apps/retry/src/options.ox",
        "apps/retry/src/output.ox",
        "apps/retry/src/options_test.ox",
    ),
    "apps/file-worker": (
        "apps/file-worker/src/main.ox",
        "apps/file-worker/src/jobs.ox",
        "apps/file-worker/src/report.ox",
        "apps/file-worker/src/records_test.ox",
    ),
    "apps/parcel-rates": (
        "apps/parcel-rates/src/lib.ox",
        "apps/parcel-rates/src/tariff_test.ox",
    ),
    "packages/owned_vec": ("packages/owned_vec/src/lib.ox",),
    "packages/file_io": ("packages/file_io/src/lib.ox",),
    "examples/owned-vector-results": ("examples/owned-vector-results/src/main.ox",),
    "compiler/native": (
        "compiler/native/src/main.ox",
        "compiler/native/src/model.ox",
        "compiler/native/src/lexer.ox",
        "compiler/native/src/headers.ox",
        "compiler/native/src/parser.ox",
        "compiler/native/src/emit.ox",
        "compiler/native/src/delivery.ox",
        "compiler/native/src/vector_schema.ox",
        "compiler/native/src/decimal.ox",
    ),
    "packages/core_types": (
        "packages/core_types/src/lib.ox",
        "packages/core_types/src/option.ox",
        "packages/core_types/src/result.ox",
    ),
    "examples/typed-option-result": (
        "examples/typed-option-result/src/main.ox",
        "examples/typed-option-result/tests/outcomes.ox",
    ),
    "packages/arena": ("packages/arena/src/lib.ox",),
    "examples/typed-arena": (
        "examples/typed-arena/src/main.ox",
        "examples/typed-arena/tests/handles.ox",
    ),
    "packages/boxed": ("packages/boxed/src/lib.ox",),
    "examples/typed-box": (
        "examples/typed-box/src/main.ox",
        "examples/typed-box/tests/ownership.ox",
    ),
    "packages/int_map": ("packages/int_map/src/lib.ox",),
    "examples/typed-int-map": (
        "examples/typed-int-map/src/main.ox",
        "examples/typed-int-map/tests/map.ox",
    ),
    "packages/json": ("packages/json/src/lib.ox",),
    "examples/typed-json": (
        "examples/typed-json/src/main.ox",
        "examples/typed-json/tests/validation.ox",
    ),
    "packages/logging": ("packages/logging/src/lib.ox",),
    "examples/typed-logging": (
        "examples/typed-logging/src/main.ox",
        "examples/typed-logging/tests/records.ox",
    ),
    "packages/random": ("packages/random/src/lib.ox",),
    "examples/typed-random": (
        "examples/typed-random/src/main.ox",
        "examples/typed-random/tests/stream.ox",
    ),
    "packages/text_map": ("packages/text_map/src/lib.ox",),
    "examples/typed-text-map": (
        "examples/typed-text-map/src/main.ox",
        "examples/typed-text-map/tests/map.ox",
    ),
    "packages/utf8_stream": ("packages/utf8_stream/src/lib.ox",),
    "examples/typed-utf8-stream": (
        "examples/typed-utf8-stream/src/main.ox",
        "examples/typed-utf8-stream/tests/decode.ox",
    ),
}
# Library roots have no executable entry point; their dependent applications
# exercise the public interface and their own manifest check covers unused code.
TYPED_CHECK_ONLY_MANIFEST_PROJECTS = (
    # The native library clients run the declared tests and exercise each rate.
    "apps/parcel-rates",
    # Requires a source-path argument; its acceptance driver exercises execution.
    "compiler/native",
    "examples/projects/owned_enum_payload_acceptance/library",
    "apps/byte-reverse",
    "packages/utf8_text",
    "apps/utf8-normalize",
    "examples/typed-unicode-range",
    "packages/float_vector",
    "packages/matrix",
    "apps/cpu-training",
    "apps/minibatch-training",
    "apps/streaming-training",
    "apps/sequence-training",
    # The dedicated verifier feeds jobs, exercises retries and sends signals.
    "apps/counter-service",
    "apps/file-worker",
    "apps/retry",
    "packages/owned_vec",
    "packages/file_io",
    "packages/core_types",
    "packages/int_map",
    "packages/text_map",
    "packages/arena",
    "packages/boxed",
    "packages/json",
    "packages/random",
    "packages/utf8_stream",
    "packages/logging",
)
TYPED_TESTED_MANIFEST_PROJECTS = ("apps/byte-count", "apps/frame-filter", "examples/typed-float-vector", "examples/typed-matrix", "examples/typed-vectors")
TYPED_TESTED_MANIFEST_PROJECTS += ("examples/copy-records", "examples/copy-record-vectors")
TYPED_TESTED_MANIFEST_PROJECTS += ("examples/owned-record-vectors",)
TYPED_TESTED_MANIFEST_PROJECTS += ("examples/typed-owned-text", "examples/typed-option-result")
TYPED_TESTED_MANIFEST_PROJECTS += ("examples/typed-arena",)
TYPED_TESTED_MANIFEST_PROJECTS += ("examples/typed-int-map", "examples/typed-text-map", "examples/typed-box", "examples/typed-json")
TYPED_TESTED_MANIFEST_PROJECTS += ("examples/typed-random", "examples/typed-utf8-stream", "examples/typed-logging")
# Effectful roots are checked here, but run only by dedicated verifiers that
# supply their input explicitly. Shared modules count only once below.
TYPED_CHECK_ONLY_FILES = (
    "fixtures/typed-expression-samples/stdin.ox",
    "fixtures/typed-expression-samples/stack_stdin.ox",
    # This library export runs through its CPython host, not a standalone main.
    "apps/python-pricing/src/pricing.ox",
)
# Every member is explicitly named. Child files are checked through their root
# so their crate-relative imports preserve the real project context.
TYPED_PROJECTS = {
    "fixtures/typed-streaming-lexer/main.ox": (
        "fixtures/typed-streaming-lexer/main.ox",
        "fixtures/typed-streaming-lexer/data.ox",
        "fixtures/typed-streaming-lexer/frame.ox",
        "fixtures/typed-streaming-lexer/keywords.ox",
        "fixtures/typed-streaming-lexer/scanner.ox",
    ),
    "tests/fixtures/bounded_enum_scanner/main.ox": (
        "tests/fixtures/bounded_enum_scanner/main.ox",
        "tests/fixtures/bounded_enum_scanner/scanner.ox",
    ),
    "fixtures/typed-record-composition-samples/main.ox": (
        "fixtures/typed-record-composition-samples/main.ox",
        "fixtures/typed-record-composition-samples/model.ox",
        "fixtures/typed-record-composition-samples/ops.ox",
    ),
    "fixtures/typed-array-samples/main.ox": (
        "fixtures/typed-array-samples/main.ox",
        "fixtures/typed-array-samples/stats.ox",
        "fixtures/typed-array-samples/samples.ox",
    ),
    "fixtures/typed-project-batch/main.ox": (
        "fixtures/typed-project-batch/main.ox",
        "fixtures/typed-project-batch/jobs.ox",
        "fixtures/typed-project-batch/state.ox",
    ),
    "fixtures/typed-slice-samples/main.ox": (
        "fixtures/typed-slice-samples/main.ox",
        "fixtures/typed-slice-samples/buffers.ox",
        "fixtures/typed-slice-samples/stats.ox",
    ),
    "fixtures/typed-expression-samples/main.ox": (
        "fixtures/typed-expression-samples/main.ox",
        "fixtures/typed-expression-samples/arena.ox",
        "fixtures/typed-expression-samples/scanner.ox",
        "fixtures/typed-expression-samples/parser.ox",
        "fixtures/typed-expression-samples/evaluator.ox",
    ),
    "fixtures/typed-expression-samples/stack_main.ox": (
        "fixtures/typed-expression-samples/stack_main.ox",
        "fixtures/typed-expression-samples/stack_code.ox",
        "fixtures/typed-expression-samples/lowering.ox",
        "fixtures/typed-expression-samples/arena.ox",
        "fixtures/typed-expression-samples/scanner.ox",
        "fixtures/typed-expression-samples/parser.ox",
        "fixtures/typed-expression-samples/evaluator.ox",
    ),
    "fixtures/typed-expression-samples/artifact_main.ox": (
        "fixtures/typed-expression-samples/artifact_main.ox",
        "fixtures/typed-expression-samples/artifact_writer.ox",
        "fixtures/typed-expression-samples/arena.ox",
        "fixtures/typed-expression-samples/scanner.ox",
        "fixtures/typed-expression-samples/parser.ox",
        "fixtures/typed-expression-samples/evaluator.ox",
        "fixtures/typed-expression-samples/stack_code.ox",
        "fixtures/typed-expression-samples/lowering.ox",
    ),
    "fixtures/typed-expression-samples/artifact_load.ox": (
        "fixtures/typed-expression-samples/artifact_load.ox",
        "fixtures/typed-expression-samples/artifact_reader.ox",
    ),
    "fixtures/typed-lexer-samples/main.ox": (
        "fixtures/typed-lexer-samples/main.ox",
        "fixtures/typed-lexer-samples/tape.ox",
        "fixtures/typed-lexer-samples/transcript.ox",
        "fixtures/typed-lexer-samples/lexer.ox",
        "fixtures/typed-lexer-samples/keywords.ox",
        "fixtures/typed-lexer-samples/lexer_core.ox",
        "fixtures/typed-lexer-samples/buffers.ox",
    ),
    "fixtures/typed-lexer-samples/admission.ox": (
        "fixtures/typed-lexer-samples/admission.ox",
        "fixtures/typed-lexer-samples/tape.ox",
        "fixtures/typed-lexer-samples/transcript.ox",
        "fixtures/typed-lexer-samples/buffers.ox",
    ),
    # Synthetic bank/carrier admission only; this does not implement a parser.
    "fixtures/typed-lexer-samples/parser_admission.ox": (
        "fixtures/typed-lexer-samples/parser_admission.ox",
        "fixtures/typed-lexer-samples/buffers.ox",
        "fixtures/typed-lexer-samples/lexer_core.ox",
        "fixtures/typed-lexer-samples/keywords.ox",
        "fixtures/typed-lexer-samples/parser_banks.ox",
        "fixtures/typed-lexer-samples/parser_probe_output.ox",
    ),
    # Real scalar parser process; its dedicated controller supplies stdin.
    "fixtures/typed-lexer-samples/parser_main.ox": (
        "fixtures/typed-lexer-samples/parser_main.ox",
        "fixtures/typed-lexer-samples/buffers.ox",
        "fixtures/typed-lexer-samples/lexer_core.ox",
        "fixtures/typed-lexer-samples/keywords.ox",
        "fixtures/typed-lexer-samples/parser_state.ox",
        "fixtures/typed-lexer-samples/parser_signature.ox",
        "fixtures/typed-lexer-samples/parser_atom.ox",
        "fixtures/typed-lexer-samples/parser_call.ox",
        "fixtures/typed-lexer-samples/parser_expression.ox",
        "fixtures/typed-lexer-samples/parser_statement.ox",
        "fixtures/typed-lexer-samples/parser_control.ox",
        "fixtures/typed-lexer-samples/parser_driver.ox",
        "fixtures/typed-lexer-samples/parser_output.ox",
    ),
    # Static component roots consume explicit process input in dedicated gates.
    "fixtures/typed-lexer-samples/static_main.ox": (
        "fixtures/typed-lexer-samples/static_main.ox",
        "fixtures/typed-lexer-samples/buffers.ox",
        "fixtures/typed-lexer-samples/lexer_core.ox",
        "fixtures/typed-lexer-samples/keywords.ox",
        "fixtures/typed-lexer-samples/static_state.ox",
        "fixtures/typed-lexer-samples/static_common.ox",
        "fixtures/typed-lexer-samples/static_probe.ox",
        "fixtures/typed-lexer-samples/static_output.ox",
        "fixtures/typed-lexer-samples/static_column.ox",
        "fixtures/typed-lexer-samples/parser_state.ox",
        "fixtures/typed-lexer-samples/parser_signature.ox",
        "fixtures/typed-lexer-samples/parser_atom.ox",
        "fixtures/typed-lexer-samples/parser_call.ox",
        "fixtures/typed-lexer-samples/parser_expression.ox",
        "fixtures/typed-lexer-samples/parser_statement.ox",
        "fixtures/typed-lexer-samples/parser_control.ox",
        "fixtures/typed-lexer-samples/parser_driver.ox",
        "fixtures/typed-lexer-samples/parser_output.ox",
    ),
    "fixtures/typed-lexer-samples/resolver_main.ox": (
        "fixtures/typed-lexer-samples/resolver_main.ox",
        "fixtures/typed-lexer-samples/buffers.ox",
        "fixtures/typed-lexer-samples/lexer_core.ox",
        "fixtures/typed-lexer-samples/keywords.ox",
        "fixtures/typed-lexer-samples/static_state.ox",
        "fixtures/typed-lexer-samples/static_common.ox",
        "fixtures/typed-lexer-samples/resolver_names.ox",
        "fixtures/typed-lexer-samples/resolver_driver.ox",
        "fixtures/typed-lexer-samples/resolver_output.ox",
        "fixtures/typed-lexer-samples/static_output.ox",
        "fixtures/typed-lexer-samples/static_column.ox",
        "fixtures/typed-lexer-samples/parser_state.ox",
        "fixtures/typed-lexer-samples/parser_signature.ox",
        "fixtures/typed-lexer-samples/parser_atom.ox",
        "fixtures/typed-lexer-samples/parser_call.ox",
        "fixtures/typed-lexer-samples/parser_expression.ox",
        "fixtures/typed-lexer-samples/parser_statement.ox",
        "fixtures/typed-lexer-samples/parser_control.ox",
        "fixtures/typed-lexer-samples/parser_driver.ox",
        "fixtures/typed-lexer-samples/parser_output.ox",
    ),
    "fixtures/typed-lexer-samples/typed_main.ox": (
        "fixtures/typed-lexer-samples/typed_main.ox",
        "fixtures/typed-lexer-samples/buffers.ox",
        "fixtures/typed-lexer-samples/lexer_core.ox",
        "fixtures/typed-lexer-samples/keywords.ox",
        "fixtures/typed-lexer-samples/static_state.ox",
        "fixtures/typed-lexer-samples/static_common.ox",
        "fixtures/typed-lexer-samples/resolver_names.ox",
        "fixtures/typed-lexer-samples/resolver_driver.ox",
        "fixtures/typed-lexer-samples/static_column.ox",
        "fixtures/typed-lexer-samples/typed_diagnostic.ox",
        "fixtures/typed-lexer-samples/typed_expression.ox",
        "fixtures/typed-lexer-samples/typed_statement.ox",
        "fixtures/typed-lexer-samples/typed_driver.ox",
        "fixtures/typed-lexer-samples/typed_output.ox",
        "fixtures/typed-lexer-samples/parser_state.ox",
        "fixtures/typed-lexer-samples/parser_signature.ox",
        "fixtures/typed-lexer-samples/parser_atom.ox",
        "fixtures/typed-lexer-samples/parser_call.ox",
        "fixtures/typed-lexer-samples/parser_expression.ox",
        "fixtures/typed-lexer-samples/parser_statement.ox",
        "fixtures/typed-lexer-samples/parser_control.ox",
        "fixtures/typed-lexer-samples/parser_driver.ox",
        "fixtures/typed-lexer-samples/parser_output.ox",
    ),
    "fixtures/typed-lexer-samples/ast_consumer_probe.ox": (
        "fixtures/typed-lexer-samples/ast_consumer_probe.ox",
        "fixtures/typed-lexer-samples/buffers.ox",
        "fixtures/typed-lexer-samples/lexer_core.ox",
        "fixtures/typed-lexer-samples/keywords.ox",
        "fixtures/typed-lexer-samples/static_state.ox",
        "fixtures/typed-lexer-samples/static_common.ox",
        "fixtures/typed-lexer-samples/resolver_names.ox",
        "fixtures/typed-lexer-samples/resolver_driver.ox",
        "fixtures/typed-lexer-samples/static_column.ox",
        "fixtures/typed-lexer-samples/typed_diagnostic.ox",
        "fixtures/typed-lexer-samples/typed_expression.ox",
        "fixtures/typed-lexer-samples/typed_statement.ox",
        "fixtures/typed-lexer-samples/typed_driver.ox",
        "fixtures/typed-lexer-samples/typed_output.ox",
        "fixtures/typed-lexer-samples/parser_state.ox",
        "fixtures/typed-lexer-samples/ast_output.ox",
        "fixtures/typed-lexer-samples/ast_input.ox",
        "fixtures/typed-lexer-samples/ast_validate.ox",
        "fixtures/typed-lexer-samples/ast_expression.ox",
        "fixtures/typed-lexer-samples/ast_statement.ox",
        "fixtures/typed-lexer-samples/ast_block.ox",
    ),
    "fixtures/typed-lexer-samples/ast_static_main.ox": (
        "fixtures/typed-lexer-samples/ast_static_main.ox",
        "fixtures/typed-lexer-samples/buffers.ox",
        "fixtures/typed-lexer-samples/lexer_core.ox",
        "fixtures/typed-lexer-samples/keywords.ox",
        "fixtures/typed-lexer-samples/static_state.ox",
        "fixtures/typed-lexer-samples/static_common.ox",
        "fixtures/typed-lexer-samples/resolver_names.ox",
        "fixtures/typed-lexer-samples/resolver_driver.ox",
        "fixtures/typed-lexer-samples/static_column.ox",
        "fixtures/typed-lexer-samples/typed_diagnostic.ox",
        "fixtures/typed-lexer-samples/typed_expression.ox",
        "fixtures/typed-lexer-samples/typed_statement.ox",
        "fixtures/typed-lexer-samples/typed_driver.ox",
        "fixtures/typed-lexer-samples/typed_output.ox",
        "fixtures/typed-lexer-samples/parser_state.ox",
        "fixtures/typed-lexer-samples/ast_output.ox",
        "fixtures/typed-lexer-samples/ast_input.ox",
        "fixtures/typed-lexer-samples/ast_validate.ox",
        "fixtures/typed-lexer-samples/ast_expression.ox",
        "fixtures/typed-lexer-samples/ast_statement.ox",
        "fixtures/typed-lexer-samples/ast_block.ox",
    ),
}
# Effectful projects retain exact module inventories, but only their roots are
# checked here. Dedicated controllers supply input and choose the entry mode.
TYPED_CHECK_ONLY_PROJECTS = (
    "fixtures/typed-streaming-lexer/main.ox",
    "fixtures/typed-expression-samples/artifact_main.ox",
    "fixtures/typed-expression-samples/artifact_load.ox",
    "fixtures/typed-lexer-samples/main.ox",
    "fixtures/typed-lexer-samples/admission.ox",
    "fixtures/typed-lexer-samples/parser_admission.ox",
    "fixtures/typed-lexer-samples/parser_main.ox",
    "fixtures/typed-lexer-samples/static_main.ox",
    "fixtures/typed-lexer-samples/resolver_main.ox",
    "fixtures/typed-lexer-samples/typed_main.ox",
    "fixtures/typed-lexer-samples/ast_consumer_probe.ox",
    "fixtures/typed-lexer-samples/ast_static_main.ox",
)
# Only these exact pairs of roots share these exact modules. Neither roots nor
# standalone/check-only files may overlap, and members are counted only once.
TYPED_PROJECT_SHARED_MEMBERS = {
    frozenset(("fixtures/typed-lexer-samples/main.ox",
               "fixtures/typed-lexer-samples/admission.ox")): (
        "fixtures/typed-lexer-samples/tape.ox",
        "fixtures/typed-lexer-samples/transcript.ox",
        "fixtures/typed-lexer-samples/buffers.ox",
    ),
    frozenset(("fixtures/typed-lexer-samples/main.ox",
               "fixtures/typed-lexer-samples/parser_admission.ox")): (
        "fixtures/typed-lexer-samples/buffers.ox",
        "fixtures/typed-lexer-samples/lexer_core.ox",
        "fixtures/typed-lexer-samples/keywords.ox",
    ),
    frozenset(("fixtures/typed-lexer-samples/admission.ox",
               "fixtures/typed-lexer-samples/parser_admission.ox")): (
        "fixtures/typed-lexer-samples/buffers.ox",
    ),
    frozenset(("fixtures/typed-lexer-samples/main.ox",
               "fixtures/typed-lexer-samples/parser_main.ox")): (
        "fixtures/typed-lexer-samples/buffers.ox",
        "fixtures/typed-lexer-samples/lexer_core.ox",
        "fixtures/typed-lexer-samples/keywords.ox",
    ),
    frozenset(("fixtures/typed-lexer-samples/admission.ox",
               "fixtures/typed-lexer-samples/parser_main.ox")): (
        "fixtures/typed-lexer-samples/buffers.ox",
    ),
    frozenset(("fixtures/typed-lexer-samples/parser_admission.ox",
               "fixtures/typed-lexer-samples/parser_main.ox")): (
        "fixtures/typed-lexer-samples/buffers.ox",
        "fixtures/typed-lexer-samples/lexer_core.ox",
        "fixtures/typed-lexer-samples/keywords.ox",
    ),
    frozenset(("fixtures/typed-expression-samples/main.ox",
               "fixtures/typed-expression-samples/stack_main.ox")): (
        "fixtures/typed-expression-samples/arena.ox",
        "fixtures/typed-expression-samples/scanner.ox",
        "fixtures/typed-expression-samples/parser.ox",
        "fixtures/typed-expression-samples/evaluator.ox",
    ),
    frozenset(("fixtures/typed-expression-samples/main.ox",
               "fixtures/typed-expression-samples/artifact_main.ox")): (
        "fixtures/typed-expression-samples/arena.ox",
        "fixtures/typed-expression-samples/scanner.ox",
        "fixtures/typed-expression-samples/parser.ox",
        "fixtures/typed-expression-samples/evaluator.ox",
    ),
    frozenset(("fixtures/typed-expression-samples/stack_main.ox",
               "fixtures/typed-expression-samples/artifact_main.ox")): (
        "fixtures/typed-expression-samples/arena.ox",
        "fixtures/typed-expression-samples/scanner.ox",
        "fixtures/typed-expression-samples/parser.ox",
        "fixtures/typed-expression-samples/evaluator.ox",
        "fixtures/typed-expression-samples/stack_code.ox",
        "fixtures/typed-expression-samples/lowering.ox",
    ),
    # Exact overlaps for the five named static component roots.
    frozenset(("fixtures/typed-lexer-samples/main.ox",
               "fixtures/typed-lexer-samples/static_main.ox")): (
        "fixtures/typed-lexer-samples/buffers.ox",
        "fixtures/typed-lexer-samples/lexer_core.ox",
        "fixtures/typed-lexer-samples/keywords.ox",
    ),
    frozenset(("fixtures/typed-lexer-samples/admission.ox",
               "fixtures/typed-lexer-samples/static_main.ox")): (
        "fixtures/typed-lexer-samples/buffers.ox",
    ),
    frozenset(("fixtures/typed-lexer-samples/parser_admission.ox",
               "fixtures/typed-lexer-samples/static_main.ox")): (
        "fixtures/typed-lexer-samples/buffers.ox",
        "fixtures/typed-lexer-samples/lexer_core.ox",
        "fixtures/typed-lexer-samples/keywords.ox",
    ),
    frozenset(("fixtures/typed-lexer-samples/parser_main.ox",
               "fixtures/typed-lexer-samples/static_main.ox")): (
        "fixtures/typed-lexer-samples/buffers.ox",
        "fixtures/typed-lexer-samples/lexer_core.ox",
        "fixtures/typed-lexer-samples/keywords.ox",
        "fixtures/typed-lexer-samples/parser_state.ox",
        "fixtures/typed-lexer-samples/parser_signature.ox",
        "fixtures/typed-lexer-samples/parser_atom.ox",
        "fixtures/typed-lexer-samples/parser_call.ox",
        "fixtures/typed-lexer-samples/parser_expression.ox",
        "fixtures/typed-lexer-samples/parser_statement.ox",
        "fixtures/typed-lexer-samples/parser_control.ox",
        "fixtures/typed-lexer-samples/parser_driver.ox",
        "fixtures/typed-lexer-samples/parser_output.ox",
    ),
    frozenset(("fixtures/typed-lexer-samples/main.ox",
               "fixtures/typed-lexer-samples/resolver_main.ox")): (
        "fixtures/typed-lexer-samples/buffers.ox",
        "fixtures/typed-lexer-samples/lexer_core.ox",
        "fixtures/typed-lexer-samples/keywords.ox",
    ),
    frozenset(("fixtures/typed-lexer-samples/admission.ox",
               "fixtures/typed-lexer-samples/resolver_main.ox")): (
        "fixtures/typed-lexer-samples/buffers.ox",
    ),
    frozenset(("fixtures/typed-lexer-samples/parser_admission.ox",
               "fixtures/typed-lexer-samples/resolver_main.ox")): (
        "fixtures/typed-lexer-samples/buffers.ox",
        "fixtures/typed-lexer-samples/lexer_core.ox",
        "fixtures/typed-lexer-samples/keywords.ox",
    ),
    frozenset(("fixtures/typed-lexer-samples/parser_main.ox",
               "fixtures/typed-lexer-samples/resolver_main.ox")): (
        "fixtures/typed-lexer-samples/buffers.ox",
        "fixtures/typed-lexer-samples/lexer_core.ox",
        "fixtures/typed-lexer-samples/keywords.ox",
        "fixtures/typed-lexer-samples/parser_state.ox",
        "fixtures/typed-lexer-samples/parser_signature.ox",
        "fixtures/typed-lexer-samples/parser_atom.ox",
        "fixtures/typed-lexer-samples/parser_call.ox",
        "fixtures/typed-lexer-samples/parser_expression.ox",
        "fixtures/typed-lexer-samples/parser_statement.ox",
        "fixtures/typed-lexer-samples/parser_control.ox",
        "fixtures/typed-lexer-samples/parser_driver.ox",
        "fixtures/typed-lexer-samples/parser_output.ox",
    ),
    frozenset(("fixtures/typed-lexer-samples/static_main.ox",
               "fixtures/typed-lexer-samples/resolver_main.ox")): (
        "fixtures/typed-lexer-samples/buffers.ox",
        "fixtures/typed-lexer-samples/lexer_core.ox",
        "fixtures/typed-lexer-samples/keywords.ox",
        "fixtures/typed-lexer-samples/static_state.ox",
        "fixtures/typed-lexer-samples/static_common.ox",
        "fixtures/typed-lexer-samples/static_output.ox",
        "fixtures/typed-lexer-samples/static_column.ox",
        "fixtures/typed-lexer-samples/parser_state.ox",
        "fixtures/typed-lexer-samples/parser_signature.ox",
        "fixtures/typed-lexer-samples/parser_atom.ox",
        "fixtures/typed-lexer-samples/parser_call.ox",
        "fixtures/typed-lexer-samples/parser_expression.ox",
        "fixtures/typed-lexer-samples/parser_statement.ox",
        "fixtures/typed-lexer-samples/parser_control.ox",
        "fixtures/typed-lexer-samples/parser_driver.ox",
        "fixtures/typed-lexer-samples/parser_output.ox",
    ),
    frozenset(("fixtures/typed-lexer-samples/main.ox",
               "fixtures/typed-lexer-samples/typed_main.ox")): (
        "fixtures/typed-lexer-samples/buffers.ox",
        "fixtures/typed-lexer-samples/lexer_core.ox",
        "fixtures/typed-lexer-samples/keywords.ox",
    ),
    frozenset(("fixtures/typed-lexer-samples/admission.ox",
               "fixtures/typed-lexer-samples/typed_main.ox")): (
        "fixtures/typed-lexer-samples/buffers.ox",
    ),
    frozenset(("fixtures/typed-lexer-samples/parser_admission.ox",
               "fixtures/typed-lexer-samples/typed_main.ox")): (
        "fixtures/typed-lexer-samples/buffers.ox",
        "fixtures/typed-lexer-samples/lexer_core.ox",
        "fixtures/typed-lexer-samples/keywords.ox",
    ),
    frozenset(("fixtures/typed-lexer-samples/parser_main.ox",
               "fixtures/typed-lexer-samples/typed_main.ox")): (
        "fixtures/typed-lexer-samples/buffers.ox",
        "fixtures/typed-lexer-samples/lexer_core.ox",
        "fixtures/typed-lexer-samples/keywords.ox",
        "fixtures/typed-lexer-samples/parser_state.ox",
        "fixtures/typed-lexer-samples/parser_signature.ox",
        "fixtures/typed-lexer-samples/parser_atom.ox",
        "fixtures/typed-lexer-samples/parser_call.ox",
        "fixtures/typed-lexer-samples/parser_expression.ox",
        "fixtures/typed-lexer-samples/parser_statement.ox",
        "fixtures/typed-lexer-samples/parser_control.ox",
        "fixtures/typed-lexer-samples/parser_driver.ox",
        "fixtures/typed-lexer-samples/parser_output.ox",
    ),
    frozenset(("fixtures/typed-lexer-samples/static_main.ox",
               "fixtures/typed-lexer-samples/typed_main.ox")): (
        "fixtures/typed-lexer-samples/buffers.ox",
        "fixtures/typed-lexer-samples/lexer_core.ox",
        "fixtures/typed-lexer-samples/keywords.ox",
        "fixtures/typed-lexer-samples/static_state.ox",
        "fixtures/typed-lexer-samples/static_common.ox",
        "fixtures/typed-lexer-samples/static_column.ox",
        "fixtures/typed-lexer-samples/parser_state.ox",
        "fixtures/typed-lexer-samples/parser_signature.ox",
        "fixtures/typed-lexer-samples/parser_atom.ox",
        "fixtures/typed-lexer-samples/parser_call.ox",
        "fixtures/typed-lexer-samples/parser_expression.ox",
        "fixtures/typed-lexer-samples/parser_statement.ox",
        "fixtures/typed-lexer-samples/parser_control.ox",
        "fixtures/typed-lexer-samples/parser_driver.ox",
        "fixtures/typed-lexer-samples/parser_output.ox",
    ),
    frozenset(("fixtures/typed-lexer-samples/resolver_main.ox",
               "fixtures/typed-lexer-samples/typed_main.ox")): (
        "fixtures/typed-lexer-samples/buffers.ox",
        "fixtures/typed-lexer-samples/lexer_core.ox",
        "fixtures/typed-lexer-samples/keywords.ox",
        "fixtures/typed-lexer-samples/static_state.ox",
        "fixtures/typed-lexer-samples/static_common.ox",
        "fixtures/typed-lexer-samples/resolver_names.ox",
        "fixtures/typed-lexer-samples/resolver_driver.ox",
        "fixtures/typed-lexer-samples/static_column.ox",
        "fixtures/typed-lexer-samples/parser_state.ox",
        "fixtures/typed-lexer-samples/parser_signature.ox",
        "fixtures/typed-lexer-samples/parser_atom.ox",
        "fixtures/typed-lexer-samples/parser_call.ox",
        "fixtures/typed-lexer-samples/parser_expression.ox",
        "fixtures/typed-lexer-samples/parser_statement.ox",
        "fixtures/typed-lexer-samples/parser_control.ox",
        "fixtures/typed-lexer-samples/parser_driver.ox",
        "fixtures/typed-lexer-samples/parser_output.ox",
    ),
    frozenset(("fixtures/typed-lexer-samples/main.ox",
               "fixtures/typed-lexer-samples/ast_consumer_probe.ox")): (
        "fixtures/typed-lexer-samples/buffers.ox",
        "fixtures/typed-lexer-samples/lexer_core.ox",
        "fixtures/typed-lexer-samples/keywords.ox",
    ),
    frozenset(("fixtures/typed-lexer-samples/admission.ox",
               "fixtures/typed-lexer-samples/ast_consumer_probe.ox")): (
        "fixtures/typed-lexer-samples/buffers.ox",
    ),
    frozenset(("fixtures/typed-lexer-samples/parser_admission.ox",
               "fixtures/typed-lexer-samples/ast_consumer_probe.ox")): (
        "fixtures/typed-lexer-samples/buffers.ox",
        "fixtures/typed-lexer-samples/lexer_core.ox",
        "fixtures/typed-lexer-samples/keywords.ox",
    ),
    frozenset(("fixtures/typed-lexer-samples/parser_main.ox",
               "fixtures/typed-lexer-samples/ast_consumer_probe.ox")): (
        "fixtures/typed-lexer-samples/buffers.ox",
        "fixtures/typed-lexer-samples/lexer_core.ox",
        "fixtures/typed-lexer-samples/keywords.ox",
        "fixtures/typed-lexer-samples/parser_state.ox",
    ),
    frozenset(("fixtures/typed-lexer-samples/static_main.ox",
               "fixtures/typed-lexer-samples/ast_consumer_probe.ox")): (
        "fixtures/typed-lexer-samples/buffers.ox",
        "fixtures/typed-lexer-samples/lexer_core.ox",
        "fixtures/typed-lexer-samples/keywords.ox",
        "fixtures/typed-lexer-samples/static_state.ox",
        "fixtures/typed-lexer-samples/static_common.ox",
        "fixtures/typed-lexer-samples/static_column.ox",
        "fixtures/typed-lexer-samples/parser_state.ox",
    ),
    frozenset(("fixtures/typed-lexer-samples/resolver_main.ox",
               "fixtures/typed-lexer-samples/ast_consumer_probe.ox")): (
        "fixtures/typed-lexer-samples/buffers.ox",
        "fixtures/typed-lexer-samples/lexer_core.ox",
        "fixtures/typed-lexer-samples/keywords.ox",
        "fixtures/typed-lexer-samples/static_state.ox",
        "fixtures/typed-lexer-samples/static_common.ox",
        "fixtures/typed-lexer-samples/resolver_names.ox",
        "fixtures/typed-lexer-samples/resolver_driver.ox",
        "fixtures/typed-lexer-samples/static_column.ox",
        "fixtures/typed-lexer-samples/parser_state.ox",
    ),
    frozenset(("fixtures/typed-lexer-samples/typed_main.ox",
               "fixtures/typed-lexer-samples/ast_consumer_probe.ox")): (
        "fixtures/typed-lexer-samples/buffers.ox",
        "fixtures/typed-lexer-samples/lexer_core.ox",
        "fixtures/typed-lexer-samples/keywords.ox",
        "fixtures/typed-lexer-samples/static_state.ox",
        "fixtures/typed-lexer-samples/static_common.ox",
        "fixtures/typed-lexer-samples/resolver_names.ox",
        "fixtures/typed-lexer-samples/resolver_driver.ox",
        "fixtures/typed-lexer-samples/static_column.ox",
        "fixtures/typed-lexer-samples/typed_diagnostic.ox",
        "fixtures/typed-lexer-samples/typed_expression.ox",
        "fixtures/typed-lexer-samples/typed_statement.ox",
        "fixtures/typed-lexer-samples/typed_driver.ox",
        "fixtures/typed-lexer-samples/typed_output.ox",
        "fixtures/typed-lexer-samples/parser_state.ox",
    ),
    frozenset(("fixtures/typed-lexer-samples/main.ox",
               "fixtures/typed-lexer-samples/ast_static_main.ox")): (
        "fixtures/typed-lexer-samples/buffers.ox",
        "fixtures/typed-lexer-samples/lexer_core.ox",
        "fixtures/typed-lexer-samples/keywords.ox",
    ),
    frozenset(("fixtures/typed-lexer-samples/admission.ox",
               "fixtures/typed-lexer-samples/ast_static_main.ox")): (
        "fixtures/typed-lexer-samples/buffers.ox",
    ),
    frozenset(("fixtures/typed-lexer-samples/parser_admission.ox",
               "fixtures/typed-lexer-samples/ast_static_main.ox")): (
        "fixtures/typed-lexer-samples/buffers.ox",
        "fixtures/typed-lexer-samples/lexer_core.ox",
        "fixtures/typed-lexer-samples/keywords.ox",
    ),
    frozenset(("fixtures/typed-lexer-samples/parser_main.ox",
               "fixtures/typed-lexer-samples/ast_static_main.ox")): (
        "fixtures/typed-lexer-samples/buffers.ox",
        "fixtures/typed-lexer-samples/lexer_core.ox",
        "fixtures/typed-lexer-samples/keywords.ox",
        "fixtures/typed-lexer-samples/parser_state.ox",
    ),
    frozenset(("fixtures/typed-lexer-samples/static_main.ox",
               "fixtures/typed-lexer-samples/ast_static_main.ox")): (
        "fixtures/typed-lexer-samples/buffers.ox",
        "fixtures/typed-lexer-samples/lexer_core.ox",
        "fixtures/typed-lexer-samples/keywords.ox",
        "fixtures/typed-lexer-samples/static_state.ox",
        "fixtures/typed-lexer-samples/static_common.ox",
        "fixtures/typed-lexer-samples/static_column.ox",
        "fixtures/typed-lexer-samples/parser_state.ox",
    ),
    frozenset(("fixtures/typed-lexer-samples/resolver_main.ox",
               "fixtures/typed-lexer-samples/ast_static_main.ox")): (
        "fixtures/typed-lexer-samples/buffers.ox",
        "fixtures/typed-lexer-samples/lexer_core.ox",
        "fixtures/typed-lexer-samples/keywords.ox",
        "fixtures/typed-lexer-samples/static_state.ox",
        "fixtures/typed-lexer-samples/static_common.ox",
        "fixtures/typed-lexer-samples/resolver_names.ox",
        "fixtures/typed-lexer-samples/resolver_driver.ox",
        "fixtures/typed-lexer-samples/static_column.ox",
        "fixtures/typed-lexer-samples/parser_state.ox",
    ),
    frozenset(("fixtures/typed-lexer-samples/typed_main.ox",
               "fixtures/typed-lexer-samples/ast_static_main.ox")): (
        "fixtures/typed-lexer-samples/buffers.ox",
        "fixtures/typed-lexer-samples/lexer_core.ox",
        "fixtures/typed-lexer-samples/keywords.ox",
        "fixtures/typed-lexer-samples/static_state.ox",
        "fixtures/typed-lexer-samples/static_common.ox",
        "fixtures/typed-lexer-samples/resolver_names.ox",
        "fixtures/typed-lexer-samples/resolver_driver.ox",
        "fixtures/typed-lexer-samples/static_column.ox",
        "fixtures/typed-lexer-samples/typed_diagnostic.ox",
        "fixtures/typed-lexer-samples/typed_expression.ox",
        "fixtures/typed-lexer-samples/typed_statement.ox",
        "fixtures/typed-lexer-samples/typed_driver.ox",
        "fixtures/typed-lexer-samples/typed_output.ox",
        "fixtures/typed-lexer-samples/parser_state.ox",
    ),
    frozenset(("fixtures/typed-lexer-samples/ast_consumer_probe.ox",
               "fixtures/typed-lexer-samples/ast_static_main.ox")): (
        "fixtures/typed-lexer-samples/buffers.ox",
        "fixtures/typed-lexer-samples/lexer_core.ox",
        "fixtures/typed-lexer-samples/keywords.ox",
        "fixtures/typed-lexer-samples/static_state.ox",
        "fixtures/typed-lexer-samples/static_common.ox",
        "fixtures/typed-lexer-samples/resolver_names.ox",
        "fixtures/typed-lexer-samples/resolver_driver.ox",
        "fixtures/typed-lexer-samples/static_column.ox",
        "fixtures/typed-lexer-samples/typed_diagnostic.ox",
        "fixtures/typed-lexer-samples/typed_expression.ox",
        "fixtures/typed-lexer-samples/typed_statement.ox",
        "fixtures/typed-lexer-samples/typed_driver.ox",
        "fixtures/typed-lexer-samples/typed_output.ox",
        "fixtures/typed-lexer-samples/parser_state.ox",
        "fixtures/typed-lexer-samples/ast_output.ox",
        "fixtures/typed-lexer-samples/ast_input.ox",
        "fixtures/typed-lexer-samples/ast_validate.ox",
        "fixtures/typed-lexer-samples/ast_expression.ox",
        "fixtures/typed-lexer-samples/ast_statement.ox",
        "fixtures/typed-lexer-samples/ast_block.ox",
    ),
}
# These nine language sources are overlays, not standalone projects or frozen
# source-only data. Check their two roots only after materializing the pinned
# closure with its 22 existing typed modules; never hide neighboring sources.
TYPED_OVERLAY_MANIFEST = "fixtures/typed-frontend-v2/sources.json"
TYPED_OVERLAY_MANIFEST_SHA256 = "08629aee51a25e05fd7bf4b121ff8a7d882683687425f4e5469f8b508618d608"
TYPED_OVERLAY_FILES = (
    "fixtures/typed-frontend-v2/ast_input.ox",
    "fixtures/typed-frontend-v2/ast_output.ox",
    "fixtures/typed-frontend-v2/ast_static_main.ox",
    "fixtures/typed-frontend-v2/lexer_core.ox",
    "fixtures/typed-frontend-v2/parser_main.ox",
    "fixtures/typed-frontend-v2/parser_output.ox",
    "fixtures/typed-frontend-v2/source_buffer.ox",
    "fixtures/typed-frontend-v2/typed_diagnostic.ox",
    "fixtures/typed-frontend-v2/typed_output.ox",
)
TYPED_OVERLAY_ROOTS = ("parser_main", "ast_static_main")
READMES = ("README.md", "README_ZH.md", "README_JP.md")
IMAGES = (
    "docs/assets/quickstart.svg",
    "docs/assets/architecture.svg",
    "docs/assets/interop.svg",
    "docs/assets/web-discord.svg",
)


def run(command: list[str], *, cwd: Path = ROOT, input_text: str | None = None) -> None:
    result = subprocess.run(command, cwd=cwd, text=True, capture_output=True, input=input_text)
    if result.returncode:
        detail = (result.stdout + result.stderr).strip()
        raise RuntimeError(f"command failed ({' '.join(command)}):\n{detail}")


def readme_shape(text: str) -> tuple[list[int], int, int]:
    heading_levels = [len(match.group(1)) for match in re.finditer(r"^(#{1,6})\s+", text, re.MULTILINE)]
    return heading_levels, text.count("```") // 2, text.count("<img ")


def verify_readmes() -> None:
    documents = [(ROOT / name).read_text(encoding="utf-8") for name in READMES]
    expected_shape = readme_shape(documents[0])
    for name, document in zip(READMES, documents, strict=True):
        if readme_shape(document) != expected_shape:
            raise RuntimeError(f"{name} does not have the same section/code/image structure as README.md")
        for image in IMAGES:
            if image not in document:
                raise RuntimeError(f"{name} does not reference {image}")
        for sibling in READMES:
            if sibling not in document:
                raise RuntimeError(f"{name} does not link to {sibling}")


def verify_versions() -> None:
    cargo = tomllib.loads((ROOT / "Cargo.toml").read_text(encoding="utf-8"))
    manifest = tomllib.loads((ROOT / "oxid.toml").read_text(encoding="utf-8"))
    if cargo["package"]["version"] != manifest["project"]["version"]:
        raise RuntimeError("Cargo.toml and oxid.toml versions differ")


def verify_assets() -> None:
    for relative in IMAGES:
        ET.parse(ROOT / relative)


def verify_local_markdown_links() -> None:
    pattern = re.compile(r"!?(?:\[[^\]]*\])\(([^)]+)\)")
    for document in ROOT.rglob("*.md"):
        if ".git" in document.parts or "target" in document.parts:
            continue
        text = document.read_text(encoding="utf-8")
        for raw_target in pattern.findall(text):
            target = raw_target.strip().split(maxsplit=1)[0].strip("<>")
            if not target or target.startswith(("#", "http://", "https://", "mailto:")):
                continue
            path_text = target.split("#", 1)[0]
            if path_text and not (document.parent / path_text).resolve().exists():
                relative_document = document.relative_to(ROOT)
                raise RuntimeError(f"broken local Markdown link in {relative_document}: {target}")


def runnable_sources(root: Path = ROOT) -> list[Path]:
    runnable = []
    for group in RUNNABLE_GROUPS:
        runnable.extend(sorted((root / group).glob("*.ox")))
    runnable.extend(root / relative for relative in RUNNABLE_PACKAGE_FILES)
    return runnable


def typed_overlay_sources(root: Path) -> dict[str, tuple[Path, bytes]]:
    """Admit the exact v2 language closure before any compiler invocation."""
    def read_regular(relative: str) -> bytes:
        path = root
        for part in relative.split("/"):
            path /= part
            if path.is_symlink():
                raise RuntimeError(f"symlink in typed overlay input: {path}")
        if not path.is_file():
            raise RuntimeError(f"missing or non-file typed overlay input: {path}")
        return path.read_bytes()

    try:
        raw = read_regular(TYPED_OVERLAY_MANIFEST)
        if hashlib.sha256(raw).hexdigest() != TYPED_OVERLAY_MANIFEST_SHA256:
            raise RuntimeError("typed overlay manifest digest mismatch")
        manifest = json.loads(raw)
        if (not isinstance(manifest, dict) or set(manifest) != {"schema_version", "sources"}
                or type(manifest["schema_version"]) is not int or manifest["schema_version"] != 2
                or not isinstance(manifest["sources"], dict)):
            raise RuntimeError("malformed typed overlay manifest")
        sources = {}
        overlays = set()
        for name, record in manifest["sources"].items():
            if (not re.fullmatch(r"[a-z_]+", name) or not isinstance(record, dict)
                    or set(record) != {"path", "sha256"}
                    or record["path"] not in (f"fixtures/typed-lexer-samples/{name}.ox",
                                              f"fixtures/typed-frontend-v2/{name}.ox")):
                raise RuntimeError("invalid typed overlay source registration")
            relative = record["path"]
            body = read_regular(relative)
            if hashlib.sha256(body).hexdigest() != record["sha256"]:
                raise RuntimeError(f"typed overlay source identity mismatch: {relative}")
            sources[name] = (root / relative, body)
            if relative.startswith("fixtures/typed-frontend-v2/"):
                overlays.add(relative)
        if overlays != set(TYPED_OVERLAY_FILES) or len(overlays) != len(TYPED_OVERLAY_FILES):
            raise RuntimeError("typed overlay inventory must match the nine explicit language sources")
        # Derive reachability from the admitted source bytes, as the native v2
        # builder does. Unused records and unresolved imports are both errors.
        pending, reached = list(TYPED_OVERLAY_ROOTS), set()
        while pending:
            name = pending.pop()
            if name in reached:
                continue
            if name not in sources:
                raise RuntimeError(f"typed overlay closure missing module: {name}")
            reached.add(name)
            pending.extend(re.findall(r"\bmod\s+(\w+)\s*;", sources[name][1].decode("utf-8")))
        if reached != set(sources):
            raise RuntimeError("typed overlay manifest has unused sources")
        return sources
    except (OSError, ValueError) as error:
        raise RuntimeError(f"unreadable typed overlay input: {error}") from error


def check_typed_overlays(executable: Path, sources: dict[str, tuple[Path, bytes]], output: Path) -> None:
    """Check both real projects against the admitted, byte-identical closure."""
    output.mkdir()
    for name, (_, body) in sources.items():
        (output / (name + ".ox")).write_bytes(body)
    for name in TYPED_OVERLAY_ROOTS:
        run([str(executable), "check", str(output / (name + ".ox")), "--edition=typed-preview"])


def wide_overlay_sources(root: Path):
    import build_wide_span_parser as wide
    return wide.sources(root)


def check_wide_overlays(executable: Path, sources, output: Path) -> None:
    output.mkdir()
    for name, (_, body) in sources.items():
        (output / (name + '.ox')).write_bytes(body)
    for name in ('parser_main', 'control_main'):
        run([str(executable), 'check', str(output / (name + '.ox')), '--edition=typed-preview'])


def manifest_project_members(sources: list[Path], root: Path = ROOT, *, required: bool = False):
    """Admit exact live application members without hiding adjacent sources."""
    available, selected, entries = set(sources), set(), []
    for project, members in TYPED_MANIFEST_PROJECTS.items():
        paths = {root / name for name in members}
        manifest = root / project / "oxid.toml"
        if not required and not paths & available and not manifest.exists():
            continue
        if (not members or len(paths) != len(members) or paths & selected
                or any(".." in path.parts or not path.is_relative_to(root / project) for path in paths)):
            raise RuntimeError("invalid typed manifest project inventory")
        if not paths <= available or not manifest.is_file():
            raise RuntimeError("typed manifest application missing from discovery")
        selected.update(paths)
        entries.append(root / project)
    return selected, entries


def source_plan(sources: list[Path], root: Path = ROOT) -> tuple[list[tuple[Path, bool]], list[Path], int]:
    # Admission is mandatory even for direct callers. Only exact frozen paths
    # are data; an unlisted .ox in the same directories remains a legacy check.
    fixture_data = fixture_data_sources(root)
    available = set(sources)
    typed_entries = [root / relative for relative in TYPED_SOURCE_FILES]
    typed_check_only = [root / relative for relative in TYPED_CHECK_ONLY_FILES]
    typed_members = set(typed_entries)
    if len(typed_check_only) != len(set(typed_check_only)) or typed_members & set(typed_check_only):
        raise RuntimeError("overlapping typed source inventories")
    typed_members.update(typed_check_only)
    standalone_members = set(typed_members)
    project_members = {}
    if (len(TYPED_CHECK_ONLY_PROJECTS) != len(set(TYPED_CHECK_ONLY_PROJECTS))
            or not set(TYPED_CHECK_ONLY_PROJECTS) <= TYPED_PROJECTS.keys()):
        raise RuntimeError("invalid explicit check-only typed project inventory")
    for entries, shared in TYPED_PROJECT_SHARED_MEMBERS.items():
        if (len(entries) != 2 or not entries <= TYPED_PROJECTS.keys()
                or not shared or len(shared) != len(set(shared)) or entries & set(shared)):
            raise RuntimeError("invalid explicit typed project sharing inventory")
    for entry, members in TYPED_PROJECTS.items():
        if entry not in members or len(members) != len(set(members)):
            raise RuntimeError("invalid explicit typed project inventory")
        paths = {root / relative for relative in members}
        if paths & standalone_members:
            raise RuntimeError("overlapping typed source inventories")
        for other_entry, other_paths in project_members.items():
            shared = TYPED_PROJECT_SHARED_MEMBERS.get(frozenset((entry, other_entry)), ())
            if (paths & other_paths) != {root / relative for relative in shared}:
                raise RuntimeError("overlapping typed source inventories")
        if entry in TYPED_CHECK_ONLY_PROJECTS:
            typed_check_only.append(root / entry)
        else:
            typed_entries.append(root / entry)
        typed_members.update(paths)
        project_members[entry] = paths
    if not typed_members <= available:
        raise RuntimeError("typed source fixture missing from discovery")
    if not fixture_data <= available:
        raise RuntimeError("source-only fixture data missing from discovery")
    if fixture_data & (typed_members | set(runnable_sources(root))):
        raise RuntimeError("source-only fixture data overlaps a typed or runnable inventory")
    # Overlay checks are a separate category: their checked paths exist only
    # in the materialized closure. main() requires that category even if the
    # entire overlay directory is missing; subset-only callers remain useful
    # for the independently tested historical project inventories.
    overlay_members = {root / relative for relative in TYPED_OVERLAY_FILES}
    if overlay_members & available or (root / TYPED_OVERLAY_MANIFEST).exists():
        overlay_closure = {path for path, _ in typed_overlay_sources(root).values()}
        if not overlay_closure <= available:
            raise RuntimeError("typed overlay source missing from discovery")
        if (overlay_members & (typed_members | fixture_data | set(runnable_sources(root)))
                or (overlay_closure - overlay_members) - typed_members):
            raise RuntimeError("typed overlay inventory overlaps or escapes existing typed projects")
    else:
        overlay_members = set()
    # A separate experimental overlay is checked only after complete admission.
    # No directory exclusion: only the eleven explicitly selected source paths.
    import build_wide_span_parser as wide
    wide_members = {root / name for name in wide.OVERLAY_FILES}
    if (root / wide.OVERLAY_PATH).exists() or wide_members & available:
        wide_closure = {path for path, _ in wide_overlay_sources(root).values()}
        if not wide_closure <= available:
            raise RuntimeError('wide parser overlay missing from discovery')
        if wide_members & (typed_members | fixture_data | overlay_members):
            raise RuntimeError('wide parser overlay overlaps another source category')
    else:
        wide_members = set()
    manifest_members, manifest_entries = manifest_project_members(sources, root)
    if manifest_members & (typed_members | fixture_data | overlay_members | wide_members):
        raise RuntimeError("typed manifest application overlaps another source category")
    typed_members.update(manifest_members)
    if (len(TYPED_CHECK_ONLY_MANIFEST_PROJECTS) != len(set(TYPED_CHECK_ONLY_MANIFEST_PROJECTS))
            or not set(TYPED_CHECK_ONLY_MANIFEST_PROJECTS) <= TYPED_MANIFEST_PROJECTS.keys()):
        raise RuntimeError("invalid check-only typed manifest project inventory")
    if (len(TYPED_TESTED_MANIFEST_PROJECTS) != len(set(TYPED_TESTED_MANIFEST_PROJECTS))
            or not set(TYPED_TESTED_MANIFEST_PROJECTS) <= TYPED_MANIFEST_PROJECTS.keys()
            or set(TYPED_TESTED_MANIFEST_PROJECTS) & set(TYPED_CHECK_ONLY_MANIFEST_PROJECTS)):
        raise RuntimeError("invalid tested typed manifest project inventory")
    for entry in manifest_entries:
        if entry.relative_to(root).as_posix() in TYPED_CHECK_ONLY_MANIFEST_PROJECTS:
            typed_check_only.append(entry)
        else:
            typed_entries.append(entry)
    legacy = [(source, False) for source in sources
              if source not in typed_members | fixture_data | overlay_members | wide_members]
    return legacy + [(source, True) for source in typed_entries + typed_check_only], typed_entries, len(typed_members)


def verify_test_fixture_registration(root: Path = ROOT) -> None:
    """Exclude exact frozen data and explicitly checked typed projects from legacy tests."""
    fixture_data = fixture_data_sources(root)
    try:
        manifest = tomllib.loads((root / "oxid.toml").read_text(encoding="utf-8"))
    except (OSError, ValueError) as error:
        raise RuntimeError(f"unreadable test fixture registration: {error}") from error
    configured = manifest.get("test-fixtures", {})
    # Legacy test discovery only visits tests/ and examples/. DATA elsewhere
    # remains authenticated by source_plan, without an invalid test exclusion.
    expected = {path.relative_to(root).as_posix() for path in fixture_data
                if path.relative_to(root).parts[0] in ("tests", "examples")}
    # Typed projects below the legacy test search roots run only through their
    # explicit typed root. Never exclude neighboring files or whole directories.
    expected.update(member for members in TYPED_PROJECTS.values() for member in members
                    if Path(member).parts[0] in ("tests", "examples"))
    expected.update(member for members in TYPED_MANIFEST_PROJECTS.values() for member in members
                    if Path(member).parts[0] in ("tests", "examples"))
    if (not isinstance(configured, dict) or set(configured) != expected
            or any(value is not True for value in configured.values())):
        raise RuntimeError("test fixture registration must exactly match frozen data and explicit typed test projects")


def main() -> int:
    executable = Path(sys.argv[1] if len(sys.argv) > 1 else ROOT / "target/release/oxid").resolve()
    if not executable.is_file():
        raise RuntimeError(f"Oxid executable not found: {executable}")

    verify_feature_status(ROOT)
    verify_versions()
    verify_readmes()
    verify_assets()
    verify_local_markdown_links()

    sources = sorted(path for path in ROOT.rglob("*.ox") if ".oxid" not in path.parts and "target" not in path.parts)
    checks, typed_entries, typed_member_count = source_plan(sources, ROOT)
    verify_test_fixture_registration(ROOT)
    overlay_sources = typed_overlay_sources(ROOT)
    wide_sources = wide_overlay_sources(ROOT)
    _, manifest_entries = manifest_project_members(sources, ROOT, required=True)
    import build_wide_span_parser as wide
    wide_count = len(wide.OVERLAY_FILES)
    overlay_member_count = len(TYPED_OVERLAY_FILES)
    language_source_count = sum(not typed for _, typed in checks) + typed_member_count + overlay_member_count + wide_count
    print(
        f"fixture-data validation passed: {len(sources) - language_source_count} source-only files "
        "(frozen manifest/body identities only; no compiler checks, executions or feature claim)"
    )
    # Admit all source-only fixture identities before invoking the executable,
    # including the independently registered formatter golden check.
    verify_typed_formatter(executable)
    for source, typed in checks:
        if source in manifest_entries:
            run([str(executable), "check"], cwd=source)
            continue
        command = [str(executable), "check", str(source)]
        if typed:
            command.append("--edition=typed-preview")
        run(command)

    runnable = runnable_sources(ROOT)

    with tempfile.TemporaryDirectory(prefix="oxid-verify-") as temp_dir:
        temp = Path(temp_dir)
        check_typed_overlays(executable, overlay_sources, temp / "typed-frontend-v2")
        check_wide_overlays(executable, wide_sources, temp / "typed-parser-wide-span")
        for source in runnable:
            run([str(executable), "run", str(source)], cwd=temp)
        for source in typed_entries:
            if source in manifest_entries:
                run([str(executable), "run"], cwd=source, input_text="")
                if source.relative_to(ROOT).as_posix() in TYPED_TESTED_MANIFEST_PROJECTS:
                    run([str(executable), "test"], cwd=source, input_text="")
            else:
                run([str(executable), "run", str(source), "--edition=typed-preview"], cwd=temp)

    run([str(executable), "test"])
    run([str(executable), "build"])
    run([str(executable), "doctor"])
    print(
        f"repository verification passed: {language_source_count} language sources, "
        f"{len(checks) + len(TYPED_OVERLAY_ROOTS) + 2} checks, "
        f"{len(runnable) + len(typed_entries)} runnable programs "
        f"({language_source_count - typed_member_count - overlay_member_count - wide_count} legacy sources, "
        f"{len(runnable)} legacy runnable programs, {typed_member_count} typed source members / "
        f"{len(typed_entries)} typed entry runs; {overlay_member_count} v2 overlay source members / "
        f"{len(TYPED_OVERLAY_ROOTS)} materialized typed checks in a {len(overlay_sources)}-module closure; "
        f"{wide_count} wide parser overlay members / 2 materialized typed checks; "
        f"{len(manifest_entries)} manifest projects checked; "
        f"{len(manifest_entries) - len(TYPED_CHECK_ONLY_MANIFEST_PROJECTS)} run; "
        f"{len(TYPED_TESTED_MANIFEST_PROJECTS)} tested)"
    )
    return 0


if __name__ == "__main__":
    try:
        raise SystemExit(main())
    except (RuntimeError, ValueError) as error:
        print(f"verification error: {error}", file=sys.stderr)
        raise SystemExit(1)
