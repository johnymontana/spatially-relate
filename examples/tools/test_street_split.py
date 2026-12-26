import numpy as np
import pytest
from street_split import CLASSES, Split, encode, induced, partition, scores, vote


def test_no_hidden_labels_and_identical_east_pieces():
    offsets = np.arange(-900, 901, 10)
    truth = np.arange(len(offsets)) % len(CLASSES)
    edges = np.array([np.arange(len(truth)-1), np.arange(1, len(truth))])
    for seed in range(3):
        east = partition(offsets, "east", seed)
        for mode in ("random", "east", "buffer"):
            split = partition(offsets, mode, seed)
            if mode == "buffer":
                assert np.array_equal(east.test, split.test)
                assert max(offsets[np.r_[split.train, split.valid]]) <= -150
            before = split.masked(truth)
            changed = truth.copy()
            changed[before == -1] = 999
            assert (before[split.valid] == -1).all() and (before[split.test] == -1).all()
            assert np.array_equal(before, split.masked(changed))
            assert np.array_equal(vote(before, edges)[0], vote(split.masked(changed), edges)[0])
    with pytest.raises(ValueError):
        Split(east.test, east.valid, east.test).masked(truth)


def test_induced_graph_isolates_and_relabels():
    edges = np.array([[0, 1, 1, 2], [1, 0, 2, 1]])
    ids = np.array([2, 1, 3])
    np.testing.assert_array_equal(induced(edges, ids, 4), [[1, 0], [0, 1]])
    labels = np.array([-1, 4, -1, -1])
    pred, seen = vote(labels, edges)
    assert pred[3] == 4 and not seen[3] and seen[2]
    assert encode(["novel"])[0] == CLASSES.index("other")
    assert scores(pred, pred) == (1, 1/len(CLASSES))
