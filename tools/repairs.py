"""Adds a shared repair to data/repairs.csv.

    py -I tools/repairs.py 512 < issue.txt     the text of issue 512
    py -I tools/repairs.py --check             looks through the table

The text holds the report the app wrote (docs/problem-reports.md): the code,
brand, model, year and an id of the part. It comes from somebody else, so only
those fields are taken, each in a fixed form; the sentence of the owner and
everything around the report stay out.
"""

from __future__ import annotations

import json
import os
import re
import sys

ROOT = os.path.dirname(os.path.dirname(os.path.abspath(__file__)))
FILE = os.path.join(ROOT, "data", "repairs.csv")
PARTS = os.path.join(ROOT, "crates", "caruspex-data", "src", "repairs.rs")
HEAD = "source,code,brand,model,year,part,holds"
FORMS = (
    r"[A-Z0-9-]{1,12}",
    r"[A-Z0-9][A-Z0-9 -]{2,23}",
    r"[^,\r\n<>\"=]{0,40}",
    r"[^,\r\n<>\"=]{0,60}",
    r"((19|20)\d\d)?",
    r"[a-z_]+",
    r"yes|no",
)


def part_ids() -> set[str]:
    with open(PARTS, encoding="utf-8") as f:
        text = f.read()
    return set(re.findall(r'\bpart\("([a-z_]+)"', text)) | {"nothing"}


def wrong(fields: list[str], parts: set[str]) -> str:
    """What is wrong with one line, or nothing."""
    if len(fields) != len(FORMS):
        return "wrong number of fields"
    for name, value, form in zip(HEAD.split(","), fields, FORMS):
        if not re.fullmatch(form, value):
            return f"{name} is malformed: {value!r}"
    return "" if fields[5] in parts else f"no such part: {fields[5]}"


def lines_of(text: str) -> list[str]:
    return [line for line in text.splitlines() if line and not line.startswith("#") and line != HEAD]


def fields_from(source: str, text: str) -> list[str]:
    start = text.find('{"format"')
    if start < 0:
        start = text.find("{")
    if start < 0:
        raise ValueError("no report in this text")
    report, _ = json.JSONDecoder().raw_decode(text[start:])
    if report.get("kind") != "repair":
        raise ValueError("this report is not about a repair")
    details = dict(line.split(": ", 1) for line in report.get("details", []) if ": " in line)
    plain = lambda value: re.sub(r"\s+", " ", str(value).replace(",", " ")).strip()
    return [
        source,
        plain(details.get("code", "")).upper(),
        plain(report.get("brand", "")),
        plain(report.get("model", "")),
        str(report.get("year", "")),
        plain(details.get("part", "")),
        plain(details.get("holds", "no")),
    ]


def main() -> int:
    if len(sys.argv) != 2:
        print(__doc__)
        return 2
    with open(FILE, encoding="utf-8") as f:
        table = f.read()
    parts = part_ids()
    rows = [line.split(",") for line in lines_of(table)]
    if sys.argv[1] == "--check":
        bad = [f"{','.join(r)}: {why}" for r in rows if (why := wrong(r, parts))]
        print("\n".join(bad) or f"repairs: {len(rows)} answers, ok")
        return 1 if bad else 0
    try:
        fields = fields_from(sys.argv[1], sys.stdin.read())
    except ValueError as e:
        print(e)
        return 1
    if why := wrong(fields, parts):
        print(why)
        return 1
    if any(r[:2] == fields[:2] for r in rows):
        print("this answer is in the table already")
        return 1
    with open(FILE, "a", encoding="utf-8", newline="\n") as f:
        f.write(",".join(fields) + "\n")
    print("added:", ",".join(fields))
    return 0


if __name__ == "__main__":
    sys.exit(main())
