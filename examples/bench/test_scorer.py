"""The scorer's rules: tolerances, accepted forms, and the four statuses."""

import pytest

import scorer


def q(answer_type, **tolerance):
    return {"id": "t", "answer_type": answer_type, "tolerance": tolerance}


def status(question, truth, answer):
    return scorer.grade(question, truth, answer).status


# ── numbers ─────────────────────────────────────────────────────────────────


def test_an_integer_with_no_tolerance_is_exact():
    assert status(q("integer"), 12, 12) == "correct"
    assert status(q("integer"), 12, 12.0) == "correct"
    assert status(q("integer"), 12, 13) == "wrong"
    assert status(q("integer"), 12, 11) == "wrong"


def test_relative_tolerance_is_a_share_of_the_truth_and_inclusive():
    count = q("integer", rel=0.05)
    assert status(count, 7669, 7669) == "correct"
    assert status(count, 7669, 8052) == "correct"  # +383 <= 383.45
    assert status(count, 7669, 8053) == "wrong"  # +384 > 383.45
    assert status(count, 7669, 7286) == "correct"  # -383
    assert status(count, 7669, 7285) == "wrong"
    assert status(count, 100, 105) == "correct"  # exactly on the edge
    assert status(count, 100, 106) == "wrong"


def test_a_small_count_under_relative_tolerance_allows_only_what_the_share_covers():
    count = q("integer", rel=0.05)
    assert status(count, 39, 40) == "correct"  # 1 <= 1.95
    assert status(count, 39, 41) == "wrong"  # 2 > 1.95
    assert status(count, 9, 10) == "wrong"  # 1 > 0.45


def test_absolute_tolerance():
    share = q("number", abs=0.03)
    assert status(share, 0.4706, 0.5) == "correct"
    assert status(share, 0.4706, 0.44) == "wrong"


def test_with_both_tolerances_the_wider_one_applies():
    walk = q("number", rel=0.05, abs=10)
    assert status(walk, 43.6, 53) == "correct"  # abs 10 is wider than 5 % of 43.6
    assert status(walk, 43.6, 54) == "wrong"
    assert status(walk, 388.9, 408) == "correct"  # 5 % of 388.9 = 19.4 is wider than 10
    assert status(walk, 388.9, 409) == "wrong"


def test_a_float_recomputed_is_not_an_error():
    assert status(q("number"), 24.749298312040402, 24.7492983120404) == "correct"
    assert status(q("number"), 24.749298312040402, 24.75) == "wrong"


def test_zero_is_not_within_a_relative_tolerance_of_anything_else():
    assert status(q("integer", rel=0.05), 472, 0) == "wrong"


@pytest.mark.parametrize("text, value", [("7,669", 7669), ("167 m", 167), ("  42 ", 42), ("9.2e9", 9.2e9), ("$1,234.5", 1234.5), ("-3", -3)])
def test_a_string_holding_one_number_is_read(text, value):
    assert scorer.parse_number(text) == value


@pytest.mark.parametrize("answer", ["between 100 and 110", "about a hundred", "", "08:27", True, ["12"], {"n": 12}])
def test_what_is_not_one_number_is_unparseable(answer):
    assert status(q("integer"), 12, answer) == "unparseable"


# ── times ───────────────────────────────────────────────────────────────────


def test_a_time_is_a_clock_string_or_seconds():
    arrival = q("time", abs=59)
    assert status(arrival, 30420, "08:27:00") == "correct"
    assert status(arrival, 30420, "08:27") == "correct"
    assert status(arrival, 30420, "8:27") == "correct"
    assert status(arrival, 30420, 30420) == "correct"


def test_a_time_tolerance_is_in_seconds():
    arrival = q("time", abs=59)
    assert status(arrival, 24055, "06:40") == "correct"  # 06:40:55 answered to the minute
    assert status(arrival, 24055, "06:41") == "correct"  # 5 s late
    assert status(arrival, 24055, "06:42") == "wrong"  # 65 s late
    assert status(q("time"), 24055, "06:40") == "wrong"  # exact when no tolerance


def test_a_time_past_midnight_keeps_counting():
    assert scorer.parse_time("25:10:05") == 25 * 3600 + 605


@pytest.mark.parametrize("answer", ["8:27 AM", "half past eight", "08:61", "08:27:99", "", ["08:27"], True])
def test_what_is_not_a_time_is_unparseable(answer):
    assert status(q("time", abs=59), 30420, answer) == "unparseable"


# ── strings, sets, lists ────────────────────────────────────────────────────


def test_a_string_matches_after_normalising():
    assert status(q("string"), "legal_service", "Legal service") == "correct"
    assert status(q("string"), "US Bancorp Tower", " us bancorp tower. ") == "correct"
    assert status(q("string"), "Library/SW 9th Ave MAX Station", "Library / SW 9th Ave MAX Station") == "correct"
    assert status(q("string"), "Old Town", "Downtown") == "wrong"


def test_a_string_is_not_matched_inside_a_longer_answer():
    assert status(q("string"), "Old Town", "Downtown and Old Town") == "wrong"
    assert status(q("string"), "Wells Fargo Center", "Wells Fargo") == "wrong"


def test_a_list_of_accepted_strings_accepts_any_one():
    assert status(q("string"), ["Park Avenue West", "Block 216"], "block 216") == "correct"
    assert status(q("string"), ["Park Avenue West", "Block 216"], "Fox Tower") == "wrong"


def test_a_non_string_for_a_string_is_unparseable():
    assert status(q("string"), "Downtown", ["Downtown"]) == "unparseable"
    assert status(q("string"), "Downtown", 3) == "unparseable"


def test_a_set_ignores_order_and_repeats_but_not_members():
    truth = ["1", "12", "2"]
    assert status(q("set"), truth, ["12", "2", "1"]) == "correct"
    assert status(q("set"), truth, ["12", "2", "1", "1"]) == "correct"
    assert status(q("set"), truth, ["12", "2"]) == "wrong"
    assert status(q("set"), truth, ["12", "2", "1", "9"]) == "wrong"
    assert status(q("set"), truth, []) == "wrong"


def test_a_set_with_a_jaccard_tolerance():
    truth = ["a", "b", "c", "d"]
    assert status(q("set", jaccard=0.75), truth, ["a", "b", "c"]) == "correct"  # 3 / 4
    assert status(q("set", jaccard=0.75), truth, ["a", "b"]) == "wrong"  # 2 / 4


def test_a_list_is_ordered():
    truth = ["Downtown", "Portland", "Multnomah County", "Oregon", "United States"]
    assert status(q("list"), truth, [t.upper() for t in truth]) == "correct"
    assert status(q("list"), truth, list(reversed(truth))) == "wrong"
    assert status(q("list"), truth, truth[:-1]) == "wrong"


def test_a_set_or_list_must_be_strings():
    assert status(q("set"), ["1", "2"], [1, 2]) == "unparseable"
    assert status(q("list"), ["a"], "a") == "unparseable"


# ── no answer ───────────────────────────────────────────────────────────────


@pytest.mark.parametrize("answer_type", ["integer", "number", "time", "string", "set", "list"])
def test_none_is_no_answer_for_every_type_and_never_correct(answer_type):
    graded = scorer.grade(q(answer_type), 0 if answer_type in ("integer", "number", "time") else [], None)
    assert graded.status == "no_answer"
    assert not graded.correct


def test_only_correct_counts():
    assert scorer.grade(q("integer"), 1, 1).correct
    for answer in (2, None, "x y 1 2"):
        assert not scorer.grade(q("integer"), 1, answer).correct


def test_an_unknown_answer_type_is_an_error_not_a_grade():
    with pytest.raises(ValueError):
        scorer.grade(q("polygon"), 1, 1)
