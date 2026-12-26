"""Label access and boundaries shared by every method in notebook 20."""
from dataclasses import dataclass
import numpy as np


# Fixed before fitting. No frequency cut computed from held-out labels.
CLASSES = ("cycleway", "footway", "path", "pedestrian", "primary", "residential",
           "secondary", "service", "steps", "tertiary", "unclassified", "other")


def encode(values):
    ids = {c: i for i, c in enumerate(CLASSES)}
    return np.array([ids.get(v, ids["other"]) for v in values], dtype=np.int64)


@dataclass(frozen=True)
class Split:
    train: np.ndarray
    valid: np.ndarray
    test: np.ndarray

    def masked(self, labels):
        """Never expose test or guard-band labels to the optimizer or vote."""
        used = np.concatenate([self.train, self.valid, self.test])
        if (min(map(len, (self.train, self.valid, self.test))) == 0 or
                len(np.unique(used)) != len(used) or used.min() < 0 or used.max() >= len(labels)):
            raise ValueError("Each split must be nonempty, disjoint and in range")
        out = np.full(len(labels), -1, dtype=np.int64)
        out[self.train] = labels[self.train]
        if np.any(out[self.train] < 0) or np.any(out[self.train] >= len(CLASSES)):
            raise ValueError("Invalid training label")
        return out


def partition(offsets, mode, seed):
    """Signed metres east of the meridian at the midpoint of each piece."""
    rng = np.random.default_rng(seed)
    if mode == "random":
        order = rng.permutation(len(offsets))
        return Split(*np.split(order, [int(0.6*len(order)), int(0.8*len(order))]))
    if mode not in ("east", "buffer"):
        raise ValueError(mode)
    west = rng.permutation(np.flatnonzero(offsets <= (-150 if mode == "buffer" else 0)))
    train, valid = np.split(west, [int(0.8*len(west))])
    return Split(train, valid, np.flatnonzero(offsets > 0))


def vote(masked, edges):
    """Use training labels only. Break ties by class order."""
    majority = np.bincount(masked[masked >= 0]).argmax()
    a, b = edges
    known = masked[b] >= 0
    votes = np.zeros((len(masked), len(CLASSES)), dtype=np.int32)
    np.add.at(votes, (a[known], masked[b[known]]), 1)
    covered = votes.sum(1) > 0
    return np.where(covered, votes.argmax(1), majority), covered


def induced(edges, ids, n):
    """Drop cross-boundary edges and renumber within an independent subgraph."""
    index = np.full(n, -1, dtype=np.int64)
    index[ids] = np.arange(len(ids))
    mapped = index[edges]
    return mapped[:, (mapped >= 0).all(axis=0)]


def scores(truth, predicted):
    matrix = np.zeros((len(CLASSES), len(CLASSES)), dtype=np.int64)
    np.add.at(matrix, (truth, predicted), 1)
    denominator = matrix.sum(1) + matrix.sum(0)
    f1 = 2 * np.diag(matrix) / np.maximum(denominator, 1)
    return float(np.trace(matrix) / len(truth)), float(f1.mean())
