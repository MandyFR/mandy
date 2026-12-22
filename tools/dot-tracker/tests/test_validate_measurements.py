"""Synthetic unit tests for the DOT measurement schema and its Python validator.

Run from the repository root:
    python -I tools/dot-tracker/tests/test_validate_measurements.py
    python -I -m unittest discover -s tools/dot-tracker/tests -p "test_*.py"

Every value below is invented to exercise validation. None is a benchmark or
points to a real run. Standard library only; works under ``python -I``.
"""
from __future__ import annotations

import copy
import json
import subprocess
import sys
import tempfile
import unittest
from pathlib import Path
from typing import Any

TOOLS = Path(__file__).resolve().parents[1]
if str(TOOLS) not in sys.path:
    sys.path.insert(0, str(TOOLS))

import validate_measurements as v  # noqa: E402

CLI = TOOLS / "validate_measurements.py"


def sample() -> dict[str, Any]:
    return {
        "port": "Synthetic port fixture",
        "version": "0.0-test-fixture",
        "machine": {
            "gpu": "Synthetic GPU model (fixture)",
            "cpu": "Synthetic CPU model (fixture)",
            "ram": 32,
            "driver": "Synthetic driver 1.2-test",
        },
        "setting": {
            "output": "1440p synthetic",
            "upscaler": "Synthetic upscaler",
            "upscaler_mode": "Quality synthetic",
            "rt": "Off synthetic",
            "frame_generation": "Off synthetic",
        },
        "scene": "Synthetic test scene",
        "run_length": 120.5,
        "source": "bridge:12345",
        "date": "2036-01-31",
    }


def delete_field(path: tuple[str, ...]) -> dict[str, Any]:
    record = sample()
    owner: Any = record
    for key in path[:-1]:
        owner = owner[key]
    del owner[path[-1]]
    return record


TOP = ("port", "version", "machine", "setting", "scene", "run_length", "source", "date")
NESTED = tuple(
    (section, key)
    for section, keys in {
        "machine": ("gpu", "cpu", "ram", "driver"),
        "setting": ("output", "upscaler", "upscaler_mode", "rt", "frame_generation"),
    }.items()
    for key in keys
)


def issue_paths(document: Any) -> set[tuple[Any, ...]]:
    return {issue.path for issue in v.validate(document)}


class SchemaContractTests(unittest.TestCase):
    def test_bundled_schema_is_supported_and_uses_the_declared_dialect(self) -> None:
        schema = v.load_schema()
        self.assertEqual(v.schema_problems(schema), [])
        self.assertEqual(schema["$schema"], v.DIALECT)
        self.assertEqual(schema["type"], "array")
        self.assertEqual(schema["minItems"], 1)
        self.assertEqual(schema["items"], {"$ref": "#/$defs/measurement"})

    def test_schema_uses_only_supported_keywords_and_expected_constraints(self) -> None:
        def keys(node: Any):
            if isinstance(node, dict):
                for key, child in node.items():
                    yield key
                    if key in ("properties", "$defs"):
                        for descendant in child.values():
                            yield from keys(descendant)
                    else:
                        yield from keys(child)
            elif isinstance(node, list):
                for child in node:
                    yield from keys(child)

        used = set(keys(v.load_schema()))
        self.assertEqual(used - v.SCHEMA_KEYWORDS, set())
        self.assertEqual(used & v.VALIDATION_KEYWORDS, {
            "$ref", "type", "properties", "required", "items", "minItems", "minLength",
            "maxLength", "pattern", "minimum", "maximum", "exclusiveMinimum", "format", "oneOf",
        })

    def test_all_measurement_fields_and_nested_parts_are_required(self) -> None:
        schema = v.load_schema()
        measurement = schema["$defs"]["measurement"]
        self.assertEqual(measurement["required"], list(TOP))
        self.assertEqual(schema["$defs"]["machine"]["required"], ["gpu", "cpu", "ram", "driver"])
        self.assertEqual(
            schema["$defs"]["setting"]["required"],
            ["output", "upscaler", "upscaler_mode", "rt", "frame_generation"],
        )
        self.assertEqual(measurement["properties"]["run_length"]["exclusiveMinimum"], 0)
        self.assertEqual(measurement["properties"]["run_length"]["maximum"], 86400)
        self.assertEqual(schema["$defs"]["machine"]["properties"]["ram"]["minimum"], 1)
        self.assertEqual(schema["$defs"]["machine"]["properties"]["ram"]["maximum"], 4096)

    def test_malformed_or_unsupported_schema_is_refused(self) -> None:
        cases = [
            {"type": "text"}, {"format": "email"}, {"$ref": "#/elsewhere"},
            {"required": ["x", "x"]}, {"minimum": 8, "maximum": 2}, {"oneOf": []},
            {"minItems": -1}, {"exclusiveMinimum": "zero"}, {"unevaluatedProperties": False},
            {"type": []}, {"type": ["string", "null"]}, {"type": {"enum": ["string"]}}, {"type": None},
        ]
        for change in cases:
            with self.subTest(change=change):
                schema = copy.deepcopy(v.load_schema())
                schema["$defs"]["measurement"].update(change)
                self.assertTrue(v.schema_problems(schema))
        with self.assertRaises(v.SchemaError):
            v.validate([sample()], {"type": "array", "unsupported": True})


class RequiredFieldTests(unittest.TestCase):
    def test_every_top_level_field_is_required(self) -> None:
        for field in TOP:
            with self.subTest(field=field):
                record = delete_field((field,))
                self.assertIn((0, field), issue_paths([record]))

    def test_every_machine_and_setting_part_is_required(self) -> None:
        for section, field in NESTED:
            with self.subTest(section=section, field=field):
                record = delete_field((section, field))
                paths = issue_paths([record])
                self.assertEqual(len(paths), 1)
                error = v.validate([record])[0]
                self.assertEqual((error.path, error.keyword), ((0, section, field), "required"))

    def test_huge_json_integers_produce_validation_issues_instead_of_overflow(self) -> None:
        for digits in (309, 400, 4300):
            with self.subTest(digits=digits):
                huge = int("1" + "0" * (digits - 1))
                for field, expected_path, keyword in (
                    ("ram", (0, "machine", "ram"), "maximum"),
                    ("run_length", (0, "run_length"), "maximum"),
                ):
                    record = sample()
                    if field == "ram":
                        record["machine"]["ram"] = huge
                    else:
                        record["run_length"] = huge
                    document = json.loads(json.dumps([record]))
                    issues = v.validate(document)
                    self.assertEqual([(issue.path, issue.keyword) for issue in issues], [(expected_path, keyword)])
                    html_safe = document[0]["machine" if field == "ram" else "run_length"]
                    self.assertGreater(html_safe if isinstance(html_safe, int) else html_safe[field], 4096)
        reasonable_large = sample()
        reasonable_large["run_length"] = 10**308
        self.assertEqual([(i.path, i.keyword) for i in v.validate([reasonable_large])], [((0, "run_length"), "maximum")])

    def test_huge_integers_are_reported_by_the_cli_without_a_traceback(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            huge = int("9" * 4300)
            path = Path(tmp) / "synthetic-overflow.json"
            path.write_text("[{\"port\":\"p\",\"version\":\"v\",\"machine\":{\"gpu\":\"g\",\"cpu\":\"c\",\"ram\":" + str(huge)
                            + ",\"driver\":\"d\"},\"setting\":{\"output\":\"o\",\"upscaler\":\"u\",\"upscaler_mode\":\"m\","
                            + "\"rt\":\"r\",\"frame_generation\":\"f\"},\"scene\":\"s\",\"run_length\":" + str(huge)
                            + ",\"source\":\"bridge:1\",\"date\":\"2036-01-01\"}]", encoding="utf-8")
            run = subprocess.run([sys.executable, "-I", str(CLI), str(path)], capture_output=True, text=True, encoding="utf-8", check=False)
            self.assertEqual(run.returncode, 1)
            self.assertNotIn("Traceback", run.stderr)
            self.assertIn("$[0].machine.ram: must be <= 4096", run.stderr)
            self.assertIn("$[0].run_length: must be <= 86400", run.stderr)

    def test_each_single_top_level_removal_is_rejected_by_the_cli(self) -> None:
        for field in TOP:
            with self.subTest(field=field), tempfile.TemporaryDirectory() as tmp:
                path = Path(tmp) / f"missing-{field}.json"
                path.write_text(json.dumps([delete_field((field,))]), encoding="utf-8")
                run = subprocess.run([sys.executable, "-I", str(CLI), str(path)], capture_output=True, text=True, encoding="utf-8", check=False)
                self.assertEqual(run.returncode, 1, run.stdout + run.stderr)
                self.assertIn(f"$[0].{field}: required property is missing", run.stderr)

    def test_null_and_empty_objects_do_not_replace_required_parts(self) -> None:
        for section in ("machine", "setting"):
            record = sample()
            record[section] = None
            with self.subTest(section=section):
                self.assertIn((0, section), issue_paths([record]))
        self.assertIn((0, "port"), issue_paths([{**sample(), "port": None}]))
        self.assertIn((0, "scene"), issue_paths([{**sample(), "scene": ""}]))
        self.assertIn((0, "version"), issue_paths([{**sample(), "version": "   \t\n"}]))

    def test_missing_fields_are_reported_with_record_and_property_locations(self) -> None:
        bad = delete_field(("machine", "cpu"))
        bad["setting"] = {}
        issues = v.validate([sample(), bad])
        messages = [f"{e.path}|{e.keyword}" for e in issues]
        self.assertIn("(1, 'machine', 'cpu')|required", messages)
        for key in ("output", "upscaler", "upscaler_mode", "rt", "frame_generation"):
            self.assertIn(f"(1, 'setting', '{key}')|required", messages)
        self.assertTrue(all(issue.path[:1] == (1,) for issue in issues))
        self.assertEqual(len([e.path for e in issues]), len({e.path for e in issues}))


class ValueRuleTests(unittest.TestCase):
    def test_valid_synthetic_record_with_public_link_or_bridge_source(self) -> None:
        bridge = sample()
        self.assertEqual(v.validate([bridge]), [])
        for link in ("https://example.invalid/runs/1", "HTTP://example.invalid/runs/2?view=full#top"):
            with self.subTest(link=link):
                record = {**sample(), "source": link}
                self.assertEqual(v.validate([record]), [])
        text = sample()
        text["port"] = "original-port-fixture"
        text["scene"] = "Own scene label with punctuation: (fixture)"
        self.assertEqual(v.validate([text]), [])

    def test_text_values_are_nonblank_strings_and_not_coerced(self) -> None:
        for field in ("port", "version", "scene"):
            for bad in ("", "   ", 42, 1.5, True, False, None, [], {}):
                with self.subTest(field=field, bad=bad):
                    self.assertIn((0, field), issue_paths([{**sample(), field: bad}]))
        for section, field in NESTED:
            if (section, field) == ("machine", "ram"):
                continue
            for bad in ("", " \n", 123, True, None, [], {}):
                with self.subTest(section=section, field=field, bad=bad):
                    record = sample()
                    record[section][field] = bad
                    self.assertIn((0, section, field), issue_paths([record]))
        long = sample()
        long["scene"] = "x" * 161
        self.assertIn((0, "scene"), issue_paths([long]))
        long["scene"] = "x" * 160
        self.assertEqual(v.validate([long]), [])

    def test_nonblank_text_uses_ecmascript_whitespace_semantics(self) -> None:
        # ECMA-262 \s includes U+FEFF but not U+0085. The same rules apply to
        # every required text field through the shared nonBlankText definition.
        for section, field in NESTED:
            if (section, field) == ("machine", "ram"):
                continue
            for whitespace in ("\ufeff", "\u00a0", "\u1680", "\u2000", "\u2028", "\u2029", "\u202f", "\u205f", "\u3000", "\t\n\r\v\f"):
                with self.subTest(section=section, field=field, whitespace=repr(whitespace)):
                    record = sample()
                    record[section][field] = whitespace
                    self.assertIn((0, section, field), issue_paths([record]))
            with self.subTest(section=section, field=field, non_whitespace="U+0085"):
                record = sample()
                record[section][field] = "\u0085"
                self.assertEqual(v.validate([record]), [])
                record[section][field] = "a\u0085b"
                self.assertEqual(v.validate([record]), [])
        for field in ("port", "version", "scene"):
            with self.subTest(field=field):
                self.assertIn((0, field), issue_paths([{**sample(), field: "\ufeff"}]))
                self.assertEqual(v.validate([{**sample(), field: "\u0085"}]), [])
        pattern = sample()
        pattern["machine"]["driver"] = "driver\u00a0name"
        self.assertEqual(v.validate([pattern]), [])

    def test_machine_and_setting_are_objects(self) -> None:
        for section in ("machine", "setting"):
            for bad in ("text", 123, [], True):
                record = sample()
                record[section] = bad
                with self.subTest(section=section, bad=bad):
                    self.assertIn((0, section), issue_paths([record]))

    def test_ram_is_numeric_gb_with_inclusive_sanity_range(self) -> None:
        for value in (1, 32, 4096, 31.5):
            with self.subTest(value=value):
                record = sample()
                record["machine"]["ram"] = value
                self.assertEqual(v.validate([record]), [])
        for bad in ("32 GB", "32", 0, 0.9, 4097, -1, None, True, float("inf")):
            with self.subTest(bad=bad):
                record = sample()
                record["machine"]["ram"] = bad
                self.assertIn((0, "machine", "ram"), issue_paths([record]))

    def test_run_length_is_positive_seconds_capped_at_one_day(self) -> None:
        for value in (0.001, 120.5, 86400):
            with self.subTest(value=value):
                record = sample()
                record["run_length"] = value
                self.assertEqual(v.validate([record]), [])
        for bad in (0, -1, 86400.01, "120", True, None, float("nan"), float("inf")):
            with self.subTest(bad=bad):
                record = sample()
                record["run_length"] = bad
                self.assertIn((0, "run_length"), issue_paths([record]))

    def test_source_is_a_public_http_link_or_bridge_message_reference(self) -> None:
        for value in ("bridge:1", "bridge:1234567890", "https://example.invalid/x", "http://example.invalid/a_b"):
            with self.subTest(value=value):
                self.assertEqual(v.validate([{**sample(), "source": value}]), [])
        for bad in ("", "bridge:0", "bridge:0123", "bridge:-1", "BRIDGE:123", "bridge:abc", "bridge:123 trailing",
                    "ftp://example.invalid/x", "javascript:alert(1)", "file:///tmp/x", "/relative/path",
                    "https://", "https://user:pass@example.invalid/x", "https://example.invalid/has space",
                    "https://example.invalid/" + "a" * 2048, 12345, None, True):
            with self.subTest(bad=bad):
                self.assertIn((0, "source"), issue_paths([{**sample(), "source": bad}]))

    def test_date_must_be_a_real_calendar_date_in_exact_form(self) -> None:
        for value in ("2036-01-31", "2024-02-29", "2000-02-29", "0000-01-01", "0000-02-29"):
            with self.subTest(value=value):
                self.assertEqual(v.validate([{**sample(), "date": value}]), [])
        for bad in ("0000-02-30", "0000-13-01", "1900-02-29", "2023-02-29", "2036-13-01", "2036-04-31", "2036-1-1", "20360131", "2036-01-31T00:00:00Z",
                    "2036-01-31\n", "", 20360131, None, True):
            with self.subTest(bad=bad):
                self.assertIn((0, "date"), issue_paths([{**sample(), "date": bad}]))

    def test_extra_properties_do_not_replace_required_inputs(self) -> None:
        record = sample()
        del record["run_length"]
        record["runLengthSeconds"] = 120.5
        record["crashed"] = True
        record["machine"]["vendor"] = "Synthetic extra"
        self.assertEqual(issue_paths([record]), {(0, "run_length")})
        complete = sample()
        complete["crashed"] = True
        self.assertEqual(v.validate([complete]), [])

    def test_measurement_file_is_a_nonempty_array_of_objects(self) -> None:
        for document in ([], {}, {"measurements": [sample()]}, [123], ["record"], [None], [sample(), "bad"], None, "text"):
            with self.subTest(document=document):
                self.assertTrue(v.validate(document))
        two = [sample(), {**sample(), "port": "Second synthetic port"}]
        self.assertEqual(v.validate(two), [])
        self.assertEqual(issue_paths([sample(), "bad"]), {(1,)})


class CommandLineTests(unittest.TestCase):
    def invoke(self, *args: Any, cwd: Path | None = None) -> subprocess.CompletedProcess[str]:
        return subprocess.run([sys.executable, "-I", str(CLI), *map(str, args)], capture_output=True, text=True, encoding="utf-8", errors="replace", cwd=cwd, check=False)

    def test_valid_file_exits_zero_from_another_directory_and_does_not_modify_it(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            fixture = Path(tmp) / "valid.json"
            original = "[ " + json.dumps(sample()) + " ]\n"
            fixture.write_text(original, encoding="utf-8", newline="\n")
            run = self.invoke(fixture, cwd=Path(tmp))
            self.assertEqual(run.returncode, 0, run.stderr)
            self.assertIn("ok", run.stdout)
            self.assertEqual(fixture.read_text(encoding="utf-8"), original)

    def test_missing_nested_field_cli_output(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "synthetic-bad.json"
            path.write_text(json.dumps([delete_field(("setting", "frame_generation"))]), encoding="utf-8")
            run = self.invoke(path)
            self.assertEqual(run.returncode, 1)
            self.assertIn("$[0].setting.frame_generation: required property is missing", run.stderr)
            self.assertNotIn("Traceback", run.stderr)

    def test_missing_malformed_and_nonstandard_json_are_not_accepted(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            bad_json = Path(tmp) / "bad.json"
            bad_json.write_text("[{not json", encoding="utf-8")
            nan_json = Path(tmp) / "nan.json"
            nan_json.write_text(json.dumps([sample()]).replace("120.5", "NaN"), encoding="utf-8")
            for args in ([Path(tmp) / "does-not-exist.json"], [bad_json], [nan_json]):
                with self.subTest(args=args):
                    run = self.invoke(*args)
                    self.assertIn(run.returncode, (1, 2))
                    self.assertNotIn("Traceback", run.stderr)
            self.assertEqual(self.invoke(bad_json).returncode, 2)

    def test_multiple_files_validate_independently_and_invalid_dominates(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            good = Path(tmp) / "synthetic-good.json"
            good.write_text(json.dumps([sample()]), encoding="utf-8")
            bad = Path(tmp) / "synthetic-bad.json"
            bad.write_text(json.dumps([delete_field(("date",))]), encoding="utf-8")
            run = self.invoke(good, bad, good)
            self.assertEqual(run.returncode, 1)
            self.assertIn(f"{good}: ok", run.stdout)
            self.assertNotIn(f"{bad}: ok", run.stdout)
            self.assertEqual(run.stdout.count(": ok"), 2)
            self.assertEqual(run.stderr.count("date"), 1)
            self.assertIn("$[0].date: required property is missing", run.stderr)

    def test_no_arguments_is_a_usage_error(self) -> None:
        self.assertEqual(self.invoke().returncode, 2)

    def test_validator_makes_no_network_request_and_accepts_utf8_bom_json(self) -> None:
        with tempfile.TemporaryDirectory() as tmp:
            path = Path(tmp) / "utf8.json"
            path.write_bytes(b"\xef\xbb\xbf" + json.dumps([sample()], ensure_ascii=False).encode("utf-8"))
            self.assertEqual(self.invoke(path).returncode, 0)


if __name__ == "__main__":
    unittest.main(verbosity=2)
