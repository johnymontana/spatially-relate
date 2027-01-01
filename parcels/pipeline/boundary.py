"""The credits that follow a prepared boundary layer into parcels and releases."""

from __future__ import annotations

import datetime
import json
import re
from collections.abc import Iterable
from dataclasses import dataclass
from pathlib import Path

import pyarrow.parquet as pq

from .work import PipelineError

KEY = b"parcels:boundaries"


@dataclass(frozen=True)
class Terms:
    """A licence, with the credit it asks for. `{year}` is the year of the download."""

    name: str
    url: str
    license_class: str
    credit: str


OGL = "https://www.nationalarchives.gov.uk/doc/open-government-licence/version/3/"
OS_CREDIT = "Contains OS data © Crown copyright and database right {year}"
ONS_CREDIT = (
    "Source: Office for National Statistics licensed under the Open Government Licence v.3.0"
)
NRS_CREDIT = "Contains NRS data © Crown copyright and database right {year}"
TERMS = {
    "census": Terms(
        "public domain (US government work)",
        "https://www.usa.gov/government-works",
        "open",
        "Source: U.S. Census Bureau",
    ),
    "statcan": Terms(
        "Statistics Canada Open Licence",
        "https://www.statcan.gc.ca/en/terms-conditions/open-licence",
        "attribution",
        "Adapted from Statistics Canada, 2021 Census digital boundary files, 2021. This does "
        "not constitute an endorsement by Statistics Canada of this product.",
    ),
    "ons-lookup": Terms("Open Government Licence v3.0", OGL, "attribution", ONS_CREDIT),
    "ons-boundary": Terms(
        "Open Government Licence v3.0", OGL, "attribution", f"{ONS_CREDIT}. {OS_CREDIT}"
    ),
    "nrs-lookup": Terms("Open Government Licence v3.0", OGL, "attribution", NRS_CREDIT),
    "nrs-boundary": Terms(
        "Open Government Licence v3.0",
        OGL,
        "attribution",
        NRS_CREDIT
        + ". Contains Ordnance Survey data © Crown copyright and database right {year}",
    ),
}


# Never take free text from an input layer as a publishable credit.
PROVIDERS = {
    "census": r"us-census-(?:states|counties|places|zcta-tract|(?:baf|blocks|zcta-block)-[a-z]{2})",
    "statcan": r"ca-statcan-(?:province|cd|csd|ct|db|fsa)-[a-z]{2}",
    "ons-lookup": r"gb-ons-(?:lad-country|lad-region|oa-(?:lad|lsoa-msoa)-(?:eng|wls))",
    "ons-boundary": r"gb-ons-(?:oa|ward)-(?:eng|wls|sct)",
    "nrs-lookup": r"gb-nrs-zones",
    "nrs-boundary": r"gb-nrs-oa",
}


def credit(id: str, retrieved: str) -> dict:
    """The six fields used in store credits. The local sidecar also gives the file digest."""
    if not isinstance(id, str) or not isinstance(retrieved, str):
        raise PipelineError("expected a boundary source id and date")
    try:
        if datetime.date.fromisoformat(retrieved).isoformat() != retrieved:
            raise ValueError
    except ValueError:
        raise PipelineError("invalid boundary retrieval date") from None
    for provider, pattern in PROVIDERS.items():
        if re.fullmatch(pattern, id):
            terms = TERMS[provider]
            return {
                "id": id,
                "license_class": terms.license_class,
                "license_url": terms.url,
                "attribution": terms.credit.format(year=retrieved[:4]),
                "retrieved": retrieved,
                "roll_year": None,
            }
    raise PipelineError("unknown boundary source")


def metadata(credits: list[dict]) -> dict[bytes, bytes]:
    return {KEY: json.dumps(credits, sort_keys=True).encode()} if credits else {}


def read(paths: Iterable[Path], country: str | None = None) -> list[dict]:
    """Read only known public credits and preserve separate retrievals of shared layers."""
    found = {}
    for path in paths:
        raw = (pq.read_metadata(path).metadata or {}).get(KEY)
        if raw is None:
            continue
        try:
            entries = json.loads(raw)
        except ValueError:
            raise PipelineError("invalid boundary metadata") from None
        if not isinstance(entries, list):
            raise PipelineError("boundary credits must be a list")
        for entry in entries:
            if not isinstance(entry, dict) or entry != credit(
                entry.get("id"), entry.get("retrieved")
            ):
                raise PipelineError("boundary credit differs from the catalogue")
            if country and not entry["id"].startswith(f"{country}-"):
                raise PipelineError("boundary source is of another country")
            found[(entry["id"], entry["retrieved"])] = entry
    return [found[k] for k in sorted(found)]
