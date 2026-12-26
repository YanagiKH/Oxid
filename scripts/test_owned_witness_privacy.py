"""Keep privacy-probe checkouts complete without expanding their probe scope."""
from pathlib import Path
import re
import tempfile
import unittest

import verify_owned_witness_privacy as privacy


ROOT = Path(__file__).resolve().parent.parent
ARRAY_TESTS = Path('src/frontend/oir/owned/source/array_types_tests.rs')


class PrivacyCheckoutTests(unittest.TestCase):
    def test_exact_array_compile_time_fixture_roster(self):
        references = re.findall(
            r'include_str!\(concat!\(env!\("CARGO_MANIFEST_DIR"\), "(/tests/fixtures/[^"\n]+)"\)\)',
            (ROOT / ARRAY_TESTS).read_text())
        expected = {name.removeprefix('/') for name in references}
        self.assertEqual(len(references), 47)
        self.assertEqual(len(expected), 42)
        self.assertEqual(list(privacy.ARRAY_COMPILE_TIME_FIXTURES), sorted(expected))
        self.assertEqual(sum('/contracts-v2/' in name for name in expected), 38)
        self.assertEqual(sum('/typing-contracts-v1/' in name for name in expected), 4)

    def test_exact_enum_compile_time_fixture_roster(self):
        self.assertEqual(privacy.ENUM_COMPILE_TIME_FIXTURES, (
            "tests/fixtures/bounded_enum_scanner/main.ox",
            "tests/fixtures/bounded_enum_scanner/scanner.ox",
        ))

    def test_exact_owned_record_vector_compile_time_fixture_roster(self):
        expected = ("scripts/owned_record_vector_acceptance/enum16.ox",)
        self.assertEqual(privacy.OWNED_RECORD_VECTOR_COMPILE_TIME_FIXTURES, expected)
        includer = ROOT / "src/frontend/oir/owned/source/owned_vector_source_resource_tests.rs"
        references = re.findall(r'include_str!\("([^"\n]+)"\)', includer.read_text())
        self.assertEqual(references, ["../../../../../" + expected[0]] * 2)
        self.assertEqual({(includer.parent / name).resolve() for name in references},
                         {ROOT / name for name in expected})
        self.assertFalse(set(expected) & set(privacy.COMPILE_TIME_FIXTURES))

    def test_exact_hir_compile_time_fixture_roster(self):
        stems = ('public', 'rich', 'scalar-arithmetic', 'scalar-assignment',
                 'scalar-boolean', 'scalar-comparison', 'scalar-loop', 'scalar-unit',
                 'synthetic-division', 'synthetic-overflow')
        expected = tuple(f'tests/fixtures/checked_hir_import/{stem}-{suffix}'
                         for stem in stems for suffix in ('source.txt', 'success.bin'))
        self.assertEqual(privacy.HIR_IMPORT_COMPILE_TIME_FIXTURES, expected)
        self.assertEqual(len(privacy.COMPILE_TIME_FIXTURES), 74)
        self.assertEqual(len(set(privacy.COMPILE_TIME_FIXTURES)), 74)

    def test_exact_owned_text_compile_time_fixture_roster(self):
        expected = ('packages/utf8_text/src/lib.ox',)
        self.assertEqual(privacy.OWNED_TEXT_COMPILE_TIME_FIXTURES, expected)
        includer = ROOT / 'src/frontend/oir/owned/source/owned_text_source_resource_tests.rs'
        references = re.findall(r'include_str!\("([^"\n]+)"\)', includer.read_text())
        self.assertEqual(references, ['../../../../../' + expected[0]])
        self.assertEqual({(includer.parent / name).resolve() for name in references},
                         {ROOT / name for name in expected})
        self.assertFalse(set(expected) & set(privacy.COMPILE_TIME_FIXTURES))
        self.assertFalse(set(expected) & set(privacy.OWNED_RECORD_VECTOR_COMPILE_TIME_FIXTURES))

    def test_exact_owned_parameter_compile_time_fixture_roster(self):
        expected = (
            'packages/owned_vec/src/lib.ox',
            'examples/owned-vector-results/src/main.ox',
        )
        self.assertEqual(privacy.OWNED_PARAMETER_COMPILE_TIME_FIXTURES, expected)
        includer = ROOT / 'src/frontend/oir/owned/source/owned_parameter_cases.rs'
        references = re.findall(r'include_str!\("([^"\n]+)"\)', includer.read_text())
        self.assertEqual(references, ['../../../../../' + name for name in expected])
        self.assertEqual({(includer.parent / name).resolve() for name in references},
                         {ROOT / name for name in expected})
        previous = (*privacy.COMPILE_TIME_FIXTURES,
                    *privacy.OWNED_RECORD_VECTOR_COMPILE_TIME_FIXTURES,
                    *privacy.OWNED_TEXT_COMPILE_TIME_FIXTURES)
        self.assertFalse(set(expected) & set(previous))

    def test_exact_v2_compile_time_fixture_roster(self):
        expected = (
            "tests/fixtures/checked_hir_import_v2/source-255.txt",
            "tests/fixtures/checked_hir_import_v2/success-255.bin",
        )
        self.assertEqual(privacy.HIR_IMPORT_V2_COMPILE_TIME_FIXTURES, expected)
        includer = ROOT / "src/frontend/oir/source/hir_import/emit_resource_tests.rs"
        references = re.findall(r'"(/tests/fixtures/checked_hir_import_v2/[^"\n]+)"', includer.read_text())
        self.assertEqual(tuple(name.lstrip('/') for name in references), expected)
        self.assertEqual(len((ROOT / expected[0]).read_bytes()), 255)
        self.assertEqual(len((ROOT / expected[1]).read_bytes()), 2607)

    def test_exact_producer_diagnostic_compile_time_fixture_roster(self):
        expected = tuple(f"tests/fixtures/producer_diagnostic/{stem}{suffix}"
                         for stem in ("duplicate", "end255", "multiple", "unknown-type")
                         for suffix in ("-source.txt", ".bin"))
        self.assertEqual(privacy.PRODUCER_DIAGNOSTIC_COMPILE_TIME_FIXTURES, expected)
        includer = ROOT / "src/frontend/oir/source/hir_import/producer_diagnostic/tests.rs"
        references = re.findall(r'"(/tests/fixtures/producer_diagnostic/[^"\n]+)"', includer.read_text())
        self.assertEqual(set(name.lstrip('/') for name in references), set(expected))
        self.assertEqual(len(references), 8)
        for name in expected:
            self.assertEqual((ROOT / name).stat().st_size if name.endswith('.bin') else len((ROOT / name).read_bytes()),
                             1575 if name.endswith('.bin') else {"duplicate":31, "end255":255, "multiple":48, "unknown-type":35}[Path(name).name.removesuffix('-source.txt')])

    def test_exact_u8_boundary_include_successor_membership(self):
        includer = ROOT / "src/frontend/oir/source/hir_import/u8_resource_successor.rs"
        references = re.findall(r'include_str!\(\s*concat!\(\s*env!\("CARGO_MANIFEST_DIR"\),\s*"([^"\n]+)"\s*\)\s*\)', includer.read_text())
        expected = [
            "tests/fixtures/checked_hir_import/rich-source.txt",
            "tests/fixtures/checked_hir_import_v2/source-255.txt",
        ]
        self.assertEqual([name.lstrip('/') for name in references], expected)
        self.assertEqual(len(re.findall(r'include(?:_str|_bytes)?!\(', includer.read_text())), 2)
        for name in expected:
            self.assertIn(name, privacy.COMPILE_TIME_FIXTURES)

    def test_materialized_checkout_has_exact_fixture_bytes_and_all_includes(self):
        with tempfile.TemporaryDirectory() as directory:
            checkout = Path(directory) / 'checkout'
            privacy.materialize_checkout(ROOT, checkout)
            actual = {path.relative_to(checkout).as_posix()
                      for path in (checkout / 'tests').rglob('*') if path.is_file()}
            self.assertEqual(actual, set(privacy.COMPILE_TIME_FIXTURES))
            self.assertFalse((checkout / 'tests/native_library.rs').exists())
            external = {path.relative_to(checkout).as_posix()
                        for path in (checkout / 'scripts').rglob('*') if path.is_file()}
            self.assertEqual(external, set(privacy.OWNED_RECORD_VECTOR_COMPILE_TIME_FIXTURES))
            text_sources = {path.relative_to(checkout).as_posix()
                            for path in (checkout / 'packages').rglob('*') if path.is_file()}
            self.assertEqual(text_sources, set(privacy.OWNED_TEXT_COMPILE_TIME_FIXTURES)
                             | {'packages/owned_vec/src/lib.ox'})
            examples = {path.relative_to(checkout).as_posix()
                        for path in (checkout / 'examples').rglob('*') if path.is_file()}
            self.assertEqual(examples, {'examples/owned-vector-results/src/main.ox'})
            self.assertFalse((checkout / 'packages/owned_vec/oxid.toml').exists())
            self.assertFalse((checkout / 'examples/owned-vector-results/oxid.toml').exists())
            for name in actual | external | text_sources | examples:
                self.assertEqual((checkout / name).read_bytes(), (ROOT / name).read_bytes())
            empty = checkout / 'tests/fixtures/fixed_array_source_unit3/typing-contracts-v1/fixtures/guard-empty/main.ox'
            self.assertEqual(empty.read_bytes(), b'')

            count = 0
            for source in (checkout / 'src').rglob('*.rs'):
                text = source.read_text()
                literal = re.findall(r'include(?:_str|_bytes)?!\(\s*"([^"\n]+)"\s*\)', text)
                rooted = re.findall(
                    r'include(?:_str|_bytes)?!\(\s*concat!\(\s*env!\("CARGO_MANIFEST_DIR"\),\s*"([^"\n]+)"\s*\)\s*\)',
                    text)
                dynamic = re.findall(
                    r'include(?:_str|_bytes)?!\(\s*concat!\(\s*env!\("CARGO_MANIFEST_DIR"\),\s*"(/tests/fixtures/checked_hir_import/(?:scalar-)?)",\s*\$name,\s*"(-source\.txt|-success\.bin)"\s*\)\s*\)',
                    text)
                generated = re.findall(r'include_bytes!\(concat!\(env!\("OUT_DIR"\), "/float_format\.a"\)\)', text)
                self.assertEqual(len(generated), 1 if source.relative_to(checkout).as_posix() == 'src/frontend/native.rs' else 0)
                if generated:
                    self.assertEqual((checkout / 'native/float_format.rs').read_bytes(), (ROOT / 'native/float_format.rs').read_bytes())
                    self.assertIn('native/float_format.rs', (checkout / 'build.rs').read_text())
                    self.assertIn('float_format.a', (checkout / 'build.rs').read_text())
                self.assertEqual(len(literal) + len(rooted) + len(dynamic) + len(generated),
                                 len(re.findall(r'include(?:_str|_bytes)?!\(', text)), source)
                for name, base in [(name, source.parent) for name in literal] + [(name.lstrip('/'), checkout) for name in rooted]:
                    target = (base / name).resolve()
                    self.assertTrue(target.is_relative_to(checkout))
                    self.assertTrue(target.is_file(), target)
                # Only the two existing closed import macro shapes are allowed.
                # Check literal call sites against the explicit copied roster;
                # no directory expansion or compiler-derived fact generator.
                for prefix, suffix in dynamic:
                    macro = 'scalar_fixture' if prefix.endswith('scalar-') else '(?:capture|fixture)'
                    names = re.findall(macro + r'!\(\s*"([^"\n]+)"', text)
                    self.assertTrue(names, source)
                    for name in names:
                        relative = prefix.lstrip('/') + name + suffix
                        self.assertIn(relative, privacy.HIR_IMPORT_COMPILE_TIME_FIXTURES)
                        self.assertTrue((checkout / relative).is_file(), relative)
                count += len(literal) + len(rooted) + len(dynamic) + len(generated)
            # 61 predecessor includes, 60 original import includes/macro
            # definitions, two v2 endpoints and ten diagnostic-test include sites.
            # Real cfg(test)
            # compilation checks their expansion without expanding probe scope.
            predecessor_include_sites = 133
            # RFC0030's importer work-bound controls read these existing frozen
            # sources independently; no new fixture or dynamic include shape.
            u8_boundary_source_reads = 2  # rich-source.txt and source-255.txt
            byte_buffer_runtime_reads = 3  # runtime adapter, implementation and header
            native_files = ("experimental_files.c", "experimental_tcp.c", "experimental_tls.c",
                            "experimental_connect.c",
                            "experimental_sqlite.c", "experimental_child.c", "function_profile.c")
            native_file_runtime_reads = len(native_files)
            native_driver = (checkout / "src/frontend/native.rs").read_text()
            for name in native_files:
                self.assertEqual(native_driver.count(f'include_str!("../../native/{name}")'), 1)
                self.assertEqual((checkout / "native" / name).read_bytes(),
                                 (ROOT / "native" / name).read_bytes())
            program_argument_runtime_reads = 1  # experimental_arguments.c
            termination_runtime_reads = 1  # typed_termination.c
            self.assertEqual((checkout / 'native/typed_termination.c').read_bytes(),
                             (ROOT / 'native/typed_termination.c').read_bytes())
            integer128_runtime_reads = 1  # typed_integer128.c
            self.assertEqual((checkout / 'native/typed_integer128.c').read_bytes(),
                             (ROOT / 'native/typed_integer128.c').read_bytes())
            # The float adapter embeds one C source and its generated no_std archive.
            float_runtime_inputs = 2
            character_runtime_inputs = 1
            vector_runtime_inputs = 3
            for name in ("typed_vector.c", "experimental_vector.c", "experimental_vector.h"):
                self.assertEqual((checkout / "native" / name).read_bytes(),
                                 (ROOT / "native" / name).read_bytes())
            owned_record_runtime_inputs = 2
            owned_vector_runtime_inputs = 2
            element_borrow_test = Path("native/owned_record_element_borrow_test.c")
            self.assertEqual((checkout / element_borrow_test).read_bytes(),
                             (ROOT / element_borrow_test).read_bytes())
            element_borrow_test_reads = 1
            for name in ("experimental_owned_record.c", "experimental_owned_record.h",
                         "experimental_owned_vector.c", "experimental_owned_vector.h"):
                self.assertEqual((checkout / "native" / name).read_bytes(),
                                 (ROOT / "native" / name).read_bytes())
            # Two literal include sites share the one explicitly copied source.
            owned_vector_fixture_reads = 2
            owned_text_fixture_reads = 1
            owned_parameter_fixture_reads = 2
            self.assertEqual((checkout / "native/typed_character.c").read_bytes(),
                             (ROOT / "native/typed_character.c").read_bytes())
            # The portable bootstrap test writes the same two sources that
            # the compiler embeds as strings into an isolated project.
            bootstrap_inputs = ("compiler/main.ox", "stdlib/frontend/bytecode.ox")
            entry = (checkout / "src/main.rs").read_text()
            for name in bootstrap_inputs:
                self.assertEqual(entry.count(f'include_bytes!("../{name}")'), 1)
                self.assertEqual(entry.count(f'include_str!("../{name}")'), 1)
                self.assertEqual((checkout / name).read_bytes(), (ROOT / name).read_bytes())
            self.assertEqual(count, vector_runtime_inputs + character_runtime_inputs + float_runtime_inputs + predecessor_include_sites + u8_boundary_source_reads
                             + byte_buffer_runtime_reads + native_file_runtime_reads
                             + program_argument_runtime_reads + integer128_runtime_reads
                             + termination_runtime_reads
                             + owned_record_runtime_inputs + owned_vector_runtime_inputs
                             + owned_vector_fixture_reads + owned_text_fixture_reads
                             + owned_parameter_fixture_reads + element_borrow_test_reads
                             + len(bootstrap_inputs))

    def test_missing_required_fixture_fails_materialization(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory) / 'source'
            root.mkdir()
            for name in ('Cargo.toml', 'Cargo.lock', 'build.rs'):
                (root / name).write_bytes(b'')
            for name in ('src', 'native', 'compiler', 'stdlib', 'rfcs', 'fixtures'):
                (root / name).mkdir()
            with self.assertRaises(FileNotFoundError):
                privacy.materialize_checkout(root, Path(directory) / 'checkout')

    def test_missing_owned_record_vector_fixture_fails_materialization(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory) / 'source'
            root.mkdir()
            for name in ('Cargo.toml', 'Cargo.lock', 'build.rs'):
                (root / name).write_bytes(b'')
            for name in ('src', 'native', 'compiler', 'stdlib', 'rfcs', 'fixtures'):
                (root / name).mkdir()
            for name in privacy.COMPILE_TIME_FIXTURES:
                fixture = root / name
                fixture.parent.mkdir(parents=True, exist_ok=True)
                fixture.write_bytes(b'fixture')
            with self.assertRaises(FileNotFoundError) as error:
                privacy.materialize_checkout(root, Path(directory) / 'checkout')
            self.assertEqual(Path(error.exception.filename),
                             root / 'scripts/owned_record_vector_acceptance/enum16.ox')

    def test_missing_owned_text_fixture_fails_materialization(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory) / 'source'
            root.mkdir()
            for name in ('Cargo.toml', 'Cargo.lock', 'build.rs'):
                (root / name).write_bytes(b'')
            for name in ('src', 'native', 'compiler', 'stdlib', 'rfcs', 'fixtures'):
                (root / name).mkdir()
            for name in (*privacy.COMPILE_TIME_FIXTURES,
                         *privacy.OWNED_RECORD_VECTOR_COMPILE_TIME_FIXTURES):
                fixture = root / name
                fixture.parent.mkdir(parents=True, exist_ok=True)
                fixture.write_bytes(b'fixture')
            with self.assertRaises(FileNotFoundError) as error:
                privacy.materialize_checkout(root, Path(directory) / 'checkout')
            self.assertEqual(Path(error.exception.filename), root / 'packages/utf8_text/src/lib.ox')

    def test_either_missing_owned_parameter_asset_fails_materialization(self):
        for missing in privacy.OWNED_PARAMETER_COMPILE_TIME_FIXTURES:
            with self.subTest(missing=missing), tempfile.TemporaryDirectory() as directory:
                root = Path(directory) / 'source'
                root.mkdir()
                for name in ('Cargo.toml', 'Cargo.lock', 'build.rs'):
                    (root / name).write_bytes(b'')
                for name in ('src', 'native', 'compiler', 'stdlib', 'rfcs', 'fixtures'):
                    (root / name).mkdir()
                for name in (*privacy.COMPILE_TIME_FIXTURES,
                             *privacy.OWNED_RECORD_VECTOR_COMPILE_TIME_FIXTURES,
                             *privacy.OWNED_TEXT_COMPILE_TIME_FIXTURES,
                             *privacy.OWNED_PARAMETER_COMPILE_TIME_FIXTURES):
                    if name == missing:
                        continue
                    fixture = root / name
                    fixture.parent.mkdir(parents=True, exist_ok=True)
                    fixture.write_bytes(b'fixture')
                with self.assertRaises(FileNotFoundError) as error:
                    privacy.materialize_checkout(root, Path(directory) / 'checkout')
                self.assertEqual(Path(error.exception.filename), root / missing)


if __name__ == '__main__':
    unittest.main()
