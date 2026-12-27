"""Frozen source data admission is separate from compiler checks and runs."""
import contextlib
import hashlib
import io
import json
import re
import shutil
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

import build_hir_producers_v2
import verify_fixture_data
import verify_repo
import verify_typed_vector_fixture_data

PYTHON_LIBRARY_ENTRY = 'apps/python-pricing/src/pricing.ox'

GENERIC_OWNED_VECTOR_PROJECTS = {
    "packages/owned_vec": ("packages/owned_vec/src/lib.ox",),
    "examples/owned-vector-results": ("examples/owned-vector-results/src/main.ox",),
}
GENERIC_OWNED_VECTOR_MEMBERS = {
    member for members in GENERIC_OWNED_VECTOR_PROJECTS.values() for member in members
}

ENUM_PROJECTS = {
    "apps/frame-filter": (
        "apps/frame-filter/src/main.ox", "apps/frame-filter/tests/codec.ox",
        "apps/frame-filter/packages/codec/src/lib.ox", "apps/frame-filter/packages/output/src/lib.ox",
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
}
ENUM_LIBRARY = "examples/projects/owned_enum_payload_acceptance/library"
ENUM_MEMBERS = {member for members in ENUM_PROJECTS.values() for member in members}
BUFFER_PROJECTS = {
    "apps/byte-reverse": (
        "apps/byte-reverse/app/src/main.ox",
        "apps/byte-reverse/binary/src/lib.ox",
        "apps/byte-reverse/reverse/src/lib.ox",
    ),
}
BUFFER_MEMBERS = {member for members in BUFFER_PROJECTS.values() for member in members}
TEXT_PROJECTS = {
    "packages/utf8_text": ("packages/utf8_text/src/lib.ox",),
    "apps/utf8-normalize": (
        "apps/utf8-normalize/app/src/main.ox",
        "apps/utf8-normalize/contracts/src/main.ox",
    ),
}
TEXT_MEMBERS = {member for members in TEXT_PROJECTS.values() for member in members}
UNICODE_PROJECTS = {"examples/typed-unicode-range": ("examples/typed-unicode-range/src/main.ox",)}
UNICODE_MEMBERS = {member for members in UNICODE_PROJECTS.values() for member in members}
VECTOR_PROJECTS = {
    "packages/float_vector": ("packages/float_vector/src/lib.ox",),
    "examples/typed-float-vector": (
        "examples/typed-float-vector/src/main.ox", "examples/typed-float-vector/tests/vector.ox",
    ),
}
VECTOR_MEMBERS = {member for members in VECTOR_PROJECTS.values() for member in members}
GROWABLE_VECTOR_PROJECTS = {
    "examples/typed-vectors": (
        "examples/typed-vectors/src/main.ox", "examples/typed-vectors/tests/vectors.ox",
    ),
}
GROWABLE_VECTOR_MEMBERS = {member for members in GROWABLE_VECTOR_PROJECTS.values() for member in members}
COPY_PROJECTS = {
    "examples/copy-records": (
        "examples/copy-records/src/main.ox", "examples/copy-records/tests/copies.ox",
    ),
}
COPY_MEMBERS = {member for members in COPY_PROJECTS.values() for member in members}
RECORD_VECTOR_PROJECTS = {
    "examples/copy-record-vectors": (
        "examples/copy-record-vectors/src/main.ox",
        "examples/copy-record-vectors/tests/records.ox",
    ),
}
RECORD_VECTOR_MEMBERS = {member for members in RECORD_VECTOR_PROJECTS.values() for member in members}
OWNED_RECORD_VECTOR_PROJECTS = {
    "examples/owned-record-vectors": (
        "examples/owned-record-vectors/src/main.ox",
        "examples/owned-record-vectors/tests/messages.ox",
    ),
}
OWNED_RECORD_VECTOR_MEMBERS = {member for members in OWNED_RECORD_VECTOR_PROJECTS.values() for member in members}
OWNED_RECORD_VECTOR_DATA = Path("scripts/owned_record_vector_acceptance")
OWNED_RECORD_VECTOR_DATA_SOURCES = tuple((OWNED_RECORD_VECTOR_DATA / (name + ".ox")).as_posix()
                                       for name in (
    "aliases", "bytebuf", "conflicting_borrows", "copy_operation", "double_move",
    "empty_new", "enum16", "failed_reserve", "fault_pop", "fault_push_file", "files",
    "generic_record", "index_read", "nested_vector", "package_main", "package_model",
    "unused_pop", "unused_push", "unused_template", "zero_key",
))
OWNED_TEXT_PROJECTS = {
    "examples/typed-owned-text": (
        "examples/typed-owned-text/src/main.ox",
        "examples/typed-owned-text/tests/text.ox",
    ),
}
OWNED_TEXT_MEMBERS = {member for members in OWNED_TEXT_PROJECTS.values() for member in members}
OWNED_TEXT_DATA_SOURCES = tuple("examples/typed-owned-text/tests/reject/" + name + ".ox" for name in
                                ("moved-text", "private-bytes", "returned-borrow", "self-append"))
COPY_DATA = Path("tests/fixtures/copy_records")
COPY_DATA_SOURCES = ("tests/fixtures/copy_records/all_scalars.ox",
                     "tests/fixtures/copy_records/linked_fields.ox",
                     "tests/fixtures/copy_records/wide_unicode.ox")
VECTOR_DATA = Path("tests/fixtures/typed_vectors")
VECTOR_DATA_SOURCES = tuple((VECTOR_DATA / group / (name + ".ox")).as_posix()
                           for group, names in (
    ("accept", ("bool", "i8", "i16", "i32", "i64", "i128", "u8", "u16", "u32", "u64",
                "u128", "isize", "usize", "char", "f32", "f64", "unit")),
    ("reject", ("moved_owner", "wrong_element", "owned_element", "unused_unconstrained_generic",
                "bare_vector_type", "wrong_type_arity", "missing_new_type", "vector_is_not_byte_buffer",
                "overlapping_call_loans", "vector_not_copy")),
    ("scenarios", ("projected-vector", "dynamic-range", "array-ranges")),
) for name in names)
MATRIX_PROJECTS = {
    "packages/matrix": ("packages/matrix/src/lib.ox",),
    "examples/typed-matrix": ("examples/typed-matrix/src/main.ox", "examples/typed-matrix/tests/contracts.ox"),
}
MATRIX_MEMBERS = {member for members in MATRIX_PROJECTS.values() for member in members}

CPU_PROJECTS = {
    "apps/cpu-training": tuple("apps/cpu-training/" + name for name in (
        "checkpoint/src/lib.ox", "checkpoint/src/pipeline.ox", "checkpoint/src/training.ox",
        "checkpoint/storage/src/lib.ox",
        "tensor/src/codec.ox", "tensor/src/data.ox", "tensor/src/data/checkpoint.ox",
        "tensor/src/data/sampler_checkpoint.ox", "tensor/src/data/session.ox", "tensor/src/graph.ox",
        "tensor/src/lib.ox", "tensor/src/model.ox", "tensor/src/model/checkpoint.ox",
        "tensor/src/model/session.ox", "tensor/src/optimizer.ox", "tensor/src/optimizer/checkpoint.ox",
        "tensor/src/view.ox",
        "trainer/src/main.ox", "trainer/src/options.ox", "trainer/src/report.ox", "trainer/src/training.ox",
        "trainer/tests/optimizers.ox", "trainer/tests/tensor.ox",
    )),
    "apps/minibatch-training": tuple("apps/minibatch-training/" + name for name in (
        "src/main.ox", "src/options.ox", "src/report.ox", "src/training.ox", "tests/data.ox",
    )),
    "apps/streaming-training": tuple("apps/streaming-training/" + name for name in (
        "src/main.ox", "src/checkpoint.ox", "src/options.ox", "src/report.ox", "src/training.ox", "tests/reader.ox", "tests/seek.ox", "reader/src/lib.ox",
    )),
    "apps/sequence-training": tuple("apps/sequence-training/" + name for name in (
        "src/main.ox", "src/checkpoint.ox", "src/network.ox",
    )),
}

FILE_WORKER = "apps/file-worker"
FILE_WORKER_MEMBERS = tuple(f"{FILE_WORKER}/src/{name}.ox"
                            for name in ("main", "jobs", "report", "records_test"))
COUNTER_SERVICE = "apps/counter-service"
COUNTER_SERVICE_MEMBERS = tuple(f"{COUNTER_SERVICE}/src/{name}.ox"
                                for name in ("main", "http", "storage", "db", "requests_test"))
RETRY = "apps/retry"
RETRY_MEMBERS = tuple(f"{RETRY}/src/{name}.ox" for name in ("main", "options", "output", "options_test"))
SERVICE_PROJECTS = {FILE_WORKER: FILE_WORKER_MEMBERS, COUNTER_SERVICE: COUNTER_SERVICE_MEMBERS,
                    RETRY: RETRY_MEMBERS,
                    "apps/parcel-rates": ("apps/parcel-rates/src/lib.ox", "apps/parcel-rates/src/tariff_test.ox")}
SERVICE_MEMBER_COUNT = sum(map(len, SERVICE_PROJECTS.values()))


CPU_MEMBERS = {member for members in CPU_PROJECTS.values() for member in members}

WIDE_FILES = tuple("fixtures/typed-parser-wide-span/" + name + ".ox" for name in (
    "parser_main", "parser_state", "parser_signature", "parser_atom", "parser_call",
    "parser_expression", "parser_statement", "parser_control", "parser_driver", "parser_output",
    "control_main"))
WIDE_ROOTS = ("parser_main", "control_main")

STREAMING_ROOT = "fixtures/typed-streaming-lexer/main.ox"
STREAMING_FILES = tuple("fixtures/typed-streaming-lexer/" + name + ".ox"
                        for name in ("main", "data", "frame", "keywords", "scanner"))


DATA = Path("tests/fixtures/fixed_array_source_unit3")
U8_DATA = Path("tests/qualification/bounded_u8_current")
BYTE_DATA = Path("tests/qualification/byte_storage_current")
BYTE_PILOT = "fixtures/typed-byte-storage/main.ox"
U8_MANIFEST = U8_DATA / "source-data-manifest.json"
U8_SOURCES = tuple((U8_DATA / "oracle" / name).as_posix() for name in (
    *(f"pairs-{route}-{batch:02}.ox" for route in ("owned", "scalar") for batch in range(32)),
    "roundtrip-owned.ox", "roundtrip-scalar.ox"))


def copy_u8_data(root):
    destination = root / U8_DATA
    destination.mkdir(parents=True, exist_ok=True)
    shutil.copy2(verify_repo.ROOT / U8_MANIFEST, root / U8_MANIFEST)
    shutil.copytree(verify_repo.ROOT / U8_DATA / "oracle", destination / "oracle")


def copy_owned_record_vector_data(root):
    for name in OWNED_RECORD_VECTOR_DATA_SOURCES:
        destination = root / name
        destination.parent.mkdir(parents=True, exist_ok=True)
        shutil.copy2(verify_repo.ROOT / name, destination)

SAMPLE_MEMBERS = (
    "fixtures/typed-array-samples/main.ox",
    "fixtures/typed-array-samples/stats.ox",
    "fixtures/typed-array-samples/samples.ox",
)
SLICE_SAMPLE_MEMBERS = (
    "fixtures/typed-slice-samples/main.ox",
    "fixtures/typed-slice-samples/buffers.ox",
    "fixtures/typed-slice-samples/stats.ox",
)
EXPRESSION_SAMPLE_MEMBERS = (
    "fixtures/typed-expression-samples/main.ox",
    "fixtures/typed-expression-samples/arena.ox",
    "fixtures/typed-expression-samples/scanner.ox",
    "fixtures/typed-expression-samples/parser.ox",
    "fixtures/typed-expression-samples/evaluator.ox",
)
STDIN_ENTRY = "fixtures/typed-expression-samples/stdin.ox"
STACK_MAIN_ENTRY = "fixtures/typed-expression-samples/stack_main.ox"
STACK_STDIN_ENTRY = "fixtures/typed-expression-samples/stack_stdin.ox"
ARTIFACT_MAIN_ENTRY = "fixtures/typed-expression-samples/artifact_main.ox"
ARTIFACT_LOAD_ENTRY = "fixtures/typed-expression-samples/artifact_load.ox"
ARTIFACT_ADDED_FILES = (
    ARTIFACT_MAIN_ENTRY,
    "fixtures/typed-expression-samples/artifact_writer.ox",
    ARTIFACT_LOAD_ENTRY,
    "fixtures/typed-expression-samples/artifact_reader.ox",
)
STACK_ADDED_FILES = (
    STACK_MAIN_ENTRY,
    "fixtures/typed-expression-samples/stack_code.ox",
    "fixtures/typed-expression-samples/lowering.ox",
    STACK_STDIN_ENTRY,
)
STACK_SAMPLE_MEMBERS = STACK_ADDED_FILES[:-1] + EXPRESSION_SAMPLE_MEMBERS[1:]
LEXER_MAIN_ENTRY = "fixtures/typed-lexer-samples/main.ox"
LEXER_ADMISSION_ENTRY = "fixtures/typed-lexer-samples/admission.ox"
LEXER_ADDED_FILES = (
    LEXER_MAIN_ENTRY,
    "fixtures/typed-lexer-samples/tape.ox",
    "fixtures/typed-lexer-samples/transcript.ox",
    "fixtures/typed-lexer-samples/lexer.ox",
    "fixtures/typed-lexer-samples/keywords.ox",
    LEXER_ADMISSION_ENTRY,
)
LEXER_CORE_ADDED_FILES = (
    "fixtures/typed-lexer-samples/lexer_core.ox",
    "fixtures/typed-lexer-samples/buffers.ox",
)
PARSER_ADMISSION_ENTRY = "fixtures/typed-lexer-samples/parser_admission.ox"
PARSER_ADMISSION_ADDED_FILES = (
    PARSER_ADMISSION_ENTRY,
    "fixtures/typed-lexer-samples/parser_banks.ox",
    "fixtures/typed-lexer-samples/parser_probe_output.ox",
)
PARSER_MAIN_ENTRY = "fixtures/typed-lexer-samples/parser_main.ox"
PARSER_ADDED_FILES = (
    PARSER_MAIN_ENTRY,
    "fixtures/typed-lexer-samples/parser_state.ox",
    "fixtures/typed-lexer-samples/parser_signature.ox",
    "fixtures/typed-lexer-samples/parser_atom.ox",
    "fixtures/typed-lexer-samples/parser_call.ox",
    "fixtures/typed-lexer-samples/parser_expression.ox",
    "fixtures/typed-lexer-samples/parser_statement.ox",
    "fixtures/typed-lexer-samples/parser_control.ox",
    "fixtures/typed-lexer-samples/parser_driver.ox",
    "fixtures/typed-lexer-samples/parser_output.ox",
)
STATIC_ROOTS = tuple("fixtures/typed-lexer-samples/" + name + ".ox" for name in (
    "static_main resolver_main typed_main ast_consumer_probe ast_static_main").split())
STATIC_ADDED_FILES = tuple("fixtures/typed-lexer-samples/" + name + ".ox" for name in (
    "ast_block ast_consumer_probe ast_expression ast_input ast_output ast_statement "
    "ast_static_main ast_validate resolver_driver resolver_main resolver_names resolver_output "
    "static_column static_common static_main static_output static_probe static_state "
    "typed_diagnostic typed_driver typed_expression typed_main typed_output typed_statement").split())
V2_OVERLAY_FILES = tuple("fixtures/typed-frontend-v2/" + name + ".ox" for name in (
    "ast_input ast_output ast_static_main lexer_core parser_main parser_output "
    "source_buffer typed_diagnostic typed_output").split())
V2_ROOTS = ("parser_main", "ast_static_main")
SAMPLE_PROJECTS = (
    ("tests/fixtures/bounded_enum_scanner/main.ox",
     "tests/fixtures/bounded_enum_scanner/scanner.ox"),
    ("fixtures/typed-record-composition-samples/main.ox",
     "fixtures/typed-record-composition-samples/model.ox",
     "fixtures/typed-record-composition-samples/ops.ox"),SAMPLE_MEMBERS, SLICE_SAMPLE_MEMBERS,
    EXPRESSION_SAMPLE_MEMBERS)
ALL_SAMPLE_MEMBERS = tuple(name for members in SAMPLE_PROJECTS for name in members)


def discover(root):
    return sorted(p for p in root.rglob("*.ox") if ".oxid" not in p.parts and "target" not in p.parts)


def fingerprint(values):
    return hashlib.sha256(json.dumps(values, separators=(",", ":")).encode()).hexdigest()


def copy_predecessor_report(text):
    """Project the independently checked Copy delta out of the printed totals."""
    data = list(re.finditer(r"^fixture-data validation passed: (?P<data>\d+) source-only files", text, re.M))
    report = list(re.finditer(
        r"^repository verification passed: (?P<language>\d+) language sources, "
        r"(?P<checks>\d+) checks, (?P<runs>\d+) runnable programs "
        r"\(\d+ legacy sources, \d+ legacy runnable programs, "
        r"(?P<members>\d+) typed source members / (?P<entries>\d+) typed entry runs; "
        r"\d+ v2 overlay source members / \d+ materialized typed checks in a \d+-module closure; "
        r"\d+ wide parser overlay members / 2 materialized typed checks; "
        r"(?P<projects>\d+) manifest projects checked; (?P<project_runs>\d+) run; "
        r"(?P<project_tests>\d+) tested\)", text, re.M))
    if len(data) != 1 or len(report) != 1:
        raise AssertionError("expected one complete repository summary and DATA summary")
    adjustments = [(data[0], {"data": len(COPY_DATA_SOURCES)}),
                   (report[0], {"language": len(COPY_MEMBERS), "checks": len(COPY_PROJECTS),
                                "runs": len(COPY_PROJECTS), "members": len(COPY_MEMBERS),
                                "entries": len(COPY_PROJECTS), "projects": len(COPY_PROJECTS),
                                "project_runs": len(COPY_PROJECTS), "project_tests": len(COPY_PROJECTS)})]
    edits = []
    for match, deltas in adjustments:
        for name, delta in deltas.items():
            value = int(match.group(name))
            if value < delta:
                raise AssertionError("Copy successor exceeds its reported category")
            edits.append((*match.span(name), str(value - delta)))
    for start, end, value in sorted(edits, reverse=True):
        text = text[:start] + value + text[end:]
    return text


def record_vector_predecessor_report(text):
    """Remove only the independently pinned record-vector manifest project."""
    report = list(re.finditer(
        r"^repository verification passed: (?P<language>\d+) language sources, "
        r"(?P<checks>\d+) checks, (?P<runs>\d+) runnable programs "
        r"\(\d+ legacy sources, \d+ legacy runnable programs, "
        r"(?P<members>\d+) typed source members / (?P<entries>\d+) typed entry runs; "
        r"\d+ v2 overlay source members / \d+ materialized typed checks in a \d+-module closure; "
        r"\d+ wide parser overlay members / 2 materialized typed checks; "
        r"(?P<projects>\d+) manifest projects checked; (?P<project_runs>\d+) run; "
        r"(?P<project_tests>\d+) tested\)", text, re.M))
    if len(report) != 1:
        raise AssertionError("expected one complete repository summary")
    deltas = {"language": len(RECORD_VECTOR_MEMBERS), "checks": len(RECORD_VECTOR_PROJECTS),
              "runs": len(RECORD_VECTOR_PROJECTS), "members": len(RECORD_VECTOR_MEMBERS),
              "entries": len(RECORD_VECTOR_PROJECTS), "projects": len(RECORD_VECTOR_PROJECTS),
              "project_runs": len(RECORD_VECTOR_PROJECTS), "project_tests": len(RECORD_VECTOR_PROJECTS)}
    edits = []
    for name, delta in deltas.items():
        value = int(report[0].group(name))
        if value < delta:
            raise AssertionError("record-vector successor exceeds its reported category")
        edits.append((*report[0].span(name), str(value - delta)))
    for start, end, value in sorted(edits, reverse=True):
        text = text[:start] + value + text[end:]
    return text


def owned_record_vector_predecessor_report(text):
    """Project only the two-member owned-vector example from the printed totals."""
    report = list(re.finditer(
        r"^repository verification passed: (?P<language>\d+) language sources, "
        r"(?P<checks>\d+) checks, (?P<runs>\d+) runnable programs "
        r"\(\d+ legacy sources, \d+ legacy runnable programs, "
        r"(?P<members>\d+) typed source members / (?P<entries>\d+) typed entry runs; "
        r"\d+ v2 overlay source members / \d+ materialized typed checks in a \d+-module closure; "
        r"\d+ wide parser overlay members / 2 materialized typed checks; "
        r"(?P<projects>\d+) manifest projects checked; (?P<project_runs>\d+) run; "
        r"(?P<project_tests>\d+) tested\)", text, re.M))
    if len(report) != 1:
        raise AssertionError("expected one complete repository summary")
    deltas = {"language": len(OWNED_RECORD_VECTOR_MEMBERS), "checks": len(OWNED_RECORD_VECTOR_PROJECTS),
              "runs": len(OWNED_RECORD_VECTOR_PROJECTS), "members": len(OWNED_RECORD_VECTOR_MEMBERS),
              "entries": len(OWNED_RECORD_VECTOR_PROJECTS), "projects": len(OWNED_RECORD_VECTOR_PROJECTS),
              "project_runs": len(OWNED_RECORD_VECTOR_PROJECTS), "project_tests": len(OWNED_RECORD_VECTOR_PROJECTS)}
    edits = []
    for name, delta in deltas.items():
        value = int(report[0].group(name))
        if value < delta:
            raise AssertionError("owned-record-vector successor exceeds its reported category")
        edits.append((*report[0].span(name), str(value - delta)))
    for start, end, value in sorted(edits, reverse=True):
        text = text[:start] + value + text[end:]
    return text


def generic_owned_vector_predecessor_report(text):
    """Remove the two checked Generic projects and the single application run."""
    report = list(re.finditer(
        r"^repository verification passed: (?P<language>\d+) language sources, "
        r"(?P<checks>\d+) checks, (?P<runs>\d+) runnable programs "
        r"\(\d+ legacy sources, \d+ legacy runnable programs, "
        r"(?P<members>\d+) typed source members / (?P<entries>\d+) typed entry runs; "
        r"\d+ v2 overlay source members / \d+ materialized typed checks in a \d+-module closure; "
        r"\d+ wide parser overlay members / 2 materialized typed checks; "
        r"(?P<projects>\d+) manifest projects checked; (?P<project_runs>\d+) run; "
        r"(?P<project_tests>\d+) tested\)", text, re.M))
    if len(report) != 1:
        raise AssertionError("expected one complete repository summary")
    deltas = {"language": 2, "checks": 2, "runs": 1, "members": 2,
              "entries": 1, "projects": 2, "project_runs": 1, "project_tests": 0}
    edits = []
    for name, delta in deltas.items():
        value = int(report[0].group(name))
        if value < delta:
            raise AssertionError("generic-owned-vector successor exceeds its reported category")
        edits.append((*report[0].span(name), str(value - delta)))
    for start, end, value in sorted(edits, reverse=True):
        text = text[:start] + value + text[end:]
    return text


def owned_record_vector_data_predecessor_report(text):
    """Remove only the twenty DATA sources; language and execution totals stay exact."""
    reports = list(re.finditer(r"^fixture-data validation passed: (?P<data>\d+) source-only files", text, re.M))
    if len(reports) != 1:
        raise AssertionError("expected one complete DATA summary")
    report = reports[0]
    count = int(report.group("data"))
    if count < len(OWNED_RECORD_VECTOR_DATA_SOURCES):
        raise AssertionError("owned-record-vector DATA successor exceeds its reported category")
    start, end = report.span("data")
    return text[:start] + str(count - len(OWNED_RECORD_VECTOR_DATA_SOURCES)) + text[end:]


FILE_IO_PROJECT = "packages/file_io"
FILE_IO_MEMBER = "packages/file_io/src/lib.ox"
CORE_TYPE_PROJECTS = {
    "packages/core_types": (
        "packages/core_types/src/lib.ox",
        "packages/core_types/src/option.ox",
        "packages/core_types/src/result.ox",
    ),
    "examples/typed-option-result": (
        "examples/typed-option-result/src/main.ox",
        "examples/typed-option-result/tests/outcomes.ox",
    ),
}
LIBRARY_PROJECTS = {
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
        "examples/typed-int-map/src/main.ox", "examples/typed-int-map/tests/map.ox",
    ),
    "packages/json": ("packages/json/src/lib.ox",),
    "examples/typed-json": (
        "examples/typed-json/src/main.ox", "examples/typed-json/tests/validation.ox",
    ),
    "packages/logging": ("packages/logging/src/lib.ox",),
    "examples/typed-logging": (
        "examples/typed-logging/src/main.ox", "examples/typed-logging/tests/records.ox",
    ),
    "packages/random": ("packages/random/src/lib.ox",),
    "examples/typed-random": (
        "examples/typed-random/src/main.ox", "examples/typed-random/tests/stream.ox",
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


def compiler_and_library_predecessor_report(text):
    """Project the verified compiler, service and library additions."""
    data = list(re.finditer(r"^fixture-data validation passed: (?P<data>\d+) source-only files", text, re.M))
    report = list(re.finditer(
        r"^repository verification passed: (?P<language>\d+) language sources, "
        r"(?P<checks>\d+) checks, (?P<runs>\d+) runnable programs "
        r"\(\d+ legacy sources, \d+ legacy runnable programs, "
        r"(?P<members>\d+) typed source members / (?P<entries>\d+) typed entry runs; "
        r"\d+ v2 overlay source members / \d+ materialized typed checks in a \d+-module closure; "
        r"\d+ wide parser overlay members / 2 materialized typed checks; "
        r"(?P<projects>\d+) manifest projects checked; (?P<project_runs>\d+) run; "
        r"(?P<project_tests>\d+) tested\)", text, re.M))
    if len(data) != 1 or len(report) != 1:
        raise AssertionError("expected one complete repository summary and DATA summary")
    changes = ((data[0], {"data": 11}),
               (report[0], {"language": 32 + SERVICE_MEMBER_COUNT, "checks": 18 + len(SERVICE_PROJECTS),
                            "members": 32 + SERVICE_MEMBER_COUNT, "projects": 18 + len(SERVICE_PROJECTS),
                            "runs": 8, "entries": 8, "project_runs": 8, "project_tests": 8}))
    edits = []
    for match, deltas in changes:
        for name, delta in deltas.items():
            value = int(match.group(name))
            if value < delta:
                raise AssertionError("project additions exceed their reported category")
            edits.append((*match.span(name), str(value - delta)))
    for start, end, value in sorted(edits, reverse=True):
        text = text[:start] + value + text[end:]
    return text


class PublishedRegistrationTests(unittest.TestCase):
    def test_full_published_inputs_and_exact_predecessor_inventory(self):
        root = verify_repo.ROOT
        data_sources = verify_fixture_data.fixture_data_sources(root)
        u8_sources = {root / name for name in U8_SOURCES}
        self.assertEqual(len(u8_sources), 66)
        self.assertTrue(u8_sources <= data_sources)
        self.assertEqual(len(data_sources - u8_sources), 122)
        self.assertEqual(len(data_sources), 188)
        self.assertEqual(verify_fixture_data.SOURCE_DATA_MANIFESTS[-1][0], U8_MANIFEST.as_posix())
        registered = set()
        for (relative, _), body_count, source_count in zip(
                verify_fixture_data.SOURCE_DATA_MANIFESTS[:-1], (120, 10, 23, 20), (101, 6, 10, 5), strict=True):
            manifest = json.loads((root / relative).read_bytes())
            self.assertEqual(len(manifest["files"]), body_count)
            self.assertEqual(sum(name.endswith(".ox") for name in manifest["files"]), source_count)
            registered.add(root / relative)
            registered.update((root / relative).parent / name for name in manifest["files"])
        # Replay documentation shares this directory but is not source data.
        # Pin the registered closure; unlisted .ox files still reach source_plan.
        self.assertEqual(len(registered), 177)
        u8_manifest = json.loads((root / U8_MANIFEST).read_bytes())
        self.assertEqual(len(u8_manifest["files"]), 67)
        self.assertEqual({root / U8_DATA / name for name in u8_manifest["files"] if name.endswith(".ox")}, u8_sources)
        u8_registered = {root / U8_MANIFEST} | {root / U8_DATA / name for name in u8_manifest["files"]}
        self.assertFalse(registered & u8_registered)
        self.assertEqual(len(registered | u8_registered), 245)
        self.assertTrue(all(path.is_file() for path in registered | u8_registered))
        sources = discover(root)
        checks, typed_entries, typed_members = verify_repo.source_plan(sources, root)
        compiler_data = verify_repo.native_compiler_fixture_data_sources(root)
        compiler_members = {root / name for name in verify_repo.TYPED_MANIFEST_PROJECTS["compiler/native"]}
        self.assertEqual((len(compiler_data), len(compiler_members)), (11, 9))
        self.assertIn(root / "compiler/native/src/vector_schema.ox", compiler_members)
        self.assertIn(root / "compiler/native/src/decimal.ox", compiler_members)
        self.assertFalse(compiler_data & compiler_members)
        self.assertTrue(compiler_data | compiler_members <= set(sources))
        self.assertEqual([row for row in checks if row[0] == root / "compiler/native"],
                         [(root / "compiler/native", True)])
        self.assertNotIn(root / "compiler/native", typed_entries)
        self.assertFalse(any(path in compiler_data | compiler_members for path, _ in checks))
        for project, members in SERVICE_PROJECTS.items():
            service_root = root / project
            service_members = {root / name for name in members}
            self.assertEqual(verify_repo.TYPED_MANIFEST_PROJECTS[project], members)
            self.assertEqual(verify_repo.TYPED_CHECK_ONLY_MANIFEST_PROJECTS.count(project), 1)
            self.assertTrue(service_members <= set(sources))
            self.assertEqual([row for row in checks if row[0] == service_root], [(service_root, True)])
            self.assertNotIn(service_root, typed_entries)
            self.assertFalse(any(path in service_members for path, _ in checks))
            self.assertFalse(service_members & verify_repo.fixture_data_sources(root))
            sources = [path for path in sources if path not in service_members]
            checks = [row for row in checks if row[0] != service_root]
            typed_members -= len(service_members)
        file_io_root = root / FILE_IO_PROJECT
        file_io_member = root / FILE_IO_MEMBER
        self.assertEqual(verify_repo.TYPED_MANIFEST_PROJECTS[FILE_IO_PROJECT], (FILE_IO_MEMBER,))
        self.assertEqual(verify_repo.TYPED_CHECK_ONLY_MANIFEST_PROJECTS.count(FILE_IO_PROJECT), 1)
        self.assertIn(file_io_member, sources)
        self.assertEqual([row for row in checks if row[0] == file_io_root], [(file_io_root, True)])
        self.assertNotIn(file_io_root, typed_entries)
        self.assertFalse(any(path == file_io_member for path, _ in checks))
        core_roots = {root / name for name in CORE_TYPE_PROJECTS}
        core_members = {root / name for members in CORE_TYPE_PROJECTS.values() for name in members}
        core_example = root / "examples/typed-option-result"
        self.assertEqual({name: verify_repo.TYPED_MANIFEST_PROJECTS[name] for name in CORE_TYPE_PROJECTS},
                         CORE_TYPE_PROJECTS)
        self.assertTrue(core_members <= set(sources))
        self.assertEqual([row for row in checks if row[0] in core_roots],
                         [(path, True) for path in sorted(core_roots)])
        self.assertEqual([path for path in typed_entries if path in core_roots], [core_example])
        self.assertFalse(any(path in core_members for path, _ in checks))
        self.assertFalse(core_members & verify_repo.fixture_data_sources(root))
        library_roots = {root / name for name in LIBRARY_PROJECTS}
        library_members = {root / name for members in LIBRARY_PROJECTS.values() for name in members}
        library_examples = [root / "examples/typed-arena", root / "examples/typed-box", root / "examples/typed-int-map", root / "examples/typed-json",
                            root / "examples/typed-logging", root / "examples/typed-random",
                            root / "examples/typed-text-map",
                            root / "examples/typed-utf8-stream"]
        self.assertEqual({name: verify_repo.TYPED_MANIFEST_PROJECTS[name] for name in LIBRARY_PROJECTS},
                         LIBRARY_PROJECTS)
        self.assertTrue(library_members <= set(sources))
        self.assertEqual([row for row in checks if row[0] in library_roots],
                         [(path, True) for path in sorted(library_roots)])
        self.assertEqual([path for path in typed_entries if path in library_roots], library_examples)
        self.assertFalse(any(path in library_members for path, _ in checks))
        self.assertFalse(library_members & verify_repo.fixture_data_sources(root))
        # Retain every earlier count/fingerprint after this exact checked delta.
        sources = [path for path in sources
                   if path not in compiler_data | compiler_members | {file_io_member} | core_members | library_members]
        checks = [row for row in checks
                  if row[0] not in {root / "compiler/native", file_io_root} | core_roots | library_roots]
        typed_entries = [path for path in typed_entries if path not in {core_example, *library_examples}]
        typed_members -= len(compiler_members) + 1 + len(core_members) + len(library_members)
        byte_data = verify_repo.byte_storage_fixture_data_sources(root)
        self.assertEqual(len(byte_data), 325)
        self.assertFalse(data_sources & byte_data)
        vector_data = verify_repo.typed_vector_fixture_data_sources(root)
        self.assertEqual(vector_data, {root / name for name in VECTOR_DATA_SOURCES})
        self.assertEqual(len(vector_data), 17 + 10 + 3)
        self.assertFalse(vector_data & (data_sources | byte_data))
        copy_data = verify_repo.copy_record_fixture_data_sources(root)
        self.assertEqual(copy_data, {root / name for name in COPY_DATA_SOURCES})
        self.assertEqual(len(copy_data), 3)
        self.assertFalse(copy_data & (data_sources | byte_data | vector_data))
        owned_vector_data = verify_repo.owned_record_vector_fixture_data_sources(root)
        self.assertEqual(owned_vector_data, {root / name for name in OWNED_RECORD_VECTOR_DATA_SOURCES})
        self.assertEqual(len(owned_vector_data), 20)
        self.assertFalse(owned_vector_data & (data_sources | byte_data | vector_data | copy_data))
        owned_text_data = verify_repo.owned_text_fixture_data_sources(root)
        self.assertEqual(owned_text_data, {root / name for name in OWNED_TEXT_DATA_SOURCES})
        self.assertEqual(len(owned_text_data), 4)
        self.assertFalse(owned_text_data & (data_sources | byte_data | vector_data | copy_data | owned_vector_data))
        self.assertEqual(len(verify_repo.fixture_data_sources(root) - compiler_data), 570)
        self.assertEqual(len(verify_repo.TYPED_MANIFEST_PROJECTS.keys() - GENERIC_OWNED_VECTOR_PROJECTS.keys()
                             - CORE_TYPE_PROJECTS.keys() - LIBRARY_PROJECTS.keys()
                             - {"compiler/native", FILE_IO_PROJECT, *SERVICE_PROJECTS}), 19 + len(CPU_PROJECTS))
        self.assertEqual(len(verify_repo.TYPED_TESTED_MANIFEST_PROJECTS), 18)
        self.assertEqual(verify_repo.TYPED_TESTED_MANIFEST_PROJECTS.count("examples/typed-option-result"), 1)
        self.assertEqual(verify_repo.TYPED_TESTED_MANIFEST_PROJECTS.count("examples/typed-int-map"), 1)
        self.assertEqual(verify_repo.TYPED_CHECK_ONLY_MANIFEST_PROJECTS.count("packages/int_map"), 1)
        self.assertEqual(verify_repo.TYPED_TESTED_MANIFEST_PROJECTS.count("examples/typed-text-map"), 1)
        self.assertEqual(verify_repo.TYPED_CHECK_ONLY_MANIFEST_PROJECTS.count("packages/text_map"), 1)
        self.assertEqual(verify_repo.TYPED_TESTED_MANIFEST_PROJECTS.count("examples/typed-arena"), 1)
        self.assertEqual(verify_repo.TYPED_CHECK_ONLY_MANIFEST_PROJECTS.count("packages/arena"), 1)
        self.assertEqual(verify_repo.TYPED_TESTED_MANIFEST_PROJECTS.count("examples/typed-box"), 1)
        self.assertEqual(verify_repo.TYPED_CHECK_ONLY_MANIFEST_PROJECTS.count("packages/boxed"), 1)
        self.assertEqual(verify_repo.TYPED_TESTED_MANIFEST_PROJECTS.count("examples/typed-json"), 1)
        self.assertEqual(verify_repo.TYPED_CHECK_ONLY_MANIFEST_PROJECTS.count("packages/json"), 1)
        self.assertEqual(verify_repo.TYPED_TESTED_MANIFEST_PROJECTS.count("examples/typed-random"), 1)
        self.assertEqual(verify_repo.TYPED_CHECK_ONLY_MANIFEST_PROJECTS.count("packages/random"), 1)
        self.assertIn("examples/typed-utf8-stream", verify_repo.TYPED_TESTED_MANIFEST_PROJECTS)
        self.assertIn("packages/utf8_stream", verify_repo.TYPED_CHECK_ONLY_MANIFEST_PROJECTS)
        self.assertIn("examples/typed-logging", verify_repo.TYPED_TESTED_MANIFEST_PROJECTS)
        self.assertIn("packages/logging", verify_repo.TYPED_CHECK_ONLY_MANIFEST_PROJECTS)
        predecessor_fixture_data = verify_repo.fixture_data_sources(root) - owned_vector_data - owned_text_data - compiler_data
        self.assertEqual(predecessor_fixture_data - copy_data, data_sources | byte_data | vector_data)
        self.assertEqual(len(data_sources | byte_data), 188 + 325)
        language = [p.relative_to(root).as_posix() for p in sources if p not in data_sources | byte_data]
        check_inventory = [(p.relative_to(root).as_posix(), typed) for p, typed in checks]
        run_inventory = [(p.relative_to(root).as_posix(), False) for p in verify_repo.runnable_sources(root)]
        run_inventory += [(p.relative_to(root).as_posix(), True) for p in typed_entries]
        # Authenticate both exact Generic roots before projecting their two
        # members, two checks and one run from every frozen predecessor below.
        self.assertEqual({name: members for name, members in verify_repo.TYPED_MANIFEST_PROJECTS.items()
                          if name in GENERIC_OWNED_VECTOR_PROJECTS}, GENERIC_OWNED_VECTOR_PROJECTS)
        self.assertEqual([name for name in language if name in GENERIC_OWNED_VECTOR_MEMBERS],
                         sorted(GENERIC_OWNED_VECTOR_MEMBERS))
        self.assertEqual([row for row in check_inventory if row[0] in GENERIC_OWNED_VECTOR_PROJECTS],
                         [("examples/owned-vector-results", True), ("packages/owned_vec", True)])
        self.assertEqual([row for row in run_inventory if row[0] in GENERIC_OWNED_VECTOR_PROJECTS],
                         [("examples/owned-vector-results", True)])
        self.assertFalse(any(name in GENERIC_OWNED_VECTOR_MEMBERS for name, _ in check_inventory + run_inventory))
        self.assertFalse({root / name for name in GENERIC_OWNED_VECTOR_MEMBERS} & verify_repo.fixture_data_sources(root))
        self.assertEqual(verify_repo.TYPED_CHECK_ONLY_MANIFEST_PROJECTS.count("packages/owned_vec"), 1)
        self.assertNotIn("examples/owned-vector-results", verify_repo.TYPED_CHECK_ONLY_MANIFEST_PROJECTS)
        self.assertFalse(set(GENERIC_OWNED_VECTOR_PROJECTS) & set(verify_repo.TYPED_TESTED_MANIFEST_PROJECTS))
        language = [name for name in language if name not in GENERIC_OWNED_VECTOR_MEMBERS]
        check_inventory = [row for row in check_inventory if row[0] not in GENERIC_OWNED_VECTOR_PROJECTS]
        run_inventory = [row for row in run_inventory if row[0] not in GENERIC_OWNED_VECTOR_PROJECTS]
        typed_members -= len(GENERIC_OWNED_VECTOR_MEMBERS)
        typed_entries = [entry for entry in typed_entries
                         if entry.relative_to(root).as_posix() not in GENERIC_OWNED_VECTOR_PROJECTS]
        self.assertEqual([name for name in language if name in OWNED_TEXT_DATA_SOURCES], sorted(OWNED_TEXT_DATA_SOURCES))
        self.assertFalse(any(name in OWNED_TEXT_DATA_SOURCES for name, _ in check_inventory + run_inventory))
        self.assertEqual([name for name in language if name in OWNED_TEXT_MEMBERS], sorted(OWNED_TEXT_MEMBERS))
        self.assertFalse(any(name in OWNED_TEXT_MEMBERS for name, _ in check_inventory + run_inventory))
        self.assertEqual([row for row in check_inventory if row[0] in OWNED_TEXT_PROJECTS],
                         [("examples/typed-owned-text", True)])
        self.assertEqual([row for row in run_inventory if row[0] in OWNED_TEXT_PROJECTS],
                         [("examples/typed-owned-text", True)])
        self.assertEqual({name: members for name, members in verify_repo.TYPED_MANIFEST_PROJECTS.items()
                          if name in OWNED_TEXT_PROJECTS}, OWNED_TEXT_PROJECTS)
        self.assertEqual(verify_repo.TYPED_TESTED_MANIFEST_PROJECTS.count("examples/typed-owned-text"), 1)
        self.assertNotIn("examples/typed-owned-text", verify_repo.TYPED_CHECK_ONLY_MANIFEST_PROJECTS)
        self.assertFalse({root / name for name in OWNED_TEXT_MEMBERS} & verify_repo.fixture_data_sources(root))
        # Retain historical assertions after authenticating this exact successor.
        language = [name for name in language if name not in OWNED_TEXT_MEMBERS | set(OWNED_TEXT_DATA_SOURCES)]
        check_inventory = [record for record in check_inventory if record[0] not in OWNED_TEXT_PROJECTS]
        run_inventory = [record for record in run_inventory if record[0] not in OWNED_TEXT_PROJECTS]
        typed_members -= len(OWNED_TEXT_MEMBERS)
        typed_entries = [entry for entry in typed_entries
                         if entry.relative_to(root).as_posix() not in OWNED_TEXT_PROJECTS]
        self.assertEqual([name for name in language if name in OWNED_RECORD_VECTOR_DATA_SOURCES],
                         sorted(OWNED_RECORD_VECTOR_DATA_SOURCES))
        self.assertFalse(any(name in OWNED_RECORD_VECTOR_DATA_SOURCES
                             for name, _ in check_inventory + run_inventory))
        language = [name for name in language if name not in OWNED_RECORD_VECTOR_DATA_SOURCES]
        # Authenticate the owned-vector example before retaining every earlier
        # inventory and fingerprint. Only its two members and one root are new.
        self.assertEqual([name for name in language if name in OWNED_RECORD_VECTOR_MEMBERS],
                         sorted(OWNED_RECORD_VECTOR_MEMBERS))
        self.assertFalse(any(name in OWNED_RECORD_VECTOR_MEMBERS
                             for name, _ in check_inventory + run_inventory))
        self.assertEqual([row for row in check_inventory if row[0] in OWNED_RECORD_VECTOR_PROJECTS],
                         [("examples/owned-record-vectors", True)])
        self.assertEqual([row for row in run_inventory if row[0] in OWNED_RECORD_VECTOR_PROJECTS],
                         [("examples/owned-record-vectors", True)])
        self.assertEqual({name: members for name, members in verify_repo.TYPED_MANIFEST_PROJECTS.items()
                          if name in OWNED_RECORD_VECTOR_PROJECTS}, OWNED_RECORD_VECTOR_PROJECTS)
        self.assertFalse(OWNED_RECORD_VECTOR_MEMBERS &
                         (RECORD_VECTOR_MEMBERS | COPY_MEMBERS | GROWABLE_VECTOR_MEMBERS))
        self.assertFalse({root / name for name in OWNED_RECORD_VECTOR_MEMBERS} &
                         verify_repo.fixture_data_sources(root))
        self.assertEqual(verify_repo.TYPED_TESTED_MANIFEST_PROJECTS.count("examples/owned-record-vectors"), 1)
        self.assertNotIn("examples/owned-record-vectors", verify_repo.TYPED_CHECK_ONLY_MANIFEST_PROJECTS)
        before_owned_vector_manifest_projects = {
            name: members for name, members in verify_repo.TYPED_MANIFEST_PROJECTS.items()
            if name not in OWNED_RECORD_VECTOR_PROJECTS and name not in OWNED_TEXT_PROJECTS
            and name not in GENERIC_OWNED_VECTOR_PROJECTS and name not in CORE_TYPE_PROJECTS
            and name not in LIBRARY_PROJECTS and name not in {"compiler/native", FILE_IO_PROJECT, *SERVICE_PROJECTS}}
        language = [name for name in language if name not in OWNED_RECORD_VECTOR_MEMBERS]
        check_inventory = [row for row in check_inventory if row[0] not in OWNED_RECORD_VECTOR_PROJECTS]
        run_inventory = [row for row in run_inventory if row[0] not in OWNED_RECORD_VECTOR_PROJECTS]
        typed_members -= len(OWNED_RECORD_VECTOR_MEMBERS)
        typed_entries = [path for path in typed_entries
                         if path.relative_to(root).as_posix() not in OWNED_RECORD_VECTOR_PROJECTS]
        # Authenticate the one new library root before every frozen predecessor
        # count and fingerprint. It is source, checked once, and never run alone.
        self.assertEqual([name for name in language if name == PYTHON_LIBRARY_ENTRY], [PYTHON_LIBRARY_ENTRY])
        self.assertEqual([row for row in check_inventory if row[0] == PYTHON_LIBRARY_ENTRY],
                         [(PYTHON_LIBRARY_ENTRY, True)])
        self.assertFalse(any(name == PYTHON_LIBRARY_ENTRY for name, _ in run_inventory))
        self.assertNotIn(root / PYTHON_LIBRARY_ENTRY, verify_repo.fixture_data_sources(root))
        language = [name for name in language if name != PYTHON_LIBRARY_ENTRY]
        check_inventory = [row for row in check_inventory if row[0] != PYTHON_LIBRARY_ENTRY]
        typed_members -= 1
        # Pin the new exact project before projecting it from the historical
        # inventories. No directory, DATA class or predecessor selector changes.
        self.assertEqual([name for name in language if name in RECORD_VECTOR_MEMBERS],
                         sorted(RECORD_VECTOR_MEMBERS))
        self.assertFalse(any(name in RECORD_VECTOR_MEMBERS
                             for name, _ in check_inventory + run_inventory))
        self.assertEqual([row for row in check_inventory if row[0] in RECORD_VECTOR_PROJECTS],
                         [("examples/copy-record-vectors", True)])
        self.assertEqual([row for row in run_inventory if row[0] in RECORD_VECTOR_PROJECTS],
                         [("examples/copy-record-vectors", True)])
        self.assertEqual({name: members for name, members in verify_repo.TYPED_MANIFEST_PROJECTS.items()
                          if name in RECORD_VECTOR_PROJECTS}, RECORD_VECTOR_PROJECTS)
        self.assertFalse(RECORD_VECTOR_MEMBERS & (COPY_MEMBERS | GROWABLE_VECTOR_MEMBERS))
        predecessor_manifest_projects = {name: members for name, members in before_owned_vector_manifest_projects.items()
                                         if name not in RECORD_VECTOR_PROJECTS}
        language = [name for name in language if name not in RECORD_VECTOR_MEMBERS]
        check_inventory = [row for row in check_inventory if row[0] not in RECORD_VECTOR_PROJECTS]
        run_inventory = [row for row in run_inventory if row[0] not in RECORD_VECTOR_PROJECTS]
        typed_members -= len(RECORD_VECTOR_MEMBERS)
        typed_entries = [path for path in typed_entries
                         if path.relative_to(root).as_posix() not in RECORD_VECTOR_PROJECTS]
        # Project only the closed Copy successor before all predecessor assertions.
        self.assertEqual([name for name in language if name in COPY_DATA_SOURCES], sorted(COPY_DATA_SOURCES))
        self.assertEqual([name for name in language if name in COPY_MEMBERS], sorted(COPY_MEMBERS))
        self.assertFalse(any(name in COPY_DATA_SOURCES + tuple(COPY_MEMBERS)
                             for name, _ in check_inventory + run_inventory))
        self.assertEqual([row for row in check_inventory if row[0] in COPY_PROJECTS], [("examples/copy-records", True)])
        self.assertEqual([row for row in run_inventory if row[0] in COPY_PROJECTS], [("examples/copy-records", True)])
        self.assertEqual({name: members for name, members in verify_repo.TYPED_MANIFEST_PROJECTS.items()
                          if name in COPY_PROJECTS}, COPY_PROJECTS)
        language = [name for name in language if name not in COPY_DATA_SOURCES + tuple(COPY_MEMBERS)]
        check_inventory = [row for row in check_inventory if row[0] not in COPY_PROJECTS]
        run_inventory = [row for row in run_inventory if row[0] not in COPY_PROJECTS]
        typed_members -= len(COPY_MEMBERS)
        typed_entries = [path for path in typed_entries if path.relative_to(root).as_posix() not in COPY_PROJECTS]
        # Authenticate the new DATA separately, then project only that exact
        # registration out before every historical language/count fingerprint.
        self.assertEqual([name for name in language if name in VECTOR_DATA_SOURCES], sorted(VECTOR_DATA_SOURCES))
        self.assertFalse(any(name in VECTOR_DATA_SOURCES for name, _ in check_inventory + run_inventory))
        language = [name for name in language if name not in VECTOR_DATA_SOURCES]
        self.assertEqual([name for name in language if name in GROWABLE_VECTOR_MEMBERS], sorted(GROWABLE_VECTOR_MEMBERS))
        self.assertEqual([row for row in check_inventory if row[0] in GROWABLE_VECTOR_PROJECTS], [("examples/typed-vectors", True)])
        self.assertEqual([row for row in run_inventory if row[0] in GROWABLE_VECTOR_PROJECTS], [("examples/typed-vectors", True)])
        self.assertFalse(any(name in GROWABLE_VECTOR_MEMBERS for name, _ in check_inventory + run_inventory))
        self.assertEqual(len(GROWABLE_VECTOR_MEMBERS), 2)
        language = [name for name in language if name not in GROWABLE_VECTOR_MEMBERS]
        check_inventory = [row for row in check_inventory if row[0] not in GROWABLE_VECTOR_PROJECTS]
        run_inventory = [row for row in run_inventory if row[0] not in GROWABLE_VECTOR_PROJECTS]
        typed_members -= len(GROWABLE_VECTOR_MEMBERS)
        typed_entries = [path for path in typed_entries if path.relative_to(root).as_posix() not in GROWABLE_VECTOR_PROJECTS]
        # The real package application is checked through its manifest. Retain
        # every historical fixture count below after removing only this addition.
        application = "apps/byte-count"
        application_members = (
            application + "/src/main.ox", application + "/tests/counts.ox",
            application + "/packages/counts/src/lib.ox", application + "/packages/report/src/lib.ox",
        )
        self.assertEqual({name: members for name, members in predecessor_manifest_projects.items()
                          if name not in COPY_PROJECTS},
                         {application: application_members, **ENUM_PROJECTS, **BUFFER_PROJECTS, **TEXT_PROJECTS, **UNICODE_PROJECTS, **VECTOR_PROJECTS, **MATRIX_PROJECTS, **CPU_PROJECTS, **GROWABLE_VECTOR_PROJECTS})
        self.assertEqual(tuple(name for name in verify_repo.TYPED_CHECK_ONLY_MANIFEST_PROJECTS
                               if name not in GENERIC_OWNED_VECTOR_PROJECTS and name not in CORE_TYPE_PROJECTS
                               and name not in LIBRARY_PROJECTS and name not in {"compiler/native", FILE_IO_PROJECT, *SERVICE_PROJECTS}),
                         (ENUM_LIBRARY, "apps/byte-reverse", "packages/utf8_text", "apps/utf8-normalize", "examples/typed-unicode-range", "packages/float_vector", "packages/matrix", "apps/cpu-training", "apps/minibatch-training", "apps/streaming-training", "apps/sequence-training"))
        self.assertEqual(len(CPU_MEMBERS), 39)
        self.assertEqual(sorted(name for name in language if name in CPU_MEMBERS), sorted(CPU_MEMBERS))
        self.assertEqual([row for row in check_inventory if row[0] in CPU_PROJECTS], [("apps/cpu-training", True), ("apps/minibatch-training", True), ("apps/streaming-training", True), ("apps/sequence-training", True)])
        self.assertFalse(any(name in CPU_MEMBERS for name, _ in check_inventory + run_inventory))
        self.assertFalse(any(name in CPU_PROJECTS for name, _ in run_inventory))
        language = [name for name in language if name not in CPU_MEMBERS]
        check_inventory = [row for row in check_inventory if row[0] not in CPU_PROJECTS]
        typed_members -= len(CPU_MEMBERS)
        self.assertEqual([name for name in language if name in MATRIX_MEMBERS], sorted(MATRIX_MEMBERS))
        self.assertEqual({row for row in check_inventory if row[0] in MATRIX_PROJECTS}, {(name, True) for name in MATRIX_PROJECTS})
        self.assertEqual({row for row in run_inventory if row[0] in MATRIX_PROJECTS}, {("examples/typed-matrix", True)})
        self.assertFalse(any(name in MATRIX_MEMBERS for name, _ in check_inventory + run_inventory))
        language = [name for name in language if name not in MATRIX_MEMBERS]
        check_inventory = [row for row in check_inventory if row[0] not in MATRIX_PROJECTS]
        run_inventory = [row for row in run_inventory if row[0] not in MATRIX_PROJECTS]
        typed_members -= len(MATRIX_MEMBERS)
        typed_entries = [path for path in typed_entries if path.relative_to(root).as_posix() not in MATRIX_PROJECTS]
        self.assertEqual([name for name in language if name in VECTOR_MEMBERS], sorted(VECTOR_MEMBERS))
        self.assertEqual({row for row in check_inventory if row[0] in VECTOR_PROJECTS},
                         {(name, True) for name in VECTOR_PROJECTS})
        self.assertEqual({row for row in run_inventory if row[0] in VECTOR_PROJECTS},
                         {("examples/typed-float-vector", True)})
        self.assertFalse(any(name in VECTOR_MEMBERS for name, _ in check_inventory + run_inventory))
        language = [name for name in language if name not in VECTOR_MEMBERS]
        check_inventory = [row for row in check_inventory if row[0] not in VECTOR_PROJECTS]
        run_inventory = [row for row in run_inventory if row[0] not in VECTOR_PROJECTS]
        typed_members -= len(VECTOR_MEMBERS)
        typed_entries = [path for path in typed_entries if path.relative_to(root).as_posix() not in VECTOR_PROJECTS]
        self.assertEqual([name for name in language if name in UNICODE_MEMBERS], sorted(UNICODE_MEMBERS))
        self.assertEqual({row for row in check_inventory if row[0] in UNICODE_PROJECTS},
                         {(name, True) for name in UNICODE_PROJECTS})
        self.assertFalse(any(name in UNICODE_MEMBERS | UNICODE_PROJECTS.keys() for name, _ in run_inventory))
        language = [name for name in language if name not in UNICODE_MEMBERS]
        check_inventory = [row for row in check_inventory if row[0] not in UNICODE_PROJECTS]
        typed_members -= len(UNICODE_MEMBERS)
        self.assertEqual(len(TEXT_MEMBERS), 3)
        self.assertEqual([name for name in language if name in TEXT_MEMBERS], sorted(TEXT_MEMBERS))
        self.assertEqual({row for row in check_inventory if row[0] in TEXT_PROJECTS},
                         {(name, True) for name in TEXT_PROJECTS})
        self.assertFalse(any(name in TEXT_MEMBERS | TEXT_PROJECTS.keys() for name, _ in run_inventory))
        language = [name for name in language if name not in TEXT_MEMBERS]
        check_inventory = [row for row in check_inventory if row[0] not in TEXT_PROJECTS]
        typed_members -= len(TEXT_MEMBERS)
        self.assertEqual(len(BUFFER_MEMBERS), 3)
        self.assertEqual([name for name in language if name in BUFFER_MEMBERS], sorted(BUFFER_MEMBERS))
        self.assertEqual([row for row in check_inventory if row[0] in BUFFER_PROJECTS],
                         [("apps/byte-reverse", True)])
        self.assertFalse(any(name in BUFFER_MEMBERS | BUFFER_PROJECTS.keys()
                             for name, _ in run_inventory))
        language = [name for name in language if name not in BUFFER_MEMBERS]
        check_inventory = [row for row in check_inventory if row[0] not in BUFFER_PROJECTS]
        typed_members -= len(BUFFER_MEMBERS)
        self.assertEqual(len(ENUM_MEMBERS), 11)
        self.assertEqual([name for name in language if name in ENUM_MEMBERS], sorted(ENUM_MEMBERS))
        self.assertEqual({row for row in check_inventory if row[0] in ENUM_PROJECTS},
                         {(name, True) for name in ENUM_PROJECTS})
        self.assertEqual({row for row in run_inventory if row[0] in ENUM_PROJECTS},
                         {(name, True) for name in ENUM_PROJECTS if name != ENUM_LIBRARY})
        self.assertFalse(any(name in ENUM_MEMBERS for name, _ in check_inventory + run_inventory))
        # Remove only the eleven new members and their independently asserted
        # manifest commands before retaining every predecessor fingerprint.
        language = [name for name in language if name not in ENUM_MEMBERS]
        check_inventory = [row for row in check_inventory if row[0] not in ENUM_PROJECTS]
        run_inventory = [row for row in run_inventory if row[0] not in ENUM_PROJECTS]
        typed_members -= len(ENUM_MEMBERS)
        typed_entries = [path for path in typed_entries if path.relative_to(root).as_posix() not in ENUM_PROJECTS]
        self.assertEqual([name for name in language if name in application_members], sorted(application_members))
        self.assertEqual([row for row in check_inventory if row[0] == application], [(application, True)])
        self.assertEqual([row for row in run_inventory if row[0] == application], [(application, True)])
        self.assertFalse(any(name in application_members for name, _ in check_inventory + run_inventory))
        language = [name for name in language if name not in application_members]
        check_inventory = [row for row in check_inventory if row[0] != application]
        run_inventory = [row for row in run_inventory if row[0] != application]
        typed_members -= len(application_members)
        typed_entries = [path for path in typed_entries if path != root / application]
        # Explicit RFC0031 runnable successor; preserve every predecessor equation.
        self.assertEqual([name for name in language if name == BYTE_PILOT], [BYTE_PILOT])
        self.assertEqual([row for row in check_inventory if row[0] == BYTE_PILOT], [(BYTE_PILOT, True)])
        self.assertEqual([row for row in run_inventory if row[0] == BYTE_PILOT], [(BYTE_PILOT, True)])
        self.assertFalse(any(path.relative_to(root).as_posix() in language for path in byte_data))
        language = [name for name in language if name != BYTE_PILOT]
        check_inventory = [row for row in check_inventory if row[0] != BYTE_PILOT]
        run_inventory = [row for row in run_inventory if row[0] != BYTE_PILOT]
        typed_members -= 1
        typed_entries = [path for path in typed_entries if path != root / BYTE_PILOT]
        # The wide parser contributes exactly eleven visible language members.
        # They enter only the separately materialized typed route, never legacy.
        import build_wide_span_parser as wide
        self.assertEqual(wide.OVERLAY_FILES, WIDE_FILES)
        self.assertEqual(len(WIDE_FILES), 11)
        self.assertEqual([name for name in language if name in WIDE_FILES], sorted(WIDE_FILES))
        self.assertFalse(any(name in WIDE_FILES for name, _ in check_inventory + run_inventory))
        wide_sources = verify_repo.wide_overlay_sources(root)
        self.assertTrue({root / name for name in WIDE_FILES} <= {path for path, _ in wide_sources.values()})
        self.assertEqual((len(language), len(check_inventory), len(run_inventory), typed_members, len(typed_entries)),
                         (209 + 11, 143, 75, 79, 8))
        language = [name for name in language if name not in WIDE_FILES]
        # The genuine streaming lexer is five new language files and one
        # check-only root. Subtract only this exact successor before replaying
        # every historical inventory and fingerprint below.
        self.assertEqual(verify_repo.TYPED_CHECK_ONLY_PROJECTS[0], STREAMING_ROOT)
        self.assertEqual(verify_repo.TYPED_PROJECTS[STREAMING_ROOT], STREAMING_FILES)
        self.assertEqual([name for name in language if name in STREAMING_FILES], sorted(STREAMING_FILES))
        self.assertEqual([row for row in check_inventory if row[0] in STREAMING_FILES], [(STREAMING_ROOT, True)])
        self.assertFalse(any(row[0] in STREAMING_FILES for row in run_inventory))
        self.assertEqual((len(language), len(check_inventory), len(run_inventory), typed_members, len(typed_entries)),
                         (209, 143, 75, 79, 8))
        language = [name for name in language if name not in STREAMING_FILES]
        check_inventory = [row for row in check_inventory if row[0] not in STREAMING_FILES]
        typed_members -= len(STREAMING_FILES)
        # Exactly nine new language members belong to the materialized v2
        # category. Every old language/check/run identity remains unchanged.
        self.assertEqual(verify_repo.TYPED_OVERLAY_FILES, V2_OVERLAY_FILES)
        self.assertEqual(verify_repo.TYPED_OVERLAY_ROOTS, V2_ROOTS)
        self.assertEqual([name for name in language if name in V2_OVERLAY_FILES], list(V2_OVERLAY_FILES))
        self.assertFalse(any(name in V2_OVERLAY_FILES for name, _ in check_inventory + run_inventory))
        self.assertTrue(all(root / name not in data_sources for name in V2_OVERLAY_FILES))
        self.assertEqual((len(language), len(check_inventory), len(run_inventory), typed_members, len(typed_entries)),
                         (204, 142, 75, 74, 8))
        self.assertEqual(len(check_inventory) + len(V2_ROOTS), 144)
        language = [name for name in language if name not in V2_OVERLAY_FILES]
        self.assertEqual(verify_repo.TYPED_CHECK_ONLY_PROJECTS[1:-5],
                         (ARTIFACT_MAIN_ENTRY, ARTIFACT_LOAD_ENTRY, LEXER_MAIN_ENTRY,
                          LEXER_ADMISSION_ENTRY, PARSER_ADMISSION_ENTRY, PARSER_MAIN_ENTRY))
        self.assertEqual(verify_repo.TYPED_CHECK_ONLY_PROJECTS[-5:], STATIC_ROOTS)
        self.assertEqual([name for name in language if name in STATIC_ADDED_FILES], sorted(STATIC_ADDED_FILES))
        self.assertEqual([row for row in check_inventory if row[0] in STATIC_ADDED_FILES],
                         [(root, True) for root in STATIC_ROOTS])
        self.assertFalse(any(row[0] in STATIC_ADDED_FILES for row in run_inventory))
        self.assertTrue(all(root / name not in data_sources for name in STATIC_ADDED_FILES))
        self.assertEqual((len(language), len(check_inventory), len(run_inventory), typed_members, len(typed_entries)),
                         (195, 142, 75, 74, 8))
        # Remove only the exact 24 static additions and five check-only roots.
        # The complete parser predecessor and every older fingerprint survive.
        language = [name for name in language if name not in STATIC_ADDED_FILES]
        check_inventory = [row for row in check_inventory if row[0] not in STATIC_ADDED_FILES]
        typed_members -= len(STATIC_ADDED_FILES)
        self.assertEqual((len(language), len(check_inventory), len(run_inventory), typed_members, len(typed_entries)),
                         (171, 137, 75, 50, 8))
        self.assertEqual(fingerprint(language), "46eaccd1162463c996d4dbe2bc1ccff2fdbdb4d143980eb22de7d1222f34e8c9")
        self.assertEqual(fingerprint(check_inventory), "3e09782ec358fcf00b56b31676adc6c8ec63c2a22842649610f2001418df3a36")
        self.assertEqual(fingerprint(run_inventory), "4d05786c555a004ab645edb9daf8c8f811201cfdb60c9ed3e516d11aaec181f4")
        self.assertEqual([name for name in language if name in PARSER_ADDED_FILES], sorted(PARSER_ADDED_FILES))
        self.assertEqual([row for row in check_inventory if row[0] in PARSER_ADDED_FILES],
                         [(PARSER_MAIN_ENTRY, True)])
        self.assertFalse(any(row[0] in PARSER_ADDED_FILES for row in run_inventory))
        self.assertTrue(all(root / name not in data_sources for name in PARSER_ADDED_FILES))
        self.assertEqual((len(language), len(check_inventory), len(run_inventory), typed_members, len(typed_entries)),
                         (161 + len(PARSER_ADDED_FILES), 136 + 1, 75, 40 + len(PARSER_ADDED_FILES), 8))
        # The real parser adds ten files and one check-only root. Capture its
        # exact predecessor independently, preserving the synthetic carrier,
        # every old language/check/run identity, and all frozen fixture data.
        language = [name for name in language if name not in PARSER_ADDED_FILES]
        check_inventory = [row for row in check_inventory if row[0] not in PARSER_ADDED_FILES]
        typed_members -= len(PARSER_ADDED_FILES)
        self.assertEqual((len(language), len(check_inventory), len(run_inventory), typed_members, len(typed_entries)),
                         (161, 136, 75, 40, 8))
        self.assertEqual(fingerprint(language), "cc2c9cf7e672dab9f5adb7f936b9a77c494af7e6e526848fd0a2af4d7c58f4c7")
        self.assertEqual(fingerprint(check_inventory), "36348af0b0d0985d7fc9a706b2dd278c362147b882ff4c87d59544cb213d0f57")
        self.assertEqual(fingerprint(run_inventory), "4d05786c555a004ab645edb9daf8c8f811201cfdb60c9ed3e516d11aaec181f4")
        added_names = LEXER_CORE_ADDED_FILES + PARSER_ADMISSION_ADDED_FILES
        self.assertEqual([name for name in language if name in added_names], sorted(added_names))
        self.assertEqual([row for row in check_inventory if row[0] in added_names],
                         [(PARSER_ADMISSION_ENTRY, True)])
        self.assertFalse(any(row[0] in added_names for row in run_inventory))
        self.assertTrue(all(root / name not in data_sources for name in added_names))
        # Preserve the original lexer roster by subtracting only the two
        # extracted modules and three synthetic carrier files. No parser claim.
        language = [name for name in language if name not in added_names]
        check_inventory = [row for row in check_inventory if row[0] not in added_names]
        typed_members -= len(added_names)
        self.assertEqual((len(language), len(check_inventory), len(run_inventory), typed_members, len(typed_entries)),
                         (156, 135, 75, 35, 8))
        self.assertEqual([name for name in language if name in LEXER_ADDED_FILES], sorted(LEXER_ADDED_FILES))
        self.assertEqual([row for row in check_inventory if row[0] in LEXER_ADDED_FILES],
                         [(LEXER_MAIN_ENTRY, True), (LEXER_ADMISSION_ENTRY, True)])
        self.assertFalse(any(row[0] in LEXER_ADDED_FILES for row in run_inventory))
        self.assertTrue(all(root / name not in data_sources for name in LEXER_ADDED_FILES))
        # Both input-requiring lexer roots use process mode only in their
        # dedicated verifier. Subtract the six exact members and two checks.
        language = [name for name in language if name not in LEXER_ADDED_FILES]
        check_inventory = [row for row in check_inventory if row[0] not in LEXER_ADDED_FILES]
        typed_members -= len(LEXER_ADDED_FILES)
        self.assertEqual([name for name in language if name in ARTIFACT_ADDED_FILES], sorted(ARTIFACT_ADDED_FILES))
        self.assertEqual([row for row in check_inventory if row[0] in ARTIFACT_ADDED_FILES],
                         [(ARTIFACT_MAIN_ENTRY, True), (ARTIFACT_LOAD_ENTRY, True)])
        self.assertFalse(any(row[0] in ARTIFACT_ADDED_FILES for row in run_inventory))
        self.assertTrue(all(root / name not in data_sources for name in ARTIFACT_ADDED_FILES))
        # Subtract exactly the four artifact files and their two input-requiring
        # root checks. No runnable entry or historical source identity changes.
        language = [name for name in language if name not in ARTIFACT_ADDED_FILES]
        check_inventory = [row for row in check_inventory if row[0] not in ARTIFACT_ADDED_FILES]
        typed_members -= len(ARTIFACT_ADDED_FILES)
        self.assertEqual(verify_repo.TYPED_CHECK_ONLY_FILES,
                         (STDIN_ENTRY, STACK_STDIN_ENTRY, PYTHON_LIBRARY_ENTRY))
        self.assertEqual(verify_repo.TYPED_PROJECTS[STACK_MAIN_ENTRY], STACK_SAMPLE_MEMBERS)
        self.assertEqual([name for name in language if name in STACK_ADDED_FILES], sorted(STACK_ADDED_FILES))
        self.assertEqual([row for row in check_inventory if row[0] in STACK_ADDED_FILES],
                         [(STACK_MAIN_ENTRY, True), (STACK_STDIN_ENTRY, True)])
        self.assertEqual([row for row in run_inventory if row[0] in STACK_ADDED_FILES], [(STACK_MAIN_ENTRY, True)])
        self.assertTrue(all(root / name not in data_sources for name in STACK_ADDED_FILES))
        # Only four new files, two root checks, and one fixed entry run are
        # added. The shared expression modules still count as single members.
        language = [name for name in language if name not in STACK_ADDED_FILES]
        check_inventory = [row for row in check_inventory if row[0] not in STACK_ADDED_FILES]
        run_inventory = [row for row in run_inventory if row[0] not in STACK_ADDED_FILES]
        typed_entries = [entry for entry in typed_entries if entry.relative_to(root).as_posix() not in STACK_ADDED_FILES]
        typed_members -= len(STACK_ADDED_FILES)
        self.assertEqual((len(language), len(check_inventory), len(run_inventory), typed_members, len(typed_entries)),
                         (142, 129, 74, 21, 7))
        self.assertEqual([name for name in language if name == STDIN_ENTRY], [STDIN_ENTRY])
        self.assertEqual([row for row in check_inventory if row[0] == STDIN_ENTRY], [(STDIN_ENTRY, True)])
        self.assertFalse(any(row[0] == STDIN_ENTRY for row in run_inventory))
        self.assertNotIn(root / STDIN_ENTRY, data_sources)
        # Subtract only the effectful root's check and member. It adds no run,
        # and all earlier source, check and run inventories remain frozen.
        language = [name for name in language if name != STDIN_ENTRY]
        check_inventory = [row for row in check_inventory if row[0] != STDIN_ENTRY]
        typed_members -= 1
        self.assertEqual((len(language), len(check_inventory), len(run_inventory), typed_members, len(typed_entries)),
                         (141, 128, 74, 20, 7))
        # Preserve the exact pre-expression totals using only its five named
        # members and single typed root check/run as the subtraction.
        self.assertEqual((len([name for name in language if name not in EXPRESSION_SAMPLE_MEMBERS]),
                          len([row for row in check_inventory if row[0] not in EXPRESSION_SAMPLE_MEMBERS]),
                          len([row for row in run_inventory if row[0] not in EXPRESSION_SAMPLE_MEMBERS]),
                          typed_members - len(EXPRESSION_SAMPLE_MEMBERS),
                          len([entry for entry in typed_entries
                               if entry.relative_to(root).as_posix() not in EXPRESSION_SAMPLE_MEMBERS])),
                         (136, 127, 73, 15, 6))
        # Each explicitly named public project adds one typed root check/run.
        # Children remain language sources, never frozen data or standalone runs.
        for members in SAMPLE_PROJECTS:
            with self.subTest(sample=members[0]):
                self.assertEqual([name for name in language if name in members], sorted(members))
                self.assertTrue(all(root / name not in data_sources for name in members))
                self.assertEqual([row for row in check_inventory if row[0] in members], [(members[0], True)])
                self.assertEqual([row for row in run_inventory if row[0] in members], [(members[0], True)])
        # Preserve fingerprints captured at the exact predecessor of the
        # published 7b362af fixture-only commit. Subtract only the explicit
        # array, slice, composition, enum and expression sample deltas, never a directory or path class.
        predecessor_language = [name for name in language if name not in ALL_SAMPLE_MEMBERS]
        predecessor_checks = [row for row in check_inventory if row[0] not in ALL_SAMPLE_MEMBERS]
        predecessor_runs = [row for row in run_inventory if row[0] not in ALL_SAMPLE_MEMBERS]
        self.assertEqual(fingerprint(predecessor_language), "7bba06dbfb7fa7cbe33ed94eb0201224cb3633f0048d621de30a7630adcce1b4")
        self.assertEqual(fingerprint(predecessor_checks), "38a388157d6bef824ab927a6f06021349e4a6e4a87ada8edd6ffea61873493ed")
        self.assertEqual(fingerprint(predecessor_runs), "ff2cfd1a71b69c54062c03ea03928945ef3a00eb83c513fd96b05360897afe9e")

    def test_main_reports_data_separately_and_never_sends_it_to_compiler(self):
        output = io.StringIO()
        with patch.object(sys, "argv", ["verify_repo.py", sys.executable]), \
                patch.object(verify_repo, "run") as run, \
                patch.object(verify_repo, "verify_typed_formatter") as formatter, \
                contextlib.redirect_stdout(output):
            self.assertEqual(verify_repo.main(), 0)
        formatter.assert_called_once_with(Path(sys.executable).resolve())
        generic_roots = {verify_repo.ROOT / name for name in GENERIC_OWNED_VECTOR_PROJECTS}
        for project, expected in (("packages/owned_vec", ("check",)),
                                  ("examples/owned-vector-results", ("check", "run"))):
            calls = [call for call in run.call_args_list if call.kwargs.get("cwd") == verify_repo.ROOT / project]
            self.assertEqual([call.args[0] for call in calls],
                             [[str(Path(sys.executable).resolve()), command] for command in expected])
            self.assertTrue(all(call.kwargs.get("input_text") == "" for call in calls[1:]))
        self.assertFalse(any(str(verify_repo.ROOT / name) in call.args[0]
                             for name in GENERIC_OWNED_VECTOR_MEMBERS for call in run.call_args_list))
        compiler_root = verify_repo.ROOT / "compiler/native"
        compiler_calls = [call for call in run.call_args_list if call.kwargs.get("cwd") == compiler_root]
        self.assertEqual([call.args[0] for call in compiler_calls],
                         [[str(Path(sys.executable).resolve()), "check"]])
        compiler_paths = verify_repo.native_compiler_fixture_data_sources(verify_repo.ROOT)
        compiler_paths.update(verify_repo.ROOT / name
                              for name in verify_repo.TYPED_MANIFEST_PROJECTS["compiler/native"])
        self.assertFalse(any(str(path) in call.args[0] for path in compiler_paths for call in run.call_args_list))
        file_io_root = verify_repo.ROOT / FILE_IO_PROJECT
        file_io_calls = [call for call in run.call_args_list if call.kwargs.get("cwd") == file_io_root]
        self.assertEqual([call.args[0] for call in file_io_calls],
                         [[str(Path(sys.executable).resolve()), "check"]])
        self.assertFalse(any(str(verify_repo.ROOT / FILE_IO_MEMBER) in call.args[0]
                             for call in run.call_args_list))
        for project, expected in (("packages/core_types", ("check",)),
                                  ("examples/typed-option-result", ("check", "run", "test")),
                                  ("packages/int_map", ("check",)),
                                  ("examples/typed-int-map", ("check", "run", "test")),
                                  ("packages/text_map", ("check",)),
                                  ("examples/typed-text-map", ("check", "run", "test")),
                                  ("packages/arena", ("check",)),
                                  ("examples/typed-arena", ("check", "run", "test")),
                                  ("packages/boxed", ("check",)),
                                  ("examples/typed-box", ("check", "run", "test")),
                                  ("packages/json", ("check",)),
                                  ("examples/typed-json", ("check", "run", "test")),
                                  ("packages/random", ("check",)),
                                  ("examples/typed-random", ("check", "run", "test")),
                                  ("packages/utf8_stream", ("check",)),
                                  ("examples/typed-utf8-stream", ("check", "run", "test")),
                                  ("packages/logging", ("check",)),
                                  ("examples/typed-logging", ("check", "run", "test"))):
            calls = [call for call in run.call_args_list if call.kwargs.get("cwd") == verify_repo.ROOT / project]
            self.assertEqual([call.args[0] for call in calls],
                             [[str(Path(sys.executable).resolve()), command] for command in expected])
            self.assertTrue(all(call.kwargs.get("input_text") == "" for call in calls[1:]))
        for project, members in SERVICE_PROJECTS.items():
            service_root = verify_repo.ROOT / project
            service_calls = [call for call in run.call_args_list if call.kwargs.get("cwd") == service_root]
            self.assertEqual([call.args[0] for call in service_calls],
                             [[str(Path(sys.executable).resolve()), "check"]])
            self.assertFalse(any(str(verify_repo.ROOT / name) in call.args[0]
                                 for name in members for call in run.call_args_list))
        library_roots = {verify_repo.ROOT / name for name in CORE_TYPE_PROJECTS | LIBRARY_PROJECTS}
        service_roots = {verify_repo.ROOT / name for name in SERVICE_PROJECTS}
        before_compiler_calls = [call for call in run.call_args_list
                                 if call.kwargs.get("cwd") not in {compiler_root, file_io_root} | library_roots | service_roots]
        owned_text_data = verify_repo.owned_text_fixture_data_sources(verify_repo.ROOT)
        self.assertEqual(owned_text_data, {verify_repo.ROOT / name for name in OWNED_TEXT_DATA_SOURCES})
        self.assertFalse(any(str(path) in call.args[0] for path in owned_text_data for call in run.call_args_list))
        owned_text_root = verify_repo.ROOT / "examples/typed-owned-text"
        owned_text_calls = [call for call in run.call_args_list if call.kwargs.get("cwd") == owned_text_root]
        self.assertEqual([call.args[0] for call in owned_text_calls],
                         [[str(Path(sys.executable).resolve()), command] for command in ("check", "run", "test")])
        self.assertTrue(all(call.kwargs.get("input_text") == "" for call in owned_text_calls[1:]))
        self.assertFalse(any(str(verify_repo.ROOT / name) in call.args[0]
                             for name in OWNED_TEXT_MEMBERS for call in run.call_args_list))
        self.assertFalse(any(str(verify_repo.ROOT / name) in call.args[0]
                             for name in OWNED_RECORD_VECTOR_DATA_SOURCES for call in run.call_args_list))
        owned_vector_root = verify_repo.ROOT / "examples/owned-record-vectors"
        owned_vector_calls = [call for call in run.call_args_list
                              if call.kwargs.get("cwd") == owned_vector_root]
        self.assertEqual([call.args[0] for call in owned_vector_calls],
                         [[str(Path(sys.executable).resolve()), command] for command in ("check", "run", "test")])
        self.assertTrue(all(call.kwargs.get("input_text") == "" for call in owned_vector_calls[1:]))
        self.assertFalse(any(str(verify_repo.ROOT / name) in call.args[0]
                             for name in OWNED_RECORD_VECTOR_MEMBERS for call in run.call_args_list))
        before_owned_vector_calls = [call for call in before_compiler_calls
                                     if call.kwargs.get("cwd") not in {owned_vector_root, owned_text_root} | generic_roots]
        copy_root = verify_repo.ROOT / "examples/copy-records"
        copy_calls = [call for call in run.call_args_list if call.kwargs.get("cwd") == copy_root]
        self.assertEqual([call.args[0] for call in copy_calls],
                         [[str(Path(sys.executable).resolve()), command] for command in ("check", "run", "test")])
        self.assertTrue(all(call.kwargs.get("input_text") == "" for call in copy_calls[1:]))
        self.assertFalse(any(str(verify_repo.ROOT / name) in call.args[0]
                             for name in COPY_DATA_SOURCES + tuple(COPY_MEMBERS)
                             for call in run.call_args_list))
        record_vector_root = verify_repo.ROOT / "examples/copy-record-vectors"
        record_vector_calls = [call for call in run.call_args_list
                               if call.kwargs.get("cwd") == record_vector_root]
        self.assertEqual([call.args[0] for call in record_vector_calls],
                         [[str(Path(sys.executable).resolve()), command] for command in ("check", "run", "test")])
        self.assertTrue(all(call.kwargs.get("input_text") == "" for call in record_vector_calls[1:]))
        self.assertFalse(any(str(verify_repo.ROOT / name) in call.args[0]
                             for name in RECORD_VECTOR_MEMBERS for call in run.call_args_list))
        before_record_vector_calls = [call for call in before_owned_vector_calls
                                      if call.kwargs.get("cwd") != record_vector_root]
        predecessor_calls = [call for call in before_record_vector_calls if call.kwargs.get("cwd") != copy_root]
        library = str(verify_repo.ROOT / PYTHON_LIBRARY_ENTRY)
        library_calls = [call for call in predecessor_calls if library in call.args[0]]
        self.assertEqual([call.args[0] for call in library_calls],
                         [[str(Path(sys.executable).resolve()), "check", library, "--edition=typed-preview"]])
        predecessor_calls = [call for call in predecessor_calls if library not in call.args[0]]
        output = io.StringIO(copy_predecessor_report(record_vector_predecessor_report(
            owned_record_vector_predecessor_report(owned_record_vector_data_predecessor_report(
                generic_owned_vector_predecessor_report(compiler_and_library_predecessor_report(output.getvalue())))))))
        application = verify_repo.ROOT / "apps/byte-count"
        application_calls = [call for call in predecessor_calls if call.kwargs.get("cwd") == application]
        self.assertEqual([call.args[0] for call in application_calls],
                         [[str(Path(sys.executable).resolve()), command] for command in ("check", "run", "test")])
        self.assertTrue(all(call.kwargs.get("input_text") == "" for call in application_calls[1:]))
        for name in ENUM_PROJECTS:
            calls = [call for call in predecessor_calls if call.kwargs.get("cwd") == verify_repo.ROOT / name]
            expected_commands = (("check",) if name == ENUM_LIBRARY else
                                 ("check", "run", "test") if name == "apps/frame-filter" else ("check", "run"))
            self.assertEqual([call.args[0] for call in calls],
                             [[str(Path(sys.executable).resolve()), command] for command in expected_commands])
            self.assertTrue(all(call.kwargs.get("input_text") == "" for call in calls[1:]))
        buffer_calls = [call for call in predecessor_calls
                        if call.kwargs.get("cwd") == verify_repo.ROOT / "apps/byte-reverse"]
        self.assertEqual([call.args[0] for call in buffer_calls],
                         [[str(Path(sys.executable).resolve()), "check"]])
        for name in TEXT_PROJECTS | UNICODE_PROJECTS:
            calls = [call for call in predecessor_calls if call.kwargs.get("cwd") == verify_repo.ROOT / name]
            self.assertEqual([call.args[0] for call in calls], [[str(Path(sys.executable).resolve()), "check"]])
        for name in VECTOR_PROJECTS | MATRIX_PROJECTS | GROWABLE_VECTOR_PROJECTS:
            calls = [call for call in predecessor_calls if call.kwargs.get("cwd") == verify_repo.ROOT / name]
            expected_commands = ("check",) if name in ("packages/float_vector", "packages/matrix") else ("check", "run", "test")
            self.assertEqual([call.args[0] for call in calls],
                             [[str(Path(sys.executable).resolve()), command] for command in expected_commands])
            self.assertTrue(all(call.kwargs.get("input_text") == "" for call in calls[1:]))
        for project in CPU_PROJECTS:
            cpu_calls = [call for call in predecessor_calls if call.kwargs.get("cwd") == verify_repo.ROOT / project]
            self.assertEqual([call.args[0] for call in cpu_calls], [[str(Path(sys.executable).resolve()), "check"]])
        manifest_roots = {application} | {verify_repo.ROOT / name for name in ENUM_PROJECTS | BUFFER_PROJECTS | TEXT_PROJECTS | UNICODE_PROJECTS | VECTOR_PROJECTS | MATRIX_PROJECTS | CPU_PROJECTS | GROWABLE_VECTOR_PROJECTS}
        commands = [call.args[0] for call in predecessor_calls if call.kwargs.get("cwd") not in manifest_roots]
        self.assertFalse(any(str(verify_repo.ROOT / name) in command
                             for name in VECTOR_DATA_SOURCES + tuple(GROWABLE_VECTOR_MEMBERS)
                             for command in commands))
        byte_pilot = str(verify_repo.ROOT / BYTE_PILOT)
        self.assertEqual([command[1] for command in commands if byte_pilot in command], ["check", "run"])
        self.assertFalse(any(str(path) in command for path in verify_repo.byte_storage_fixture_data_sources(verify_repo.ROOT)
                             for command in commands))
        commands = [command for command in commands if byte_pilot not in command]
        overlay_commands = [command for command in commands if len(command) > 2
                            and Path(command[2]).parent.name == "typed-frontend-v2"]
        self.assertEqual(len(overlay_commands), 2)
        self.assertEqual([Path(command[2]).stem for command in overlay_commands], list(V2_ROOTS))
        for command in overlay_commands:
            self.assertEqual(command[:2], [str(Path(sys.executable).resolve()), "check"])
            self.assertEqual(command[3:], ["--edition=typed-preview"])
            self.assertFalse(Path(command[2]).is_relative_to(verify_repo.ROOT))
        self.assertFalse(any(str(verify_repo.ROOT / name) in command
                             for name in V2_OVERLAY_FILES for command in commands))
        for relative in (STREAMING_ROOT, STDIN_ENTRY, STACK_STDIN_ENTRY, ARTIFACT_MAIN_ENTRY, ARTIFACT_LOAD_ENTRY,
                         LEXER_MAIN_ENTRY, LEXER_ADMISSION_ENTRY, PARSER_ADMISSION_ENTRY, PARSER_MAIN_ENTRY) + STATIC_ROOTS:
            stdin_root = str(verify_repo.ROOT / relative)
            self.assertEqual([command for command in commands if stdin_root in command],
                             [[str(Path(sys.executable).resolve()), "check", stdin_root, "--edition=typed-preview"]])
        added_roots = {str(verify_repo.ROOT / name) for name in
                       (STREAMING_ROOT, STDIN_ENTRY, STACK_MAIN_ENTRY, STACK_STDIN_ENTRY, ARTIFACT_MAIN_ENTRY,
                        ARTIFACT_LOAD_ENTRY, LEXER_MAIN_ENTRY, LEXER_ADMISSION_ENTRY,
                        PARSER_ADMISSION_ENTRY, PARSER_MAIN_ENTRY) + STATIC_ROOTS}
        wide_commands = [command for command in commands if len(command) > 2
                         and Path(command[2]).parent.name == "typed-parser-wide-span"]
        self.assertEqual(len(wide_commands), 2)
        self.assertEqual([Path(command[2]).stem for command in wide_commands], list(WIDE_ROOTS))
        for command in wide_commands:
            self.assertEqual(command[:2], [str(Path(sys.executable).resolve()), "check"])
            self.assertEqual(command[3:], ["--edition=typed-preview"])
            self.assertFalse(Path(command[2]).is_relative_to(verify_repo.ROOT))
        self.assertFalse(any(str(verify_repo.ROOT / name) in command
                             for name in WIDE_FILES for command in commands))
        before_wide = [command for command in commands
                       if command not in overlay_commands and not added_roots.intersection(command)]
        self.assertEqual(len(before_wide), 205 + 2)
        # Remove only the two validated typed entry commands, then retain every
        # historical command/count/fingerprint assertion below.
        commands = [command for command in commands if command not in wide_commands]
        predecessor_commands = [command for command in commands
                                if command not in overlay_commands and not added_roots.intersection(command)]
        self.assertEqual(len(predecessor_commands), 205)  # 128 checks, 74 runs, test/build/doctor.
        self.assertEqual(sum("--edition=typed-preview" in command for command in predecessor_commands), 14)
        for members in SAMPLE_PROJECTS + (STACK_SAMPLE_MEMBERS,):
            with self.subTest(sample=members[0]):
                sample_root = str(verify_repo.ROOT / members[0])
                sample_commands = [command for command in commands if sample_root in command]
                self.assertEqual(len(sample_commands), 2)
                self.assertEqual({command[1] for command in sample_commands}, {"check", "run"})
                self.assertTrue(all("--edition=typed-preview" in command for command in sample_commands))
                for child in members[1:]:
                    self.assertFalse(any(str(verify_repo.ROOT / child) in command for command in commands))
        self.assertFalse(any("fixed_array_source_unit3" in arg
                             for call in predecessor_calls for arg in call.args[0]))
        self.assertFalse(any(str(verify_repo.ROOT / name) in command
                             for name in U8_SOURCES for command in commands))
        for relative in PARSER_ADDED_FILES[1:] + tuple(name for name in STATIC_ADDED_FILES if name not in STATIC_ROOTS):
            self.assertFalse(any(str(verify_repo.ROOT / relative) in command for command in commands))
        vector_data = verify_repo.typed_vector_fixture_data_sources(verify_repo.ROOT)
        self.assertEqual(vector_data, {verify_repo.ROOT / name for name in VECTOR_DATA_SOURCES})
        self.assertIn(f"fixture-data validation passed: {513 + len(vector_data) + len(OWNED_TEXT_DATA_SOURCES)} source-only files", output.getvalue())
        self.assertIn("no compiler checks, executions or feature claim", output.getvalue())
        additional_members = (ARTIFACT_ADDED_FILES + LEXER_ADDED_FILES + LEXER_CORE_ADDED_FILES
                              + PARSER_ADMISSION_ADDED_FILES + PARSER_ADDED_FILES + STATIC_ADDED_FILES + STREAMING_FILES
                              + ("compiler/native/src/vector_schema.ox", "compiler/native/src/decimal.ox"))
        application_members = len(verify_repo.TYPED_MANIFEST_PROJECTS["apps/byte-count"])
        core_member_count = sum(map(len, CORE_TYPE_PROJECTS.values()))
        self.assertIn(f"{146 + 1 + 1 + application_members + len(ENUM_MEMBERS) + len(BUFFER_MEMBERS) + len(TEXT_MEMBERS) + len(UNICODE_MEMBERS) + len(VECTOR_MEMBERS) + len(MATRIX_MEMBERS) + len(CPU_MEMBERS) + len(GROWABLE_VECTOR_MEMBERS) + len(OWNED_TEXT_MEMBERS) + len(additional_members) + len(V2_OVERLAY_FILES) + len(WIDE_FILES) + core_member_count} language sources, "
                      f"{131 + 2 + 1 + len(ENUM_PROJECTS) + len(BUFFER_PROJECTS) + len(TEXT_PROJECTS) + len(UNICODE_PROJECTS) + len(VECTOR_PROJECTS) + len(MATRIX_PROJECTS) + len(CPU_PROJECTS) + len(GROWABLE_VECTOR_PROJECTS) + len(OWNED_TEXT_PROJECTS) + len(verify_repo.TYPED_CHECK_ONLY_PROJECTS) + len(V2_ROOTS) + len(WIDE_ROOTS) + len(CORE_TYPE_PROJECTS)} checks, "
                      f"{83 + len(GROWABLE_VECTOR_PROJECTS) + len(OWNED_TEXT_PROJECTS) + 1} runnable programs", output.getvalue())
        self.assertIn(f"{14 + len(CPU_PROJECTS) + len(GROWABLE_VECTOR_PROJECTS) + len(OWNED_TEXT_PROJECTS) + len(CORE_TYPE_PROJECTS)} manifest projects checked; "
                      f"{7 + len(GROWABLE_VECTOR_PROJECTS) + len(OWNED_TEXT_PROJECTS) + 1} run; {4 + len(GROWABLE_VECTOR_PROJECTS) + len(OWNED_TEXT_PROJECTS) + 1} tested", output.getvalue())
        self.assertIn(f"121 legacy sources, 67 legacy runnable programs, "
                      f"{25 + 1 + 1 + application_members + len(ENUM_MEMBERS) + len(BUFFER_MEMBERS) + len(TEXT_MEMBERS) + len(UNICODE_MEMBERS) + len(VECTOR_MEMBERS) + len(MATRIX_MEMBERS) + len(CPU_MEMBERS) + len(GROWABLE_VECTOR_MEMBERS) + len(OWNED_TEXT_MEMBERS) + len(additional_members) + core_member_count} typed source members / "
                      f"{16 + len(GROWABLE_VECTOR_PROJECTS) + len(OWNED_TEXT_PROJECTS) + 1} typed entry runs", output.getvalue())
        self.assertIn("11 wide parser overlay members / 2 materialized typed checks", output.getvalue())
        self.assertIn("9 v2 overlay source members / 2 materialized typed checks in a 31-module closure",
                      output.getvalue())

    def test_v2_closure_matches_builder_and_checks_materialized_byte_identities(self):
        root = verify_repo.ROOT
        sources = verify_repo.typed_overlay_sources(root)
        self.assertEqual(len(sources), 31)
        overlay_paths = {root / name for name in V2_OVERLAY_FILES}
        closure_paths = {path for path, _ in sources.values()}
        self.assertEqual(len(closure_paths & overlay_paths), 9)
        self.assertEqual(len(closure_paths - overlay_paths), 22)
        self.assertTrue(closure_paths - overlay_paths <= {
            root / name for members in verify_repo.TYPED_PROJECTS.values() for name in members})
        # Independent declaration walk and the real v2 builder both identify
        # the same closed source set. Neither compiler mock creates this proof.
        pending, reached = list(V2_ROOTS), set()
        while pending:
            name = pending.pop()
            if name in reached:
                continue
            reached.add(name)
            pending.extend(re.findall(r"\bmod\s+([A-Za-z_]\w*)\s*;", sources[name][1].decode()))
        self.assertEqual(reached, set(sources))
        with tempfile.TemporaryDirectory() as temporary:
            destination = Path(temporary) / "checked"
            built = Path(temporary) / "built"
            build_hir_producers_v2.materialize(built)
            called = []

            def inspect_check(command):
                called.append(command)
                self.assertEqual(command[1], "check")
                self.assertEqual(command[3:], ["--edition=typed-preview"])
                self.assertEqual({path.name for path in destination.iterdir()},
                                 {name + ".ox" for name in sources})
                for name, (original, body) in sources.items():
                    self.assertEqual((destination / (name + ".ox")).read_bytes(), body)
                    self.assertEqual(body, original.read_bytes())
                    self.assertEqual(body, (built / (name + ".ox")).read_bytes())

            with patch.object(verify_repo, "run", side_effect=inspect_check):
                verify_repo.check_typed_overlays(Path(sys.executable), sources, destination)
            self.assertEqual([Path(command[2]).stem for command in called], list(V2_ROOTS))

    @unittest.skipUnless(shutil.which("git"), "Git is required for checkout conversion control")
    def test_git_autocrlf_preserves_frozen_bytes_and_converts_other_text(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory) / "index"
            checkout = Path(directory) / "checkout"
            root.mkdir()
            shutil.copy2(verify_repo.ROOT / ".gitattributes", root / ".gitattributes")
            shutil.copytree(verify_repo.ROOT / DATA, root / DATA)
            copy_u8_data(root)
            # Published bodies happen to be LF-only. This temporary, unregistered
            # source proves that the attribute also preserves intentional CRLF.
            (root / DATA / "contracts-v2/checkout-crlf-control.ox").write_bytes(b"// control\r\n")
            (root / "ordinary.txt").write_bytes(b"ordinary\ntext\n")

            def git(*args):
                return subprocess.run(["git", "-c", "core.autocrlf=true", "-c", "core.eol=crlf",
                                       "-c", "core.safecrlf=false", *args], cwd=root,
                                      check=True, text=True, capture_output=True)

            git("init", "--quiet")
            git("add", "--", ".gitattributes", DATA.as_posix(), U8_DATA.as_posix(), "ordinary.txt")
            git("checkout-index", "--all", "--force", "--prefix", checkout.as_posix() + "/")
            self.assertEqual((checkout / "ordinary.txt").read_bytes(), b"ordinary\r\ntext\r\n")
            self.assertEqual(len(verify_fixture_data.fixture_data_sources(checkout)), 188)
            scope_files = [p for folder in (DATA, U8_DATA) for p in (root / folder).rglob("*") if p.is_file()]
            for source in scope_files:
                self.assertEqual((checkout / source.relative_to(root)).read_bytes(), source.read_bytes())


class FixtureAdmissionTests(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name)
        shutil.copytree(verify_repo.ROOT / DATA, self.root / DATA)
        copy_u8_data(self.root)
        shutil.copytree(verify_repo.ROOT / BYTE_DATA, self.root / BYTE_DATA)
        shutil.copytree(verify_repo.ROOT / VECTOR_DATA, self.root / VECTOR_DATA)
        shutil.copytree(verify_repo.ROOT / COPY_DATA, self.root / COPY_DATA)
        copy_owned_record_vector_data(self.root)
        self.manifest = self.root / verify_fixture_data.SOURCE_DATA_MANIFESTS[0][0]
        self.document = json.loads(self.manifest.read_bytes())
        self.source = next(self.manifest.parent / name for name in self.document["files"] if name.endswith(".ox"))
        for relative in verify_repo.TYPED_SOURCE_FILES + verify_repo.TYPED_CHECK_ONLY_FILES:
            self.write(relative, b"// typed inventory member\n")
        for members in verify_repo.TYPED_PROJECTS.values():
            for relative in members:
                self.write(relative, b"// typed inventory member\n")

    def write(self, relative, body):
        path = self.root / relative
        path.parent.mkdir(parents=True, exist_ok=True)
        path.write_bytes(body)
        return path

    def assert_samples_use_root(self, checks, entries):
        checked = [path for path, _ in checks]
        for members in SAMPLE_PROJECTS + (STACK_SAMPLE_MEMBERS,):
            sample_root = self.root / members[0]
            self.assertIn((sample_root, True), checks)
            self.assertIn(sample_root, entries)
            for child in members[1:]:
                self.assertNotIn(self.root / child, checked)
                self.assertNotIn(self.root / child, entries)

    def assert_stdin_addition(self, checks, entries, count, predecessor_check_count):
        library = self.root / PYTHON_LIBRARY_ENTRY
        self.assertEqual([row for row in checks if row[0] == library], [(library, True)])
        self.assertNotIn(library, entries)
        checks = [row for row in checks if row[0] != library]
        count -= 1
        byte_pilot = self.root / BYTE_PILOT
        self.assertEqual([row for row in checks if row[0] == byte_pilot], [(byte_pilot, True)])
        self.assertEqual([path for path in entries if path == byte_pilot], [byte_pilot])
        checks = [row for row in checks if row[0] != byte_pilot]
        entries = [path for path in entries if path != byte_pilot]
        count -= 1
        streaming = {self.root / name for name in STREAMING_FILES}
        self.assertEqual([row for row in checks if row[0] in streaming], [(self.root / STREAMING_ROOT, True)])
        self.assertFalse(any(entry in streaming for entry in entries))
        checks = [row for row in checks if row[0] not in streaming]
        count -= len(STREAMING_FILES)
        static_files = {self.root / name for name in STATIC_ADDED_FILES}
        self.assertEqual([row for row in checks if row[0] in static_files],
                         [(self.root / root, True) for root in STATIC_ROOTS])
        self.assertFalse(any(entry in static_files for entry in entries))
        checks = [row for row in checks if row[0] not in static_files]
        count -= len(STATIC_ADDED_FILES)
        parser_files = {self.root / name for name in PARSER_ADDED_FILES}
        self.assertEqual([row for row in checks if row[0] in parser_files],
                         [(self.root / PARSER_MAIN_ENTRY, True)])
        self.assertFalse(any(entry in parser_files for entry in entries))
        checks = [row for row in checks if row[0] not in parser_files]
        count -= len(PARSER_ADDED_FILES)
        added_names = LEXER_CORE_ADDED_FILES + PARSER_ADMISSION_ADDED_FILES
        added = {self.root / name for name in added_names}
        self.assertEqual([row for row in checks if row[0] in added],
                         [(self.root / PARSER_ADMISSION_ENTRY, True)])
        self.assertFalse(any(entry in added for entry in entries))
        checks = [row for row in checks if row[0] not in added]
        count -= len(added_names)
        lexer_files = {self.root / name for name in LEXER_ADDED_FILES}
        self.assertEqual([row for row in checks if row[0] in lexer_files],
                         [(self.root / LEXER_MAIN_ENTRY, True), (self.root / LEXER_ADMISSION_ENTRY, True)])
        self.assertFalse(any(entry in lexer_files for entry in entries))
        checks = [row for row in checks if row[0] not in lexer_files]
        count -= len(LEXER_ADDED_FILES)
        artifact_files = {self.root / name for name in ARTIFACT_ADDED_FILES}
        self.assertEqual([row for row in checks if row[0] in artifact_files],
                         [(self.root / ARTIFACT_MAIN_ENTRY, True), (self.root / ARTIFACT_LOAD_ENTRY, True)])
        self.assertFalse(any(entry in artifact_files for entry in entries))
        checks = [row for row in checks if row[0] not in artifact_files]
        count -= len(ARTIFACT_ADDED_FILES)
        added = {self.root / name for name in STACK_ADDED_FILES}
        stack_entry = self.root / STACK_MAIN_ENTRY
        stack_stdin = self.root / STACK_STDIN_ENTRY
        self.assertEqual([row for row in checks if row[0] in added], [(stack_entry, True), (stack_stdin, True)])
        self.assertEqual([entry for entry in entries if entry in added], [stack_entry])
        checks = [row for row in checks if row[0] not in added]
        entries = [entry for entry in entries if entry not in added]
        count -= len(STACK_ADDED_FILES)
        stdin_entry = self.root / STDIN_ENTRY
        self.assertEqual([row for row in checks if row[0] == stdin_entry], [(stdin_entry, True)])
        self.assertNotIn(stdin_entry, entries)
        self.assertEqual((len([row for row in checks if row[0] != stdin_entry]), len(entries), count - 1),
                         (predecessor_check_count, 7, 20))

    def repinned(self, raw):
        # Exercise malformed registration handling beyond the production digest
        # barrier. Production pins and all public originals remain unchanged.
        self.manifest.write_bytes(raw)
        registrations = list(verify_fixture_data.SOURCE_DATA_MANIFESTS)
        registrations[0] = (registrations[0][0], hashlib.sha256(raw).hexdigest())
        return patch.object(verify_fixture_data, "SOURCE_DATA_MANIFESTS", tuple(registrations))

    def assert_no_compiler(self, pattern):
        with contextlib.ExitStack() as stack:
            stack.enter_context(patch.object(verify_repo, "ROOT", self.root))
            stack.enter_context(patch.object(sys, "argv", ["verify_repo.py", sys.executable]))
            for name in ("verify_feature_status", "verify_versions", "verify_readmes", "verify_assets",
                         "verify_local_markdown_links"):
                stack.enter_context(patch.object(verify_repo, name))
            compiler = stack.enter_context(patch.object(verify_repo.subprocess, "run"))
            with self.assertRaisesRegex(RuntimeError, pattern):
                verify_repo.main()
            compiler.assert_not_called()

    def test_u8_oracle_missing_source_expectations_and_manifest_fail_before_compiler(self):
        for relative in (Path(U8_SOURCES[0]), U8_DATA / "oracle/coverage.json", U8_MANIFEST):
            path = self.root / relative
            original = path.read_bytes()
            with self.subTest(path=relative):
                path.unlink()
                self.assert_no_compiler("missing or non-file")
                path.write_bytes(original)

    def test_u8_oracle_body_mutation_fails_before_compiler(self):
        for relative in (Path(U8_SOURCES[0]), Path(U8_SOURCES[-1]), U8_DATA / "oracle/coverage.json"):
            path = self.root / relative
            original = path.read_bytes()
            with self.subTest(path=relative):
                path.write_bytes(bytes([original[0] ^ 1]) + original[1:])
                self.assert_no_compiler("body identity mismatch")
                path.write_bytes(original)

    def test_u8_rehashed_missing_or_extra_registration_is_not_authority(self):
        path = self.root / U8_MANIFEST
        original = path.read_bytes()
        for extra in (False, True):
            document = json.loads(original)
            if extra:
                document["files"]["oracle/unreviewed.ox"] = {"bytes": 0, "sha256": hashlib.sha256(b"").hexdigest()}
            else:
                document["files"].pop("oracle/pairs-owned-00.ox")
            with self.subTest(extra=extra):
                path.write_text(json.dumps(document, sort_keys=True, indent=2) + "\n")
                self.assert_no_compiler("manifest digest mismatch")
        path.write_bytes(original)

    def test_u8_missing_discovery_is_rejected_and_unlisted_neighbor_stays_legacy(self):
        source = self.root / U8_SOURCES[0]
        with self.assertRaisesRegex(RuntimeError, "data missing from discovery"):
            verify_repo.source_plan([path for path in discover(self.root) if path != source], self.root)
        extra = self.write(U8_DATA / "oracle/unlisted.ox", b"invalid candidate\n")
        checks, entries, count = verify_repo.source_plan(discover(self.root), self.root)
        self.assertIn((extra, False), checks)
        self.assertNotIn(extra, entries)
        self.assertFalse(any(path == self.root / name for path, _ in checks for name in U8_SOURCES))

    def test_copy_data_is_authenticated_before_any_compiler_call(self):
        for relative in COPY_DATA_SOURCES:
            source = self.root / relative
            body = source.read_bytes()
            with self.subTest(source=relative, change="same-size"):
                source.write_bytes(bytes([body[0] ^ 1]) + body[1:])
                self.assert_no_compiler("Copy record fixture-data body identity mismatch")
                source.write_bytes(body)
            with self.subTest(source=relative, change="missing"):
                source.unlink()
                self.assert_no_compiler("unreadable Copy record fixture-data input")
                source.write_bytes(body)

    def test_copy_missing_discovery_rejects_and_unlisted_neighbour_remains_legacy(self):
        source = self.root / COPY_DATA_SOURCES[0]
        with self.assertRaisesRegex(RuntimeError, "source-only fixture data missing from discovery"):
            verify_repo.source_plan([path for path in discover(self.root) if path != source], self.root)
        neighbour = self.write(COPY_DATA / "unlisted.ox", b"unregistered source\n")
        checks, entries, _ = verify_repo.source_plan(discover(self.root), self.root)
        self.assertIn((neighbour, False), checks)
        self.assertNotIn(neighbour, entries)
        self.assertFalse(any(path == self.root / name for path, _ in checks for name in COPY_DATA_SOURCES))

    def generic_owned_vector_projects(self):
        for project, members in GENERIC_OWNED_VECTOR_PROJECTS.items():
            for name in (project + "/oxid.toml", *members):
                self.write(name, (verify_repo.ROOT / name).read_bytes())

    def test_generic_library_and_application_add_two_checks_two_members_and_one_run(self):
        before_checks, before_entries, before_count = verify_repo.source_plan(discover(self.root), self.root)
        self.generic_owned_vector_projects()
        checks, entries, count = verify_repo.source_plan(discover(self.root), self.root)
        roots = {self.root / name for name in GENERIC_OWNED_VECTOR_PROJECTS}
        self.assertEqual([row for row in checks if row[0] in roots],
                         [(self.root / "examples/owned-vector-results", True), (self.root / "packages/owned_vec", True)])
        self.assertEqual([row for row in checks if row[0] not in roots], before_checks)
        self.assertEqual(entries, before_entries + [self.root / "examples/owned-vector-results"])
        self.assertEqual(count - before_count, 2)
        neighbors = [self.write("examples/owned-vector-results/src/unlisted.ox", b"unregistered source\n"),
                     self.write("packages/owned_vec/src/unlisted.ox", b"unregistered source\n"),
                     self.write("examples/owned-vector-results-neighbor/main.ox", b"unregistered source\n")]
        checks, entries, count = verify_repo.source_plan(discover(self.root), self.root)
        self.assertTrue(all((path, False) in checks and path not in entries for path in neighbors))
        self.assertEqual(count - before_count, 2)
        self.assertFalse(any(path == self.root / name for path, _ in checks for name in GENERIC_OWNED_VECTOR_MEMBERS))
        self.assertFalse({self.root / name for name in GENERIC_OWNED_VECTOR_MEMBERS}
                         & verify_repo.fixture_data_sources(self.root))

    def test_generic_missing_members_and_manifests_are_not_reclassified_as_legacy(self):
        self.generic_owned_vector_projects()
        sources = discover(self.root)
        for name in GENERIC_OWNED_VECTOR_MEMBERS:
            with self.subTest(missing=name), self.assertRaisesRegex(RuntimeError, "missing from discovery"):
                verify_repo.source_plan([path for path in sources if path != self.root / name], self.root)
        for project in GENERIC_OWNED_VECTOR_PROJECTS:
            path = self.root / project / "oxid.toml"
            body = path.read_bytes()
            with self.subTest(manifest=project):
                path.unlink()
                with self.assertRaisesRegex(RuntimeError, "missing from discovery"):
                    verify_repo.source_plan(sources, self.root)
                path.write_bytes(body)

    def copy_example(self):
        project = "examples/copy-records"
        for name in (project + "/oxid.toml", *COPY_PROJECTS[project]):
            self.write(name, (verify_repo.ROOT / name).read_bytes())
        return project

    def test_copy_example_adds_one_typed_root_and_exactly_two_members(self):
        before_checks, before_entries, before_count = verify_repo.source_plan(discover(self.root), self.root)
        project = self.copy_example()
        checks, entries, count = verify_repo.source_plan(discover(self.root), self.root)
        self.assertEqual([row for row in checks if row[0] == self.root / project], [(self.root / project, True)])
        self.assertEqual([row for row in checks if row[0] != self.root / project], before_checks)
        self.assertEqual(entries, before_entries + [self.root / project])
        self.assertEqual(count - before_count, 2)
        self.assertEqual(verify_repo.TYPED_MANIFEST_PROJECTS[project], COPY_PROJECTS[project])
        self.assertIn(project, verify_repo.TYPED_TESTED_MANIFEST_PROJECTS)
        self.assertNotIn(project, verify_repo.TYPED_CHECK_ONLY_MANIFEST_PROJECTS)
        neighbour = self.write(project + "/tests/unlisted.ox", b"unregistered source\n")
        checks, entries, count = verify_repo.source_plan(discover(self.root), self.root)
        self.assertIn((neighbour, False), checks)
        self.assertNotIn(neighbour, entries)
        self.assertEqual(count - before_count, 2)

    def test_copy_example_missing_member_or_manifest_rejects_before_compiler(self):
        project = self.copy_example()
        for name in (project + "/oxid.toml", *COPY_PROJECTS[project]):
            path = self.root / name
            body = path.read_bytes()
            with self.subTest(source=name):
                path.unlink()
                self.assert_no_compiler("typed manifest application missing from discovery")
                path.write_bytes(body)

    def owned_record_vector_example(self):
        project = "examples/owned-record-vectors"
        for name in (project + "/oxid.toml", *OWNED_RECORD_VECTOR_PROJECTS[project]):
            self.write(name, (verify_repo.ROOT / name).read_bytes())
        return project

    def test_owned_record_vector_example_adds_one_typed_root_and_exactly_two_members(self):
        before_checks, before_entries, before_count = verify_repo.source_plan(discover(self.root), self.root)
        project = self.owned_record_vector_example()
        checks, entries, count = verify_repo.source_plan(discover(self.root), self.root)
        self.assertEqual([row for row in checks if row[0] == self.root / project], [(self.root / project, True)])
        self.assertEqual([row for row in checks if row[0] != self.root / project], before_checks)
        self.assertEqual(entries, before_entries + [self.root / project])
        self.assertEqual(count - before_count, 2)
        self.assertEqual(verify_repo.TYPED_MANIFEST_PROJECTS[project], OWNED_RECORD_VECTOR_PROJECTS[project])
        self.assertEqual(verify_repo.TYPED_TESTED_MANIFEST_PROJECTS.count(project), 1)
        self.assertNotIn(project, verify_repo.TYPED_CHECK_ONLY_MANIFEST_PROJECTS)
        self.assertFalse(any(path == self.root / name for path, _ in checks
                             for name in OWNED_RECORD_VECTOR_MEMBERS))
        neighbours = [self.write(project + "/tests/unlisted.ox", b"unregistered source\n"),
                      self.write("examples/owned-record-vectors-neighbor/main.ox", b"unregistered source\n")]
        checks, entries, count = verify_repo.source_plan(discover(self.root), self.root)
        for neighbour in neighbours:
            self.assertIn((neighbour, False), checks)
            self.assertNotIn(neighbour, entries)
        self.assertEqual([row for row in checks if row[0] not in neighbours + [self.root / project]], before_checks)
        self.assertEqual(entries, before_entries + [self.root / project])
        self.assertEqual(count - before_count, 2)

    def test_owned_record_vector_example_missing_member_or_manifest_rejects_before_compiler(self):
        project = self.owned_record_vector_example()
        for name in (project + "/oxid.toml", *OWNED_RECORD_VECTOR_PROJECTS[project]):
            path = self.root / name
            body = path.read_bytes()
            with self.subTest(source=name):
                path.unlink()
                self.assert_no_compiler("typed manifest application missing from discovery")
                path.write_bytes(body)

    def test_owned_record_vector_data_is_authenticated_before_any_compiler_call(self):
        for name in OWNED_RECORD_VECTOR_DATA_SOURCES:
            source = self.root / name
            body = source.read_bytes()
            with self.subTest(source=name, change="same-size"):
                source.write_bytes(bytes([body[0] ^ 1]) + body[1:])
                self.assert_no_compiler("owned-record vector fixture-data body identity mismatch")
                source.write_bytes(body)
            with self.subTest(source=name, change="missing"):
                source.unlink()
                self.assert_no_compiler("unreadable owned-record vector fixture-data input")
                source.write_bytes(body)

    def test_owned_record_vector_data_missing_discovery_rejects_and_neighbors_remain_legacy(self):
        sources = discover(self.root)
        for name in OWNED_RECORD_VECTOR_DATA_SOURCES:
            with self.subTest(source=name), self.assertRaisesRegex(RuntimeError, "source-only fixture data missing from discovery"):
                verify_repo.source_plan([source for source in sources if source != self.root / name], self.root)
        before_checks, before_entries, before_count = verify_repo.source_plan(sources, self.root)
        neighbors = [self.write(OWNED_RECORD_VECTOR_DATA / "unlisted.ox", b"unregistered source\n"),
                     self.write("scripts/owned_record_vector_acceptance_neighbor/main.ox", b"unregistered source\n")]
        checks, entries, count = verify_repo.source_plan(discover(self.root), self.root)
        for neighbor in neighbors:
            self.assertIn((neighbor, False), checks)
            self.assertNotIn(neighbor, entries)
        self.assertEqual([row for row in checks if row[0] not in neighbors], before_checks)
        self.assertEqual(entries, before_entries)
        self.assertEqual(count, before_count)
        self.assertFalse(any(path == self.root / name for path, _ in checks
                             for name in OWNED_RECORD_VECTOR_DATA_SOURCES))

    def test_owned_record_vector_data_cannot_overlap_a_predecessor_registration(self):
        previous = {self.root / COPY_DATA_SOURCES[0]}
        with patch.object(verify_repo, "owned_record_vector_fixture_data_sources", return_value=previous):
            self.assert_no_compiler("owned-record vector DATA overlaps predecessor inventory")

    def owned_text_library(self):
        for name in ("packages/utf8_text/oxid.toml", "packages/utf8_text/src/lib.ox"):
            self.write(name, (verify_repo.ROOT / name).read_bytes())

    def owned_text_example(self):
        self.owned_text_library()
        project = "examples/typed-owned-text"
        for name in (project + "/oxid.toml", *OWNED_TEXT_PROJECTS[project], *OWNED_TEXT_DATA_SOURCES):
            self.write(name, (verify_repo.ROOT / name).read_bytes())
        return project

    def test_owned_text_example_adds_one_live_root_two_members_and_four_bound_rejections(self):
        self.owned_text_library()
        before_checks, before_entries, before_count = verify_repo.source_plan(discover(self.root), self.root)
        project = self.owned_text_example()
        checks, entries, count = verify_repo.source_plan(discover(self.root), self.root)
        self.assertEqual(verify_repo.owned_text_fixture_data_sources(self.root),
                         {self.root / name for name in OWNED_TEXT_DATA_SOURCES})
        self.assertEqual([record for record in checks if record[0] == self.root / project],
                         [(self.root / project, True)])
        self.assertEqual([record for record in checks if record[0] != self.root / project], before_checks)
        self.assertEqual(entries, before_entries + [self.root / project])
        self.assertEqual(count - before_count, 2)
        self.assertEqual(verify_repo.TYPED_MANIFEST_PROJECTS[project], OWNED_TEXT_PROJECTS[project])
        self.assertEqual(verify_repo.TYPED_TESTED_MANIFEST_PROJECTS.count(project), 1)
        self.assertNotIn(project, verify_repo.TYPED_CHECK_ONLY_MANIFEST_PROJECTS)
        self.assertFalse(any(path == self.root / name for path, _ in checks
                             for name in OWNED_TEXT_MEMBERS | set(OWNED_TEXT_DATA_SOURCES)))
        library = self.root / "packages/utf8_text"
        self.assertEqual([record for record in checks if record[0] == library], [(library, True)])
        self.assertNotIn(library, entries)
        neighbors = [self.write(project + "/tests/reject/unlisted.ox", b"unregistered rejection\n"),
                     self.write("examples/typed-owned-text-neighbor/main.ox", b"unregistered source\n")]
        checks, entries, count = verify_repo.source_plan(discover(self.root), self.root)
        for neighbor in neighbors:
            self.assertIn((neighbor, False), checks)
            self.assertNotIn(neighbor, entries)
        self.assertEqual([record for record in checks if record[0] not in neighbors + [self.root / project]],
                         before_checks)
        self.assertEqual(entries, before_entries + [self.root / project])
        self.assertEqual(count - before_count, 2)

    def test_owned_text_manifest_members_and_shared_dependency_must_exist(self):
        project = self.owned_text_example()
        for name in (project + "/oxid.toml", *OWNED_TEXT_PROJECTS[project],
                     "packages/utf8_text/oxid.toml", "packages/utf8_text/src/lib.ox"):
            path = self.root / name
            original = path.read_bytes()
            with self.subTest(source=name):
                path.unlink()
                self.assert_no_compiler("typed manifest application missing from discovery")
                path.write_bytes(original)

    def test_owned_text_required_manifest_inventory_cannot_disappear(self):
        self.assertEqual(verify_repo.owned_text_fixture_data_sources(self.root), set())
        with patch.object(verify_repo, "TYPED_MANIFEST_PROJECTS", OWNED_TEXT_PROJECTS):
            self.assertEqual(verify_repo.manifest_project_members(discover(self.root), self.root), (set(), []))
            with self.assertRaisesRegex(RuntimeError, "typed manifest application missing from discovery"):
                verify_repo.manifest_project_members(discover(self.root), self.root, required=True)

    def test_owned_text_data_requires_exact_body_identity_before_any_compiler(self):
        self.owned_text_example()
        for name in OWNED_TEXT_DATA_SOURCES:
            path = self.root / name
            original = path.read_bytes()
            with self.subTest(source=name, change="same-size"):
                path.write_bytes(bytes([original[0] ^ 1]) + original[1:])
                self.assert_no_compiler("owned-text fixture-data body identity mismatch")
                path.write_bytes(original)
            with self.subTest(source=name, change="missing"):
                path.unlink()
                self.assert_no_compiler("unreadable owned-text fixture-data input")
                path.write_bytes(original)

    def test_owned_text_data_missing_from_discovery_is_not_silently_excluded(self):
        self.owned_text_example()
        sources = discover(self.root)
        for name in OWNED_TEXT_DATA_SOURCES:
            with self.subTest(source=name), self.assertRaisesRegex(RuntimeError, "source-only fixture data missing from discovery"):
                verify_repo.source_plan([path for path in sources if path != self.root / name], self.root)

    def test_owned_text_data_registration_cannot_lose_add_duplicate_or_escape_a_path(self):
        self.owned_text_example()
        original = verify_repo.OWNED_TEXT_FIXTURE_DATA
        malformed = (original[:-1], original + (original[0],), original[:-1] + (original[0],),
                     (("examples/typed-owned-text/tests/reject/unlisted.ox", *original[0][1:]), *original[1:]),
                     (("../outside.ox", *original[0][1:]), *original[1:]),
                     ((original[0][0], True, original[0][2]), *original[1:]),
                     ((original[0][0], original[0][1], "bad"), *original[1:]))
        for registration in malformed:
            with self.subTest(registration=registration), patch.object(verify_repo, "OWNED_TEXT_FIXTURE_DATA", registration):
                self.assert_no_compiler("invalid exact owned-text fixture-data inventory")

    def test_owned_text_data_symlinks_are_not_authority_even_with_identical_bytes(self):
        self.owned_text_example()
        source = self.root / OWNED_TEXT_DATA_SOURCES[0]
        target = self.write("elsewhere.ox", source.read_bytes())
        source.unlink()
        try:
            source.symlink_to(target)
        except (OSError, NotImplementedError) as error:
            self.skipTest(f"symlinks unavailable: {error}")
        self.assert_no_compiler("symlink in owned-text fixture-data input")

    def test_owned_text_data_cannot_overlap_a_previous_family_or_typed_source(self):
        self.owned_text_example()
        with patch.object(verify_repo, "owned_text_fixture_data_sources", return_value={self.root / COPY_DATA_SOURCES[0]}):
            self.assert_no_compiler("owned-text DATA overlaps predecessor inventory")
        for attribute in ("TYPED_SOURCE_FILES", "TYPED_CHECK_ONLY_FILES", "RUNNABLE_PACKAGE_FILES"):
            with self.subTest(attribute=attribute), patch.object(
                    verify_repo, attribute, getattr(verify_repo, attribute) + (OWNED_TEXT_DATA_SOURCES[0],)):
                self.assert_no_compiler("source-only fixture data overlaps")

    def test_owned_text_manifest_members_cannot_escape_duplicate_or_shadow_the_library(self):
        project = self.owned_text_example()
        members = OWNED_TEXT_PROJECTS[project]
        for paths in (members + (members[0],), members + ("packages/utf8_text/src/lib.ox",),
                      members + (project + "/../elsewhere.ox",)):
            with self.subTest(paths=paths), patch.dict(verify_repo.TYPED_MANIFEST_PROJECTS, {project: paths}):
                with self.assertRaisesRegex(RuntimeError, "invalid typed manifest project inventory"):
                    verify_repo.manifest_project_members(discover(self.root), self.root)

    def test_owned_text_legacy_exclusions_are_exactly_the_two_members_and_four_rejections(self):
        self.owned_text_example()
        original = (verify_repo.ROOT / "oxid.toml").read_text()
        self.write("oxid.toml", original.encode())
        verify_repo.verify_test_fixture_registration(self.root)
        additions = sorted(OWNED_TEXT_MEMBERS | set(OWNED_TEXT_DATA_SOURCES))
        for name in additions:
            with self.subTest(name=name):
                needle = '"' + name + '" = true\n'
                self.assertEqual(original.count(needle), 1)
                for replacement in ("", needle.replace("true", "false")):
                    self.write("oxid.toml", original.replace(needle, replacement).encode())
                    self.assert_no_compiler("test fixture registration must exactly match")
        extra = '"examples/typed-owned-text/tests/reject/unlisted.ox" = true\n'
        self.write("oxid.toml", original.replace("[test-fixtures]\n", "[test-fixtures]\n" + extra).encode())
        self.assert_no_compiler("test fixture registration must exactly match")

    @unittest.skipUnless(shutil.which("git"), "Git is required for checkout conversion control")
    def test_owned_text_data_keeps_exact_bytes_when_other_sources_convert_to_crlf(self):
        with tempfile.TemporaryDirectory(prefix="oxid-owned-text-checkout-") as directory:
            root, checkout = Path(directory) / "index", Path(directory) / "checkout"
            root.mkdir()
            shutil.copy2(verify_repo.ROOT / ".gitattributes", root / ".gitattributes")
            for name in OWNED_TEXT_DATA_SOURCES:
                destination = root / name
                destination.parent.mkdir(parents=True, exist_ok=True)
                shutil.copy2(verify_repo.ROOT / name, destination)
            (root / "ordinary.ox").write_bytes(b"// ordinary source\n")

            def git(*args):
                return subprocess.run(["git", "-c", "core.autocrlf=true", "-c", "core.eol=crlf",
                                       "-c", "core.safecrlf=false", *args], cwd=root,
                                      check=True, text=True, capture_output=True)

            git("init", "--quiet")
            git("add", "--", ".gitattributes", "ordinary.ox", *OWNED_TEXT_DATA_SOURCES)
            git("checkout-index", "--all", "--force", "--prefix", checkout.as_posix() + "/")
            self.assertEqual((checkout / "ordinary.ox").read_bytes(), b"// ordinary source\r\n")
            self.assertEqual(verify_repo.owned_text_fixture_data_sources(checkout),
                             {checkout / name for name in OWNED_TEXT_DATA_SOURCES})
            for name in OWNED_TEXT_DATA_SOURCES:
                self.assertEqual((checkout / name).read_bytes(), (verify_repo.ROOT / name).read_bytes())

    def test_vector_data_is_authenticated_before_any_compiler_call(self):
        source = self.root / VECTOR_DATA_SOURCES[0]
        body = source.read_bytes()
        source.write_bytes(bytes([body[0] ^ 1]) + body[1:])
        self.assert_no_compiler("vector fixture-data body identity mismatch")
        source.write_bytes(body)
        manifest = self.root / verify_typed_vector_fixture_data.MANIFEST
        document = json.loads(manifest.read_bytes())
        document["cases"][0]["expected_result"] = 41
        manifest.write_text(json.dumps(document))
        self.assert_no_compiler("vector fixture-data manifest digest mismatch")

    def test_vector_missing_discovery_rejects_and_unlisted_neighbours_remain_legacy(self):
        source = self.root / VECTOR_DATA_SOURCES[0]
        with self.assertRaisesRegex(RuntimeError, "data missing from discovery"):
            verify_repo.source_plan([path for path in discover(self.root) if path != source], self.root)
        extras = [self.write(VECTOR_DATA / "accept/unlisted.ox", b"invalid candidate\n"),
                  self.write("tests/fixtures/typed_vectors_neighbour/main.ox", b"invalid candidate\n")]
        checks, entries, _ = verify_repo.source_plan(discover(self.root), self.root)
        for extra in extras:
            self.assertIn((extra, False), checks)
            self.assertNotIn(extra, entries)
        self.assertFalse(any(path == self.root / name for path, _ in checks for name in VECTOR_DATA_SOURCES))

    def test_vector_example_adds_one_typed_root_and_exactly_two_members(self):
        before_checks, before_entries, before_count = verify_repo.source_plan(discover(self.root), self.root)
        project = "examples/typed-vectors"
        shutil.copytree(verify_repo.ROOT / project, self.root / project)
        checks, entries, count = verify_repo.source_plan(discover(self.root), self.root)
        self.assertEqual([row for row in checks if row[0] == self.root / project], [(self.root / project, True)])
        self.assertEqual([row for row in checks if row[0] != self.root / project], before_checks)
        self.assertEqual(entries, before_entries + [self.root / project])
        self.assertEqual(count - before_count, len(GROWABLE_VECTOR_MEMBERS))
        self.assertEqual(verify_repo.TYPED_MANIFEST_PROJECTS[project],
                         (project + "/src/main.ox", project + "/tests/vectors.ox"))
        self.assertIn(project, verify_repo.TYPED_TESTED_MANIFEST_PROJECTS)
        self.assertNotIn(project, verify_repo.TYPED_CHECK_ONLY_MANIFEST_PROJECTS)
        extra = self.write(project + "/tests/unlisted.ox", b"invalid neighbour\n")
        checks, entries, count = verify_repo.source_plan(discover(self.root), self.root)
        self.assertIn((extra, False), checks)
        self.assertNotIn(extra, entries)
        self.assertEqual(count - before_count, len(GROWABLE_VECTOR_MEMBERS))

    def test_vector_example_missing_member_or_manifest_rejects_before_compiler(self):
        project = "examples/typed-vectors"
        shutil.copytree(verify_repo.ROOT / project, self.root / project)
        for relative in (project + "/oxid.toml", *GROWABLE_VECTOR_PROJECTS[project]):
            path = self.root / relative
            body = path.read_bytes()
            with self.subTest(missing=relative):
                path.unlink()
                self.assert_no_compiler("typed manifest application missing from discovery")
                path.write_bytes(body)

    def test_changed_source_even_same_size_fails_before_compiler(self):
        body = self.source.read_bytes()
        self.source.write_bytes(bytes([body[0] ^ 1]) + body[1:])
        self.assert_no_compiler("body identity mismatch")

    def test_changed_expectations_fail_before_compiler(self):
        (self.manifest.parent / "cases.json").write_bytes(b"{}\n")
        self.assert_no_compiler("body identity mismatch")

    def test_missing_source_fails_before_compiler(self):
        self.source.unlink()
        self.assert_no_compiler("missing or non-file")

    def test_missing_non_source_body_fails_before_compiler(self):
        (self.manifest.parent / "README.md").unlink()
        self.assert_no_compiler("missing or non-file")

    def test_missing_required_manifest_fails_before_compiler(self):
        self.manifest.unlink()
        self.assert_no_compiler("missing or non-file")

    def test_stale_manifest_fails_before_compiler(self):
        self.manifest.write_bytes(self.manifest.read_bytes() + b"\n")
        self.assert_no_compiler("manifest digest mismatch")

    def test_changed_supplement_fails_before_compiler(self):
        supplement = self.root / verify_fixture_data.SOURCE_DATA_MANIFESTS[1][0]
        (supplement.parent / "cases.json").write_bytes(b"{}\n")
        self.assert_no_compiler("body identity mismatch")

    def test_changed_typing_source_fails_before_compiler(self):
        typing = self.root / verify_fixture_data.SOURCE_DATA_MANIFESTS[2][0]
        source = typing.parent / "fixtures/guard-array-free/main.ox"
        body = source.read_bytes()
        source.write_bytes(bytes([body[0] ^ 1]) + body[1:])
        self.assert_no_compiler("body identity mismatch")

    def test_changed_typing_expectations_fail_before_compiler(self):
        typing = self.root / verify_fixture_data.SOURCE_DATA_MANIFESTS[2][0]
        (typing.parent / "positive-facts.json").write_bytes(b"{}\n")
        self.assert_no_compiler("body identity mismatch")

    def test_missing_typing_manifest_fails_before_compiler(self):
        (self.root / verify_fixture_data.SOURCE_DATA_MANIFESTS[2][0]).unlink()
        self.assert_no_compiler("missing or non-file")

    def test_unlisted_typing_source_remains_a_language_check(self):
        extra = self.write(DATA / "typing-contracts-v1/fixtures/unlisted.ox", b"invalid candidate\n")
        checks, entries, count = verify_repo.source_plan(discover(self.root), self.root)
        self.assert_stdin_addition(checks, entries, count, 8)
        self.assert_samples_use_root(checks, entries)
        self.assertIn((extra, False), checks)

    def test_changed_lowering_source_fails_before_compiler(self):
        lowering = self.root / verify_fixture_data.SOURCE_DATA_MANIFESTS[3][0]
        source = lowering.parent / "authority/checkpoint-01/fixtures/rhs-snapshot-success/main.ox"
        body = source.read_bytes()
        source.write_bytes(bytes([body[0] ^ 1]) + body[1:])
        self.assert_no_compiler("body identity mismatch")

    def test_changed_lowering_correction_fails_before_compiler(self):
        lowering = self.root / verify_fixture_data.SOURCE_DATA_MANIFESTS[3][0]
        (lowering.parent / "authority/checkpoint-01-correction-2/correction.json").write_bytes(b"{}\n")
        self.assert_no_compiler("body identity mismatch")

    def test_missing_lowering_manifest_fails_before_compiler(self):
        (self.root / verify_fixture_data.SOURCE_DATA_MANIFESTS[3][0]).unlink()
        self.assert_no_compiler("missing or non-file")

    def test_unlisted_lowering_source_remains_a_language_check(self):
        extra = self.write(DATA / "lowering-contracts-v1/unlisted.ox", b"invalid candidate\n")
        checks, entries, count = verify_repo.source_plan(discover(self.root), self.root)
        self.assert_stdin_addition(checks, entries, count, 8)
        self.assert_samples_use_root(checks, entries)
        self.assertIn((extra, False), checks)

    def test_missing_discovered_source_is_rejected(self):
        with self.assertRaisesRegex(RuntimeError, "data missing from discovery"):
            verify_repo.source_plan([p for p in discover(self.root) if p != self.source], self.root)

    def test_unlisted_sources_inside_and_outside_package_remain_legacy(self):
        extras = [self.write(DATA / "contracts-v2/fixtures/unlisted.ox", b"invalid candidate\n"),
                  self.write("fixtures/unrelated.ox", b"unrelated\n")]
        checks, entries, count = verify_repo.source_plan(discover(self.root), self.root)
        self.assert_stdin_addition(checks, entries, count, 9)
        self.assert_samples_use_root(checks, entries)
        for source in extras:
            self.assertIn((source, False), checks)

    def test_typed_inventory_overlap_fails_before_compiler(self):
        relative = self.source.relative_to(self.root).as_posix()
        with patch.object(verify_repo, "TYPED_SOURCE_FILES", verify_repo.TYPED_SOURCE_FILES + (relative,)):
            self.assert_no_compiler("overlaps")

    def test_check_only_inventory_overlap_fails_before_compiler(self):
        relative = self.source.relative_to(self.root).as_posix()
        with patch.object(verify_repo, "TYPED_CHECK_ONLY_FILES", verify_repo.TYPED_CHECK_ONLY_FILES + (relative,)):
            self.assert_no_compiler("overlaps")

    def test_missing_check_only_root_fails_before_compiler(self):
        (self.root / STDIN_ENTRY).unlink()
        self.assert_no_compiler("typed source fixture missing from discovery")

    def test_missing_stack_check_only_root_fails_before_compiler(self):
        (self.root / STACK_STDIN_ENTRY).unlink()
        self.assert_no_compiler("typed source fixture missing from discovery")

    def test_explicit_legacy_runnable_overlap_fails_before_compiler(self):
        relative = self.source.relative_to(self.root).as_posix()
        with patch.object(verify_repo, "RUNNABLE_PACKAGE_FILES", (relative,)):
            self.assert_no_compiler("overlaps")

    def test_globbed_legacy_runnable_overlap_fails_before_compiler(self):
        group = self.source.parent.relative_to(self.root).as_posix()
        with patch.object(verify_repo, "RUNNABLE_GROUPS", (group,)):
            self.assert_no_compiler("overlaps")

    def test_duplicate_manifest_registration_is_rejected(self):
        registrations = verify_fixture_data.SOURCE_DATA_MANIFESTS
        with patch.object(verify_fixture_data, "SOURCE_DATA_MANIFESTS", registrations + (registrations[0],)):
            self.assert_no_compiler("duplicate")

    def test_duplicate_json_keys_are_rejected(self):
        for raw in (b'{"files":{},"files":{}}', b'{"files":{"a.ox":{},"a.ox":{}}}'):
            with self.subTest(raw=raw), self.repinned(raw):
                self.assert_no_compiler("duplicate")

    def test_malformed_manifest_and_records_are_rejected(self):
        name = self.source.relative_to(self.manifest.parent).as_posix()
        record = self.document["files"][name]
        documents = [[], {}, {"files": []}, {"files": {}}, {"files": {name: []}},
                     {"files": {name: {"bytes": True, "sha256": record["sha256"]}}},
                     {"files": {name: {"bytes": -1, "sha256": record["sha256"]}}},
                     {"files": {name: {"bytes": record["bytes"], "sha256": "bad"}}},
                     {"files": {name: {**record, "unexpected": 1}}}]
        for document in documents:
            with self.subTest(document=document), self.repinned(json.dumps(document).encode()):
                self.assert_no_compiler("malformed")
        with self.repinned(b"{broken"):
            self.assert_no_compiler("unreadable")

    def test_path_escapes_and_noncanonical_paths_are_rejected(self):
        record = self.document["files"][self.source.relative_to(self.manifest.parent).as_posix()]
        paths = ("../escape.ox", "/absolute.ox", "a/../escape.ox", "./alias.ox", "a//alias.ox",
                 "C:/escape.ox", "a\\escape.ox", "")
        for path in paths:
            with self.subTest(path=path), self.repinned(json.dumps({"files": {path: record}}).encode()):
                self.assert_no_compiler("invalid fixture-data path")
        with patch.object(verify_fixture_data, "SOURCE_DATA_MANIFESTS", (("../outside.json", "0" * 64),)):
            self.assert_no_compiler("invalid fixture-data path")

    def test_manifest_cannot_register_itself(self):
        raw = json.dumps({"files": {"freeze-manifest.json": {"bytes": 0, "sha256": "0" * 64}}}).encode()
        with self.repinned(raw):
            self.assert_no_compiler("duplicate")

    def test_symlinked_body_is_rejected_even_with_matching_bytes(self):
        target = self.write("elsewhere.ox", self.source.read_bytes())
        self.source.unlink()
        try:
            self.source.symlink_to(target)
        except (OSError, NotImplementedError) as error:
            self.skipTest(f"symlinks unavailable: {error}")
        self.assert_no_compiler("symlink")


class TypedOverlayAdmissionTests(unittest.TestCase):
    def setUp(self):
        temporary = tempfile.TemporaryDirectory()
        self.addCleanup(temporary.cleanup)
        self.root = Path(temporary.name)
        shutil.copytree(verify_repo.ROOT / DATA, self.root / DATA)
        copy_u8_data(self.root)
        shutil.copytree(verify_repo.ROOT / BYTE_DATA, self.root / BYTE_DATA)
        shutil.copytree(verify_repo.ROOT / VECTOR_DATA, self.root / VECTOR_DATA)
        shutil.copytree(verify_repo.ROOT / COPY_DATA, self.root / COPY_DATA)
        copy_owned_record_vector_data(self.root)
        for name in OWNED_TEXT_DATA_SOURCES:
            destination = self.root / name
            destination.parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(verify_repo.ROOT / name, destination)
        self.assertEqual(verify_repo.owned_text_fixture_data_sources(self.root),
                         {self.root / name for name in OWNED_TEXT_DATA_SOURCES})
        members = set(verify_repo.TYPED_SOURCE_FILES + verify_repo.TYPED_CHECK_ONLY_FILES)
        members.update(name for project in verify_repo.TYPED_PROJECTS.values() for name in project)
        members.update(V2_OVERLAY_FILES)
        for name in members | {verify_repo.TYPED_OVERLAY_MANIFEST, "oxid.toml"}:
            path = self.root / name
            path.parent.mkdir(parents=True, exist_ok=True)
            shutil.copyfile(verify_repo.ROOT / name, path)
        self.manifest = self.root / verify_repo.TYPED_OVERLAY_MANIFEST
        self.document = json.loads(self.manifest.read_bytes())

    def assert_no_compiler(self, pattern):
        with contextlib.ExitStack() as stack:
            stack.enter_context(patch.object(verify_repo, "ROOT", self.root))
            stack.enter_context(patch.object(sys, "argv", ["verify_repo.py", sys.executable]))
            for name in ("verify_feature_status", "verify_versions", "verify_readmes", "verify_assets",
                         "verify_local_markdown_links"):
                stack.enter_context(patch.object(verify_repo, name))
            compiler = stack.enter_context(patch.object(verify_repo.subprocess, "run"))
            formatter = stack.enter_context(patch.object(verify_repo, "verify_typed_formatter"))
            with self.assertRaisesRegex(RuntimeError, pattern):
                verify_repo.main()
            compiler.assert_not_called()
            formatter.assert_not_called()

    def repinned(self, document):
        # Reach structural/closure validation behind the immutable production
        # identity barrier without changing any checked-in manifest or source.
        raw = json.dumps(document).encode()
        self.manifest.write_bytes(raw)
        return patch.object(verify_repo, "TYPED_OVERLAY_MANIFEST_SHA256", hashlib.sha256(raw).hexdigest())

    def test_manifest_is_required_even_if_entire_overlay_directory_is_absent(self):
        shutil.rmtree(self.manifest.parent)
        self.assert_no_compiler("missing or non-file typed overlay input")

    def test_missing_manifest_with_present_overlays_fails_before_compiler(self):
        self.manifest.unlink()
        self.assert_no_compiler("missing or non-file typed overlay input")

    def test_stale_manifest_fails_before_compiler(self):
        self.manifest.write_bytes(self.manifest.read_bytes() + b"\n")
        self.assert_no_compiler("typed overlay manifest digest mismatch")

    def test_changed_overlay_and_shared_module_fail_before_compiler(self):
        for name in ("source_buffer", "parser_atom"):
            path = self.root / self.document["sources"][name]["path"]
            original = path.read_bytes()
            with self.subTest(name=name):
                path.write_bytes(bytes([original[0] ^ 1]) + original[1:])
                self.assert_no_compiler("typed overlay source identity mismatch")
            path.write_bytes(original)

    def test_missing_overlay_and_shared_module_fail_before_compiler(self):
        for name in ("source_buffer", "parser_atom"):
            path = self.root / self.document["sources"][name]["path"]
            original = path.read_bytes()
            with self.subTest(name=name):
                path.unlink()
                self.assert_no_compiler("missing")
            path.write_bytes(original)

    def test_every_registered_source_must_be_discovered(self):
        sources = discover(self.root)
        for name in self.document["sources"]:
            excluded = self.root / self.document["sources"][name]["path"]
            with self.subTest(name=name), self.assertRaisesRegex(RuntimeError, "missing from discovery"):
                verify_repo.source_plan([source for source in sources if source != excluded], self.root)

    def test_unlisted_overlay_neighbor_remains_a_legacy_check(self):
        extra = self.manifest.parent / "unregistered.ox"
        extra.write_bytes(b"invalid candidate\n")
        checks, entries, count = verify_repo.source_plan(discover(self.root), self.root)
        self.assertIn((extra, False), checks)
        self.assertNotIn(extra, entries)
        self.assertIn((self.root / BYTE_PILOT, True), checks)
        self.assertIn(self.root / BYTE_PILOT, entries)
        library = self.root / PYTHON_LIBRARY_ENTRY
        self.assertEqual([row for row in checks if row[0] == library], [(library, True)])
        self.assertNotIn(library, entries)
        self.assertEqual(count - 1 - 1, 79)  # Explicit pilot and library additions.
        self.assertFalse(any(path == self.root / name for path, _ in checks for name in V2_OVERLAY_FILES))

    def test_overlay_cannot_also_be_a_standalone_typed_source_or_legacy_run(self):
        for attribute in ("TYPED_SOURCE_FILES", "TYPED_CHECK_ONLY_FILES", "RUNNABLE_PACKAGE_FILES"):
            with self.subTest(attribute=attribute), patch.object(
                    verify_repo, attribute, getattr(verify_repo, attribute) + (V2_OVERLAY_FILES[0],)):
                self.assert_no_compiler("typed overlay inventory overlaps")

    def test_missing_import_and_unused_registration_are_rejected(self):
        del self.document["sources"]["parser_atom"]
        with self.repinned(self.document):
            self.assert_no_compiler("typed overlay closure missing module: parser_atom")
        self.document = json.loads((verify_repo.ROOT / verify_repo.TYPED_OVERLAY_MANIFEST).read_bytes())
        original = verify_repo.ROOT / "fixtures/typed-lexer-samples/tape.ox"
        relative = original.relative_to(verify_repo.ROOT).as_posix()
        (self.root / relative).write_bytes(original.read_bytes())
        self.document["sources"]["tape"] = {"path": relative,
                                             "sha256": hashlib.sha256(original.read_bytes()).hexdigest()}
        with self.repinned(self.document):
            self.assert_no_compiler("typed overlay manifest has unused sources")

    def test_paths_cannot_escape_the_exact_module_source_directories(self):
        for relative in ("../source_buffer.ox", "/tmp/source_buffer.ox",
                         "fixtures/typed-frontend-v2/../typed-frontend-v2/source_buffer.ox",
                         "fixtures/typed-frontend-v2/source_buffer2.ox"):
            self.document["sources"]["source_buffer"]["path"] = relative
            with self.subTest(relative=relative), self.repinned(self.document):
                self.assert_no_compiler("invalid typed overlay source registration")

    def test_overlay_inventory_cannot_be_incomplete(self):
        del self.document["sources"]["source_buffer"]
        with self.repinned(self.document):
            self.assert_no_compiler("typed overlay inventory must match")

    def test_symlinked_source_is_rejected_with_matching_bytes(self):
        path = self.root / V2_OVERLAY_FILES[0]
        target = self.root / "elsewhere.ox"
        target.write_bytes(path.read_bytes())
        path.unlink()
        try:
            path.symlink_to(target)
        except (OSError, NotImplementedError) as error:
            self.skipTest(f"symlinks unavailable: {error}")
        self.assert_no_compiler("symlink in typed overlay input")


if __name__ == "__main__":
    unittest.main()
