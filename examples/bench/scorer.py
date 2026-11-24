"""Score one answer against the ground truth.

A grade is one of four statuses, and only the first counts as correct:

- `correct`: the answer matches within the question's tolerance.
- `wrong`: an answer of the right kind that does not match.
- `no_answer`: the arm declined to answer (`None`). Kept apart from `wrong`
  so an arm that gives up is not confused with one that asserts a wrong value.
- `unparseable`: something that is not an answer of the question's type.

Rules by answer type:

| type | accepted forms | match |
| --- | --- | --- |
| `integer`, `number` | a number, or a string holding exactly one (`"7,669"`, `"167 m"`) | within `max(abs, rel * abs(truth))`; exact when the tolerance is empty |
| `time` | `HH:MM[:SS]` (24-hour, may pass 24), or seconds since midnight | within `abs` seconds |
| `string` | a string | equal after normalising; a ground truth that is a list accepts any member |
| `set` | a list of strings | the same members after normalising, in any order (`jaccard` loosens it) |
| `list` | a list of strings | the same members in the same order |

Normalising a string: case-folded, every run of characters that are not
letters or digits becomes one space, ends trimmed. So `Legal service`
matches `legal_service`, and `US Bancorp Tower.` matches `US Bancorp Tower`.
"""

from __future__ import annotations

import re
import unicodedata
from dataclasses import dataclass

STATUSES = ("correct", "wrong", "no_answer", "unparseable")

_NUMBER = re.compile(r"[-+]?(?:\d[\d,]*\.?\d*(?:[eE][-+]?\d+)?|\.\d+)")
_CLOCK = re.compile(r"^\s*(\d{1,2}):(\d{2})(?::(\d{2}))?\s*$")


@dataclass(frozen=True)
class Grade:
    status: str
    detail: str = ""

    @property
    def correct(self) -> bool:
        return self.status == "correct"


class Unparseable(ValueError):
    pass


def normalise(text: str) -> str:
    text = unicodedata.normalize("NFKC", text).casefold()
    return re.sub(r"[\W_]+", " ", text).strip()


def parse_number(value) -> float:
    if isinstance(value, bool):
        raise Unparseable("a boolean is not a number")
    if isinstance(value, (int, float)):
        return float(value)
    if isinstance(value, str):
        found = _NUMBER.findall(value)
        if len(found) != 1:
            raise Unparseable(f"expected one number in {value!r}, found {len(found)}")
        return float(found[0].replace(",", ""))
    raise Unparseable(f"{type(value).__name__} is not a number")


def parse_time(value) -> float:
    """Seconds since midnight, from `HH:MM[:SS]` or a number of seconds."""
    if isinstance(value, bool):
        raise Unparseable("a boolean is not a time")
    if isinstance(value, (int, float)):
        return float(value)
    if isinstance(value, str):
        match = _CLOCK.match(value)
        if match:
            hours, minutes, seconds = int(match[1]), int(match[2]), int(match[3] or 0)
            if minutes < 60 and seconds < 60:
                return float(hours * 3600 + minutes * 60 + seconds)
        raise Unparseable(f"{value!r} is not HH:MM[:SS]")
    raise Unparseable(f"{type(value).__name__} is not a time")


def parse_strings(value) -> list[str]:
    if not isinstance(value, (list, tuple)) or not all(isinstance(v, str) for v in value):
        raise Unparseable("expected a list of strings")
    return [normalise(v) for v in value]


def _within(answer: float, truth: float, tolerance: dict) -> bool:
    allowed = max(float(tolerance.get("abs", 0)), float(tolerance.get("rel", 0)) * abs(truth))
    # A float computed twice may differ in its last bits; that is not an error.
    return abs(answer - truth) <= allowed + 1e-9 * max(1.0, abs(truth))


def grade(question: dict, truth, answer) -> Grade:
    """Grade `answer` for `question` against its ground truth `truth`."""
    if answer is None:
        return Grade("no_answer")
    kind, tolerance = question["answer_type"], question.get("tolerance") or {}
    try:
        if kind in ("integer", "number"):
            value = parse_number(answer)
            ok = _within(value, float(truth), tolerance)
            return Grade("correct" if ok else "wrong", f"{value:g} vs {float(truth):g}")
        if kind == "time":
            value = parse_time(answer)
            ok = _within(value, float(truth), tolerance)
            return Grade("correct" if ok else "wrong", f"{value:g} s vs {float(truth):g} s")
        if kind == "string":
            if not isinstance(answer, str):
                raise Unparseable(f"{type(answer).__name__} is not a string")
            accepted = [truth] if isinstance(truth, str) else list(truth)
            ok = normalise(answer) in {normalise(t) for t in accepted}
            return Grade("correct" if ok else "wrong")
        if kind == "set":
            got, want = set(parse_strings(answer)), set(parse_strings(truth))
            if "jaccard" in tolerance:
                union = got | want
                overlap = len(got & want) / len(union) if union else 1.0
                ok = overlap >= float(tolerance["jaccard"])
            else:
                ok = got == want
            return Grade("correct" if ok else "wrong", f"{len(got & want)} of {len(want)} members")
        if kind == "list":
            ok = parse_strings(answer) == parse_strings(truth)
            return Grade("correct" if ok else "wrong")
    except Unparseable as error:
        return Grade("unparseable", str(error))
    raise ValueError(f"unknown answer type {kind!r}")
