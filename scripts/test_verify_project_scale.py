"""Check the generated project and failure paths without a native toolchain."""
import io
import json
from pathlib import Path
import re
import tempfile
import unittest

import verify_project_scale as scale


class ProjectScaleTests(unittest.TestCase):
    def test_all_prices_and_the_single_edit(self):
        with tempfile.TemporaryDirectory() as temp:
            root = Path(temp)
            scale.generate(root)
            before = scale.inventory(root)
            self.assertEqual((before["modules"], before["lines"], before["functions"]),
                             (89, 105432, 969))
            self.assertEqual(len(before["inputs"]), 90)
            prices = []
            for zone in range(88):
                program = (root / f"zone_{zone}.ox").read_text(encoding="utf-8")
                entries = re.findall(r"if weight <= (\d+) \{\s+return (\d+);", program)
                self.assertEqual([int(weight) for weight, _ in entries], list(range(38)) * 10)
                self.assertEqual(program.count("return 0;"), 10)
                prices.extend(int(price) for _, price in entries)
            self.assertEqual(len(set(prices)), 33_440)
            self.assertEqual(sum(prices), scale.RESULT)
            path = root / scale.MODULE
            source = path.read_text(encoding="utf-8")
            self.assertEqual(source.splitlines()[745].strip(), "return 56959;")
            revised = scale.revise(source)
            self.assertEqual(revised.splitlines()[746].strip(), "return price + 1;")
            path.write_text(revised, encoding="utf-8")
            after = scale.inventory(root)
            self.assertEqual([key for key, value in before["inputs"].items()
                              if after["inputs"][key] != value], [scale.MODULE])
            self.assertEqual(after["lines"], before["lines"] + 1)
            for wrong in ("", source * 2, revised):
                with self.assertRaises(ValueError):
                    scale.revise(wrong)

    def test_debugger_must_see_the_edited_source_and_locals(self):
        log = """Breakpoint 1, route_6 () at ./zone_87.ox:747
#0  route_6 () at ./zone_87.ox:747
#1  0x21 in total (weight=11) at ./zone_87.ox:1192
#2  0x22 in main () at ./main.ox:178
weight = 11
price = 56959
[Inferior 1 (process 123) exited normally]
"""
        scale.check_debug(log, 747, True)
        scale.check_debug(log.replace("747", "746").replace("price = 56959", ""), 746, False)
        for old, new in (("747", "746"), ("747", "7470"), ("zone_87.ox", "zone_7.ox"),
                         ("route_6", "route_60"), ("total", "subtotal"), ("main", "start"),
                         ("weight = 11", "weight = 111"), ("price = 56959", "price = 0"),
                         ("exited normally", "exited with code 1")):
            with self.subTest(old=old), self.assertRaises(ValueError):
                scale.check_debug(log.replace(old, new), 747, True)

    def test_session_requires_success_and_exact_cache_counts(self):
        fields = ("parsed_modules", "reused_modules", "reused_graphs", "reused_functions")
        for action, counts in (("initial", (89, 0, 0, 0)), ("unchanged", (0, 89, 1, 0)),
                               ("edit", (1, 88, 0, 968)), ("restore", (1, 88, 0, 968))):
            row = dict(kind="build-session", success=True, **dict(zip(fields, counts)))
            stream = io.StringIO('{"kind":"artifact"}\n' + json.dumps(row))
            self.assertEqual(scale.read_session(stream, action), row)
            for key in fields:
                for wrong in (row[key] + 1, bool(row[key]), None):
                    with self.subTest(action=action, key=key), self.assertRaises(ValueError):
                        scale.read_session([json.dumps({**row, key: wrong})], action)
            for bad in ([], [json.dumps(dict(row, success=False))],
                        ['{"kind":"diagnostic"}', json.dumps(row)]):
                with self.assertRaises(ValueError):
                    scale.read_session(bad, action)


if __name__ == "__main__":
    unittest.main()
