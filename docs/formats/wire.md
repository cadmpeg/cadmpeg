<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# Autodesk Alias `.wire` binary model specification

An Autodesk Alias `.wire` file is a binary model container that carries an ASCII product banner and version field at offset `0x0C` (`12`) from the start of the file.

## 1. Header layout

| Offset | Size | Type | Meaning |
| --- | --- | --- | --- |
| `0x00` | 12 | `[u8; 12]` | Opaque leading header prefix (semantics recorded in open items). |
| `0x0C` | 24 | ASCII padded | Product banner beginning with `Alias PowerAnimator` (19 bytes) or `Alias Studio` (12 bytes), padded with `0x00` or `0x20` bytes through offset `0x24`. |
| `0x24` | 4+ | ASCII | Version field prefix (for example, `07.` at `0x24..0x27`, or `8.5`/`9.0` at `0x25..0x28`). |

## 2. Verified signatures

| Dialect | PRONOM PUID | Offset `0x0C` product banner | Offset `0x24..0x28` bytes | Minimum length |
| --- | --- | --- | --- | --- |
| `wire:poweranimator-7` | `fmt/1916` | `Alias PowerAnimator` + five `0x00` bytes (`0x1F..0x24`) | `07.` at `0x24..0x27` | `0x27` (39 bytes) |
| `wire:studio-8.5` | `fmt/1170` | `Alias Studio` + padding separator (`0x00` or `0x20`) | `8.5` at `0x25..0x28` | `0x28` (40 bytes) |
| `wire:poweranimator-9.0` | `fmt/1171` | `Alias PowerAnimator` + padding separator (`0x00` or `0x20`) | `9.0` at `0x25..0x28` | `0x28` (40 bytes) |
| `wire:studio-9.0` | `fmt/1175` | `Alias Studio` + padding separator (`0x00` or `0x20`) | `9.0` at `0x25..0x28` | `0x28` (40 bytes) |

Files carrying `Alias PowerAnimator` or `Alias Studio` followed by `0x00`/`0x20` padding through `0x24` and an ASCII digit/dot version prefix at `0x24..0x28` outside those four signatures classify under `wire:unknown` as residual with `wire/source.dialect-unverified`.
