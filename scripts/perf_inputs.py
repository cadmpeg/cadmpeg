#!/usr/bin/env python3
# SPDX-License-Identifier: Apache-2.0
"""Inputs that `perf_gate.py` generates, at a size that the caller chooses.

Each generator is a pure function of its size, so the base build and the head
build read the same bytes. The size counts the thing whose cost must stay
linear.
"""

from __future__ import annotations

import io
import struct
import zipfile

CATIA_MAGIC = b"V5_CFV2\x00"
CATIA_DIRECTORY = b"CATIA_V5 CB0001\x00"
# Object references are `u16`, and each body below takes `BODY_IDS` of them.
BODY_IDS = 24


def _le32(value: int) -> bytes:
    return struct.pack("<I", value)


def _be32(value: int) -> bytes:
    return struct.pack(">I", value)


def _record(cls: int, ident: int, payload: bytes) -> bytes:
    return bytes([0xB5, 0x03, cls, len(payload)]) + _le32(ident) + payload


def _ref(ident: int) -> bytes:
    return b"\x18" + struct.pack("<H", ident)


def _refs(idents: list[int]) -> bytes:
    return bytes([0x80 + len(idents)]) + b"".join(map(_ref, idents))


def _plane(x: float) -> bytes:
    plane = bytearray(121)
    plane[0] = 0x80
    for offset, value in (
        (1, x), (25, 1.0), (57, 1.0), (73, 1.0), (81, 1.0),
        (89, -1.0e7), (97, 1.0e7), (105, -1.0e7), (113, 1.0e7),
    ):
        plane[offset:offset + 8] = struct.pack("<d", value)
    return bytes(plane)


def _pcurve(surface: int, start: tuple[float, float], end: tuple[float, float]) -> bytes:
    return (
        b"\x81\x18" + struct.pack("<H", surface) + bytes([1, 5, 1, 1, 9, 1])
        + struct.pack("<2d", 0.0, 1.0) + b"\x09\x09"
        + struct.pack("<4d", *start, *end) + b"\x05\x05"
        + struct.pack("<4d", 0.0, 1.0, 1.0, 0.0) + b"\x00\x07"
    )


def _triangle_body(base: int, x: float) -> bytes:
    """One triangular sheet body: its records, vertex points, and `5b` group."""
    surface, loop, face = base, base + 7, base + 8
    pcurves = [base + 1 + k for k in range(3)]
    edges = [base + 4 + k for k in range(3)]
    vertices = [base + 9 + k for k in range(3)]
    rosters = [base + 12 + k for k in range(3)]
    incidences = [base + 15 + k for k in range(3)]
    group = base + 18
    out = bytearray(_record(0x27, surface, _plane(x)))
    corners = [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0)]
    for k, pcurve in enumerate(pcurves):
        out += _record(0x21, pcurve, _pcurve(surface, corners[k], corners[(k + 1) % 3]))
    for k, edge in enumerate(edges):
        stated = [pcurves[k], vertices[k], vertices[(k + 1) % 3],
                  incidences[k], incidences[(k + 1) % 3]]
        out += _record(0x5E, edge, b"\x85" + b"".join(map(_ref, stated)) + b"\x2a")
    loop_payload = bytearray(b"\x87")
    for pcurve, edge in zip(pcurves, edges):
        loop_payload += _ref(pcurve) + _ref(edge)
    loop_payload += _ref(surface) + b"\x83\x05\x05\x03" + b"\x01\x00\x01\x00\x01\x00" * 3 + b"\x01"
    out += _record(0x62, loop, bytes(loop_payload))
    out += _record(0x5F, face, b"\x82" + _ref(surface) + _ref(loop) + b"\x05")
    for vertex, roster in zip(vertices, rosters):
        out += _record(0x5D, vertex, b"\x81" + _ref(roster) + b"\x04")
    for roster, incidence in zip(rosters, incidences):
        out += _record(0x05, roster, b"\x81" + _ref(incidence))
    ends = (((0, 2), (0.0, 1.0)), ((0, 1), (1.0, 0.0)), ((1, 2), (1.0, 0.0)))
    for ident, (curves, parameters) in zip(incidences, ends):
        payload = bytearray(b"\x82" + _ref(pcurves[curves[0]]) + _ref(pcurves[curves[1]]) + b"\x82")
        for parameter in parameters:
            payload += struct.pack("<d", parameter) + b"\x81"
        out += _record(0x06, ident, bytes(payload))
    for u, v in corners:
        out += b"\x05\x08\x01" + struct.pack("<3f", x + u, v, 0.0)
    out += _record(0x5B, group, _refs([group + 1]))
    out += _record(0x65, group + 1, _refs([group + 2]))
    out += _record(0x60, group + 2, _refs([group + 3]))
    out += _record(0x61, group + 3, _refs([face]))
    return bytes(out)


def _catia_descriptor(name: str, offset: int, length: int) -> bytearray:
    block = bytearray(0x54)
    block[0x0C:0x10] = _be32(length)
    encoded = name.encode("utf-16-le")
    block[0x10:0x10 + len(encoded)] = encoded
    block[0x50:0x54] = _be32(1)
    return block + _be32(offset) + _be32(length) + _be32(length) + _be32(0) + _be32(0)


def _catia_package(directory_at: int, directory: bytes, body: bytes) -> bytes:
    return CATIA_MAGIC + _be32(directory_at) + _be32(len(directory)) + body + directory


def catia_bodies(count: int) -> bytes:
    """A CATPart whose visible-body list shows `count` one-face bodies."""
    if not 0 < count <= (0x10000 - 100) // BODY_IDS:
        raise ValueError(f"a CATPart holds at most {(0x10000 - 100) // BODY_IDS} bodies")
    bases = [100 + BODY_IDS * k for k in range(count)]
    main = b"".join(_triangle_body(base, 10.0 * k) for k, base in enumerate(bases))
    surf = b"\x00"

    inner_directory = (
        CATIA_DIRECTORY
        + _catia_descriptor("MainDataStream", 16, len(main))
        + _catia_descriptor("SurfacicReps", 16 + len(main), len(surf))
        + b"CB__END"
    )
    inner = _catia_package(16 + len(main) + len(surf), inner_directory, main + surf)

    # The container declaration that names the visible-body list.
    names = b"CATSeeBodyCont\x00CATSeeBodyCont\x00"
    names += bytes(-len(names) % 8)
    declaration = bytearray(40)
    declaration[8:12] = b"\x01\x00\x03\x00"
    declaration[12:16] = _le32(2)
    declaration[16:24] = b"\x01\x00\x6c\x00\x02\x00\x00\x00"
    declaration[32:36] = b"\x02\x00\x81\x20"
    declaration[36:40] = _le32(len(names) // 8 + 1)
    declaration += names + b"\x03\x00\xf7\x00\x03\x00\x00\x00"
    uuid = (0x4BBC295C, 0x00001048, 0x62EB7B6F, 0x00001825)
    declaration += b"".join(map(_be32, uuid))
    uuid_name = "4bbc295c_1048_62eb7b6f_1825"
    contents = f"Cont_{uuid_name}"

    metadata = bytearray(12)
    metadata[4:8] = _be32(15)
    metadata[8:12] = _be32(3)
    for identity, prefix, name in (
        (18, True, "CATPropertySets"), (17, True, "CATStorageProperty"), (16, False, contents),
    ):
        value = (struct.pack(">H", 3) if prefix else b"") + (name + "\x00").encode("utf-16-be")
        metadata += _be32(14 + len(value)) + _be32(identity) + struct.pack(">H", 2)
        metadata += _be32(len(value)) + value
    metadata[:4] = _be32(len(metadata))

    # Five counted lists. The first names the shown groups.
    shown = _le32(count) + b"".join(_le32(base + 18) for base in bases) + _le32(0) * 4

    body = bytearray()
    directory = bytearray(CATIA_DIRECTORY)
    for name, part in (("Data", declaration), (uuid_name, metadata), (contents, shown), ("Inner", inner)):
        encoded = name.encode("utf-16-le")
        directory += struct.pack("<H", len(encoded) + 2) + encoded + b"\x00\x00\x00"
        frame = _catia_descriptor("", 16 + len(body), len(part))
        frame[16:80] = bytes(64)
        directory += frame
        body += part
    directory += b"CB__END"
    return _catia_package(16 + len(body), bytes(directory), bytes(body))
