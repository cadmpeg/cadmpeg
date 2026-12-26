#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Declarative ownership map from codec IDs to workspace crate families."""

from __future__ import annotations

# Map each codec ID whose implementation spans multiple crates (or is named
# explicitly) to its ordered package tuple: primary facade crate first, then
# internal helper crates. Codecs not listed default to `(f'cadmpeg-codec-{id}',)`.
CODEC_FAMILIES: dict[str, tuple[str, ...]] = {
    'f3d': ('cadmpeg-codec-f3d', 'cadmpeg-f3d-native'),
}
CODEC_CRATE_PREFIX = 'cadmpeg-codec-'


def family_crates(codec: str) -> tuple[str, ...]:
    """Return the workspace packages owned by `codec`, facade crate first."""
    return CODEC_FAMILIES.get(codec, (f'{CODEC_CRATE_PREFIX}{codec}',))


def helper_crates() -> dict[str, str]:
    """Map each internal codec helper package name to its owning codec ID."""
    return {
        crate: codec
        for codec, crates in CODEC_FAMILIES.items()
        for crate in crates
        if crate != f'{CODEC_CRATE_PREFIX}{codec}'
    }


def crate_family(crate: str) -> str | None:
    """Return the owning codec ID for a facade or helper package, else None."""
    for codec, crates in CODEC_FAMILIES.items():
        if crate in crates:
            return codec
    if crate.startswith(CODEC_CRATE_PREFIX):
        return crate.removeprefix(CODEC_CRATE_PREFIX)
    return None


def crate_identifiers(codec: str) -> tuple[str, ...]:
    """Return the Rust crate identifiers for all packages owned by `codec`."""
    return tuple(crate.replace('-', '_') for crate in family_crates(codec))
