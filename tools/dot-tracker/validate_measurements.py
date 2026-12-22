#!/usr/bin/env python3
"""Validate DOT measurement logs with the standard library under ``python -I``.

The bundled schema is the source of truth. A small evaluator implements the
keywords it uses; schema_problems rejects unsupported keywords so the schema
and evaluator cannot silently drift apart.
"""
from __future__ import annotations

import argparse
import json
import math
import re
import sys
from dataclasses import dataclass
from pathlib import Path
from typing import Any

SCHEMA_PATH = Path(__file__).resolve().with_name("measurement.schema.json")
DIALECT = "https://json-schema.org/draft/2020-12/schema"
ANNOTATIONS = frozenset({"$schema", "$id", "$defs", "title", "description"})
VALIDATION_KEYWORDS = frozenset({
    "$ref", "type", "properties", "required", "additionalProperties", "items",
    "minItems", "minLength", "maxLength", "pattern", "minimum", "maximum",
    "exclusiveMinimum", "format", "anyOf", "oneOf",
})
SCHEMA_KEYWORDS = ANNOTATIONS | VALIDATION_KEYWORDS
TYPES = frozenset({"object", "array", "string", "number", "integer", "boolean", "null"})


class SchemaError(ValueError):
    """The supplied schema falls outside the supported JSON Schema subset."""


@dataclass(frozen=True)
class Issue:
    path: tuple[str | int, ...]
    message: str
    keyword: str

    def render(self, root: str = "$") -> str:
        return f"{format_path(self.path, root)}: {self.message}"


def format_path(path: tuple[str | int, ...], root: str = "$") -> str:
    text = root
    for part in path:
        if isinstance(part, int):
            text += f"[{part}]"
        elif part.isidentifier():
            text += f".{part}"
        else:
            text += f"[{json.dumps(part, ensure_ascii=False)}]"
    return text


def _reject_constant(token: str) -> Any:
    raise ValueError(f"non-standard JSON constant {token!r}")


def _loads(text: str) -> Any:
    return json.loads(text, parse_constant=_reject_constant)


def load_schema(path: Path | str = SCHEMA_PATH) -> dict[str, Any]:
    """Load JSON with strict numbers (no NaN or Infinity)."""
    with open(path, "r", encoding="utf-8-sig") as stream:
        schema = _loads(stream.read())
    if not isinstance(schema, dict):
        raise SchemaError("the schema root must be a JSON object")
    return schema


def _is_number(value: Any) -> bool:
    return isinstance(value, (int, float)) and not isinstance(value, bool)


def _is_finite_number(value: Any) -> bool:
    if isinstance(value, bool):
        return False
    if isinstance(value, int):
        return True
    return isinstance(value, float) and math.isfinite(value)


def _is_integer(value: Any) -> bool:
    return (isinstance(value, int) and not isinstance(value, bool)) or (
        isinstance(value, float) and math.isfinite(value) and value.is_integer()
    )


def _kind(value: Any) -> str:
    if value is None:
        return "null"
    if isinstance(value, bool):
        return "boolean"
    if isinstance(value, int):
        return "integer"
    if isinstance(value, float):
        return "number" if math.isfinite(value) else "non-finite number"
    if isinstance(value, str):
        return "string"
    if isinstance(value, list):
        return "array"
    if isinstance(value, dict):
        return "object"
    return type(value).__name__


def _matches_type(value: Any, expected: str) -> bool:
    if expected == "object":
        return isinstance(value, dict)
    if expected == "array":
        return isinstance(value, list)
    if expected == "string":
        return isinstance(value, str)
    if expected == "number":
        return _is_finite_number(value)
    if expected == "integer":
        return _is_integer(value)
    if expected == "boolean":
        return isinstance(value, bool)
    return value is None


_ECMA_SPACE_CLASS_BODY = r"\u0009-\u000D\u0020\u00A0\u1680\u2000-\u200A\u2028\u2029\u202F\u205F\u3000\uFEFF"


def _compile_pattern(pattern: str) -> re.Pattern[str]:
    """Translate the ECMA-262 pattern features that differ in Python's engine.

    ECMA '$' is a strict end anchor. ECMA whitespace for \\s/\\S is the listed
    Unicode space separators and line terminators plus the BOM; unlike Python
    it excludes U+0085. Other constructs used by the bundled schema are shared.
    """
    out: list[str] = []
    in_class = False
    i = 0
    while i < len(pattern):
        char = pattern[i]
        if char == "\\" and i + 1 < len(pattern):
            escaped = pattern[i + 1]
            if escaped in ("s", "S"):
                if in_class:
                    if escaped == "S":
                        raise SchemaError(r"\S inside a character class is not supported")
                    out.append(_ECMA_SPACE_CLASS_BODY)
                else:
                    out.append(("[^" if escaped == "S" else "[") + _ECMA_SPACE_CLASS_BODY + "]")
            else:
                out.append(pattern[i:i + 2])
            i += 2
            continue
        if in_class:
            if char == "]":
                in_class = False
            out.append(char)
        elif char == "[":
            in_class = True
            out.append(char)
        else:
            out.append(r"\Z" if char == "$" else char)
        i += 1
    return re.compile("".join(out))


def _valid_calendar_date(value: str) -> bool:
    match = re.fullmatch(r"([0-9]{4})-([0-9]{2})-([0-9]{2})", value)
    if not match:
        return False
    year, month, day = (int(part) for part in match.groups())
    if not 1 <= month <= 12:
        return False
    # RFC 3339's four-digit year includes year 0000; use its proleptic Gregorian
    # calendar, which Python's datetime does not represent at that boundary.
    leap = year % 4 == 0 and (year % 100 != 0 or year % 400 == 0)
    days = (31, 29 if leap else 28, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31)
    return 1 <= day <= days[month - 1]


class _Evaluator:
    def __init__(self, root: dict[str, Any]):
        self.root = root
        self.patterns: dict[str, re.Pattern[str]] = {}

    def resolve(self, ref: str) -> dict[str, Any]:
        prefix = "#/$defs/"
        if not isinstance(ref, str) or not ref.startswith(prefix) or "/" in ref[len(prefix):]:
            raise SchemaError(f"only local $defs references are supported: {ref!r}")
        name = ref[len(prefix):].replace("~1", "/").replace("~0", "~")
        target = self.root.get("$defs", {}).get(name)
        if not isinstance(target, dict):
            raise SchemaError(f"unresolved reference: {ref!r}")
        return target

    def check(self, value: Any, schema: dict[str, Any], path: tuple[str | int, ...]) -> list[Issue]:
        unknown = set(schema) - SCHEMA_KEYWORDS
        if unknown:
            raise SchemaError(f"unsupported schema keyword(s): {', '.join(sorted(unknown))}")
        problems: list[Issue] = []

        if "$ref" in schema:
            problems += self.check(value, self.resolve(schema["$ref"]), path)
        if "type" in schema and not _matches_type(value, schema["type"]):
            problems.append(Issue(path, f"expected {schema['type']}, got {_kind(value)}", "type"))
        if isinstance(value, str):
            if "minLength" in schema and len(value) < schema["minLength"]:
                problems.append(Issue(path, f"must contain at least {schema['minLength']} character(s)", "minLength"))
            if "maxLength" in schema and len(value) > schema["maxLength"]:
                problems.append(Issue(path, f"must contain at most {schema['maxLength']} characters", "maxLength"))
            if "pattern" in schema:
                pattern = schema["pattern"]
                if pattern not in self.patterns:
                    self.patterns[pattern] = _compile_pattern(pattern)
                if not self.patterns[pattern].search(value):
                    problems.append(Issue(path, f"does not match pattern {pattern!r}", "pattern"))
            if "format" in schema and schema["format"] == "date" and not _valid_calendar_date(value):
                problems.append(Issue(path, "is not a valid calendar date in YYYY-MM-DD form", "format"))
        if _is_finite_number(value):
            if "minimum" in schema and value < schema["minimum"]:
                problems.append(Issue(path, f"must be >= {schema['minimum']}", "minimum"))
            if "maximum" in schema and value > schema["maximum"]:
                problems.append(Issue(path, f"must be <= {schema['maximum']}", "maximum"))
            if "exclusiveMinimum" in schema and value <= schema["exclusiveMinimum"]:
                problems.append(Issue(path, f"must be > {schema['exclusiveMinimum']}", "exclusiveMinimum"))
        if isinstance(value, dict):
            for name in schema.get("required", []):
                if name not in value:
                    problems.append(Issue(path + (name,), "required property is missing", "required"))
            properties = schema.get("properties", {})
            for name, child in properties.items():
                if name in value:
                    problems += self.check(value[name], child, path + (name,))
            extra = schema.get("additionalProperties", True)
            for name in value:
                if name in properties:
                    continue
                if extra is False:
                    problems.append(Issue(path + (name,), "additional property is not allowed", "additionalProperties"))
                elif isinstance(extra, dict):
                    problems += self.check(value[name], extra, path + (name,))
        if isinstance(value, list):
            if "minItems" in schema and len(value) < schema["minItems"]:
                problems.append(Issue(path, f"must contain at least {schema['minItems']} item(s)", "minItems"))
            if "items" in schema:
                for index, item in enumerate(value):
                    problems += self.check(item, schema["items"], path + (index,))
        for keyword in ("anyOf", "oneOf"):
            if keyword in schema:
                problems += self.alternatives(value, schema[keyword], path, keyword)
        return problems

    def alternatives(self, value: Any, branches: list[dict[str, Any]], path: tuple[str | int, ...], keyword: str) -> list[Issue]:
        results = [self.check(value, branch, path) for branch in branches]
        passing = sum(not result for result in results)
        if keyword == "anyOf" and passing:
            return []
        if keyword == "oneOf":
            if passing == 1:
                return []
            if passing > 1:
                return [Issue(path, "matches more than one alternative; exactly one is required", keyword)]
        # Report the most specific failed branches instead of every union arm.
        def rank(result: list[Issue]) -> tuple[int, int, int]:
            depth = max((len(issue.path) for issue in result), default=0)
            return (-depth, sum(issue.keyword == "type" for issue in result), len(result))

        best = min(rank(result) for result in results)
        return [issue for result in results if rank(result) == best for issue in result]


def validate(instance: Any, schema: dict[str, Any] | None = None) -> list[Issue]:
    """Return every issue found; an empty list means the document is valid."""
    if schema is None:
        schema = load_schema()
    return _Evaluator(schema).check(instance, schema, ())


def schema_problems(schema: Any) -> list[str]:
    """Check that a schema is a well-formed instance of the supported subset."""
    problems: list[str] = []
    if not isinstance(schema, dict):
        return ["$: schema must be a JSON object"]

    def problem(location: str, message: str) -> None:
        problems.append(f"{location}: {message}")

    def walk(node: Any, location: str) -> None:
        if not isinstance(node, dict):
            problem(location, "a schema must be an object")
            return
        for keyword in sorted(set(node) - SCHEMA_KEYWORDS):
            problem(location, f"unsupported keyword {keyword!r}")
        if "$schema" in node and node["$schema"] != DIALECT:
            problem(location, f"$schema must be {DIALECT!r}")
        for keyword in ("title", "description", "$id"):
            if keyword in node and not isinstance(node[keyword], str):
                problem(location, f"{keyword} must be a string")
        if "$id" in node and not node["$id"]:
            problem(location, "$id must not be empty")
        if "$ref" in node:
            ref = node["$ref"]
            prefix = "#/$defs/"
            if not isinstance(ref, str) or not ref.startswith(prefix) or not ref[len(prefix):] or "/" in ref[len(prefix):]:
                problem(location, "$ref must point to a local #/$defs/ entry")
            else:
                name = ref[len(prefix):].replace("~1", "/").replace("~0", "~")
                if not isinstance(schema.get("$defs", {}).get(name), dict):
                    problem(location, f"unresolved reference {ref!r}")
        if "$defs" in node:
            if not isinstance(node["$defs"], dict):
                problem(location, "$defs must be an object")
            else:
                for name, child in node["$defs"].items():
                    walk(child, f"{location}.$defs.{name}")
        if "type" in node and (not isinstance(node["type"], str) or node["type"] not in TYPES):
            problem(location, f"type must be one of {sorted(TYPES)}")
        if "properties" in node:
            if not isinstance(node["properties"], dict):
                problem(location, "properties must be an object")
            else:
                for name, child in node["properties"].items():
                    walk(child, f"{location}.properties.{name}")
        if "required" in node:
            names = node["required"]
            if not isinstance(names, list) or not all(isinstance(n, str) for n in names) or len(set(names)) != len(names):
                problem(location, "required must be a list of distinct strings")
        if "additionalProperties" in node and not isinstance(node["additionalProperties"], bool):
            walk(node["additionalProperties"], f"{location}.additionalProperties")
        if "items" in node:
            walk(node["items"], f"{location}.items")
        for keyword in ("minLength", "maxLength", "minItems"):
            if keyword in node and (not isinstance(node[keyword], int) or isinstance(node[keyword], bool) or node[keyword] < 0):
                problem(location, f"{keyword} must be a nonnegative integer")
        if "pattern" in node:
            if not isinstance(node["pattern"], str):
                problem(location, "pattern must be a string")
            else:
                try:
                    _compile_pattern(node["pattern"])
                except (re.error, SchemaError) as exc:
                    problem(location, f"invalid pattern: {exc}")
        for keyword in ("minimum", "maximum", "exclusiveMinimum"):
            if keyword in node and not _is_finite_number(node[keyword]):
                problem(location, f"{keyword} must be a finite number")
        if "minimum" in node and "maximum" in node and _is_number(node["minimum"]) and _is_number(node["maximum"]) and node["minimum"] > node["maximum"]:
            problem(location, "minimum is greater than maximum")
        if "exclusiveMinimum" in node and "maximum" in node and _is_number(node["exclusiveMinimum"]) and _is_number(node["maximum"]) and node["exclusiveMinimum"] >= node["maximum"]:
            problem(location, "exclusiveMinimum leaves no value at or below maximum")
        if "format" in node and node["format"] != "date":
            problem(location, "only the date format is supported")
        for keyword in ("anyOf", "oneOf"):
            if keyword in node:
                branches = node[keyword]
                if not isinstance(branches, list) or not branches:
                    problem(location, f"{keyword} must be a nonempty list of schemas")
                else:
                    for index, child in enumerate(branches):
                        walk(child, f"{location}.{keyword}[{index}]")

    walk(schema, "$")
    return problems


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description="Validate DOT measurement JSON files against measurement.schema.json.")
    parser.add_argument("files", nargs="+", metavar="FILE", help="UTF-8 JSON file containing a non-empty array of measurements")
    args = parser.parse_args(argv)
    try:
        schema = load_schema()
    except (OSError, ValueError) as exc:
        print(f"error: cannot load bundled schema: {exc}", file=sys.stderr)
        return 2
    problems = schema_problems(schema)
    if problems:
        for problem in problems:
            print(f"bundled schema: {problem}", file=sys.stderr)
        return 2

    invalid = False
    input_error = False
    for filename in args.files:
        try:
            with open(filename, "r", encoding="utf-8-sig") as stream:
                data = _loads(stream.read())
        except (OSError, ValueError, RecursionError) as exc:
            print(f"{filename}: error: {exc}", file=sys.stderr)
            input_error = True
            continue
        issues = validate(data, schema)
        if issues:
            invalid = True
            for issue in issues:
                print(f"{filename}: {issue.render()}", file=sys.stderr)
        else:
            print(f"{filename}: ok")
    if input_error:
        return 2
    return 1 if invalid else 0


if __name__ == "__main__":
    sys.exit(main())
