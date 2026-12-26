"""Single-edge cuts under different assumptions about the study edge."""

from egress_sensitivity import exposed


def test_alternate_exit_can_be_truncated_one_way_or_blocked():
    # A--G reaches the margin. The road A--B--E is an alternate only
    # if B connects to E, the direction permits it and the gate is open.
    at = {"A": (0, 0), "G": (-4, 0), "B": (1, 0), "E": (4, 0), "island": (0, 1)}
    wide = (-3, -2, 3, 2)
    small = (-2, -2, 0.5, 2)
    streets = [("A", "G", "gate"), ("A", "B", "spur"), ("B", "A", "spur")]
    inbound = [("E", "B", "other")]
    both = streets + inbound + [("B", "E", "other")]
    assert exposed(at, both, wide, True) == (set(), {"island"})
    assert exposed(at, streets + inbound, wide, False) == (set(), {"island"})
    assert exposed(at, streets + inbound, wide, True) == ({"A", "B"}, {"island"})
    assert exposed(at, both, wide, True, barriers={"other"}) == ({"A", "B"}, {"island"})
    # Truncate the connecting road. A false exit at B masks the cut
    # under the small boundary. A wider boundary reveals the dead end.
    assert exposed(at, streets, small, False) == (set(), {"island"})
    assert exposed(at, streets, wide, False) == ({"A", "B"}, {"island"})
    assert exposed(at, both, wide, True, barriers={"other", "gate"}) == (set(), {"A", "B", "island"})


def test_parallel_physical_roads_stay_independent():
    at = {"A": (0, 0), "B": (2, 0)}
    arcs = [("A", "B", "first"), ("B", "A", "first"), ("A", "B", "second")]
    assert exposed(at, arcs, (-1, -1, 1, 1), True) == (set(), set())
