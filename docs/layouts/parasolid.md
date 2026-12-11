<!-- Generated from docs/layouts/parasolid.toml by
     crates/cadmpeg-layout-tables/tests/layout_tables/generate.rs. Do not edit by hand;
     run `UPDATE_LAYOUT_DOCS=1 cargo test -p cadmpeg-layout-tables`. -->

# `parasolid` record layouts

Source of truth: [`docs/formats/parasolid.md`](../../docs/formats/parasolid.md).
Table source: `docs/layouts/parasolid.toml`.

Covers the shared Parasolid XT fixed-record layouts: the §4.1 node-type
inventory, the §4.2 Deltas framing, the §5.1 topology node field maps, the
§6.1–§6.4 carrier payload prefixes, and the §6.7 B-spline payload records.
Each host carries these layouts in its embedded XT streams. The
specification prose is in `docs/formats/parasolid.md`.

## Composite types

| Type | Bytes | Endianness | Meaning |
| ---- | ----: | ---------- | ------- |
| `xmt_ref` | 2 | big | Parasolid XMT index, small form: a big-endian u16. The large form is a negative i16 remainder plus a u16 quotient and occupies 4 bytes, shifting every later fixed field in the record. |

## Tag inventory

| Tag | Name | Payload | Meaning | Spec |
| --- | ---- | ------: | ------- | ---- |
| `12` | BODY | 24 B | logical fixed record length, before escape and large-index shifts | §4.1 |
| `13` | SHELL | 24 B | logical fixed record length | §4.1 |
| `14` | FACE | 39 B | logical fixed record length | §4.1 |
| `15` | LOOP | 16 B | logical fixed record length | §4.1 |
| `16` | EDGE | 32 B | logical fixed record length | §4.1 |
| `17` | FIN | 23 B | logical fixed record length; FIN has no `node_id` | §4.1 |
| `18` | VERTEX | 28 B | logical fixed record length | §4.1 |
| `19` | REGION | 16 B | logical fixed record length | §4.1 |
| `29` | POINT | 40 B | logical fixed record length | §4.1 |
| `30` | LINE | 67 B | logical fixed record length | §4.1 |
| `31` | CIRCLE | 99 B | logical fixed record length | §4.1 |
| `32` | ELLIPSE | 107 B | logical fixed record length | §4.1 |
| `50` | PLANE | 91 B | logical fixed record length | §4.1 |
| `51` | CYLINDER | 99 B | logical fixed record length | §4.1 |
| `52` | CONE | 115 B | logical fixed record length | §4.1 |
| `53` | SPHERE | 99 B | logical fixed record length | §4.1 |
| `54` | TORUS | 107 B | logical fixed record length | §4.1 |
| `56` | BLEND_SURF | variable | 66 bytes plus escape and large-index shifts | §4.1 |
| `60` | OFFSET_SURF | 31 B | logical fixed record length | §4.1 |
| `67` | SWEPT_SURF | 53 B | logical fixed record length | §4.1 |
| `68` | SPUN_SURF | 165 B | logical fixed record length | §4.1 |
| `124` | B_SURFACE | 23 B | logical fixed record length | §4.1 |
| `133` | TRIMMED_CURVE | variable | 85 bytes plus escape and large-index shifts | §4.1 |
| `134` | B_CURVE | 23 B | logical fixed record length | §4.1 |
| `137` | SP_CURVE | variable | 33 bytes plus escape and large-index shifts | §4.1 |

## `analytic_common_header`

Spec §5.1 · layout: byte offsets · size: 19 B

Record-relative, after shifts. Each extended reference in the five-reference common header shifts the analytic payload and record end by two bytes, and the shifts accumulate.

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 8 | 2 | `attributes` | `xmt_ref` | — | spec | `attributes +8`, `owner +10` |
| 10 | 2 | `owner` | `xmt_ref` | — | spec | `owner +10`, `next +12` |
| 12 | 2 | `next` | `xmt_ref` | — | spec | `next +12`, `previous +14` |
| 14 | 2 | `previous` | `xmt_ref` | — | spec | `previous +14`, `group +16` |
| 16 | 2 | `group` | `xmt_ref` | — | spec | `group +16`, `sense +18` |
| 18 | 1 | `sense` | `u8` | — | spec | `sense +18` |

Unstated regions:

- `0..8` (8 B): Type tag, XMT index, and (for types carrying one) the `node_id:u32` at record offset +4. The spec states the common header only from +8.

## `face_node`

Spec §5.1 · layout: byte offsets · size: 39 B

Record-relative, after shifts. Unannotated fields are two-byte XMT references. FACE `tolerance` decodes as the sentinel `-3.14158e13` when unset. Any fixed record may place an envelope escape byte `ff` between its type and XMT fields, shifting every logical payload offset by one.

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 8 | 2 | `attributes` | `xmt_ref` | big | spec | \| FACE (14) \| `attributes +8`, `tolerance:f64 +10` |
| 10 | 8 | `tolerance` | `f64` | big | spec | `tolerance:f64 +10`, `next_face +18` |
| 18 | 2 | `next_face` | `xmt_ref` | big | spec | `next_face +18`, `prev_face +20` |
| 20 | 2 | `prev_face` | `xmt_ref` | big | spec | `prev_face +20`, `loop +22` |
| 22 | 2 | `loop` | `xmt_ref` | big | spec | `loop +22`, `shell +24` |
| 24 | 2 | `shell` | `xmt_ref` | big | spec | `shell +24`, `surface +26` |
| 26 | 2 | `surface` | `xmt_ref` | big | spec | `surface +26`, `sense +28` |
| 28 | 1 | `sense` | `u8` | big | spec | `sense +28`, `next_on_surface +29` |
| 29 | 2 | `next_on_surface` | `xmt_ref` | big | spec | `next_on_surface +29`, `prev_on_surface +31` |
| 31 | 2 | `prev_on_surface` | `xmt_ref` | big | spec | `prev_on_surface +31`, `next_front +33` |
| 33 | 2 | `next_front` | `xmt_ref` | big | spec | `next_front +33`, `prev_front +35` |
| 35 | 2 | `prev_front` | `xmt_ref` | big | spec | `prev_front +35`, `front_shell +37` |
| 37 | 2 | `front_shell` | `xmt_ref` | big | spec | `front_shell +37` |

Unstated regions:

- `0..8` (8 B): Type tag, XMT index, and the `node_id:u32` at record offset +4 (§5.1 states `Types carrying 'node_id:u32' place it at record offset '+4'`).

## `edge_node`

Spec §5.1 · layout: byte offsets · size: 32 B

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 8 | 2 | `attributes` | `xmt_ref` | big | spec | \| EDGE (16) \| `attributes +8`, `tolerance:f64 +10` |
| 10 | 8 | `tolerance` | `f64` | big | spec | `tolerance:f64 +10`, `fin +18` |
| 18 | 2 | `fin` | `xmt_ref` | big | spec | `fin +18`, `prev_edge +20` |
| 20 | 2 | `prev_edge` | `xmt_ref` | big | spec | `prev_edge +20`, `next_edge +22` |
| 22 | 2 | `next_edge` | `xmt_ref` | big | spec | `next_edge +22`, `curve +24` |
| 24 | 2 | `curve` | `xmt_ref` | big | spec | `curve +24`, `next_on_curve +26` |
| 26 | 2 | `next_on_curve` | `xmt_ref` | big | spec | `next_on_curve +26`, `prev_on_curve +28` |
| 28 | 2 | `prev_on_curve` | `xmt_ref` | big | spec | `prev_on_curve +28`, `owner +30` |
| 30 | 2 | `owner` | `xmt_ref` | big | spec | `owner +30` |

Unstated regions:

- `0..8` (8 B): Type tag, XMT index, and the `node_id:u32` at record offset +4.

## `fin_node`

Spec §5.1 · layout: byte offsets · size: 23 B

FIN has no `node_id`, so its field block starts at +4 rather than +8.

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 4 | 2 | `attributes` | `xmt_ref` | big | spec | \| FIN (17) \| `attributes +4`, `loop +6` |
| 6 | 2 | `loop` | `xmt_ref` | big | spec | `loop +6`, `forward_fin +8` |
| 8 | 2 | `forward_fin` | `xmt_ref` | big | spec | `forward_fin +8`, `backward_fin +10` |
| 10 | 2 | `backward_fin` | `xmt_ref` | big | spec | `backward_fin +10`, `vertex +12` |
| 12 | 2 | `vertex` | `xmt_ref` | big | spec | `vertex +12`, `other_fin +14` |
| 14 | 2 | `other_fin` | `xmt_ref` | big | spec | `other_fin +14`, `edge +16` |
| 16 | 2 | `edge` | `xmt_ref` | big | spec | `edge +16`, `curve +18` |
| 18 | 2 | `curve` | `xmt_ref` | big | spec | `curve +18`, `next_at_vertex +20` |
| 20 | 2 | `next_at_vertex` | `xmt_ref` | big | spec | `next_at_vertex +20`, `sense +22` |
| 22 | 1 | `sense` | `u8` | big | spec | `sense +22` |

Unstated regions:

- `0..4` (4 B): Type tag and XMT index. FIN carries no `node_id`, so its field block starts at +4.

## `vertex_node`

Spec §5.1 · layout: byte offsets · size: 28 B

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 8 | 2 | `attributes` | `xmt_ref` | big | spec | \| VERTEX (18) \| `attributes +8`, `fin +10` |
| 10 | 2 | `fin` | `xmt_ref` | big | spec | `fin +10`, `prev_vertex +12` |
| 12 | 2 | `prev_vertex` | `xmt_ref` | big | spec | `prev_vertex +12`, `next_vertex +14` |
| 14 | 2 | `next_vertex` | `xmt_ref` | big | spec | `next_vertex +14`, `point +16` |
| 16 | 2 | `point` | `xmt_ref` | big | spec | `point +16`, `tolerance:f64 +18` |
| 18 | 8 | `tolerance` | `f64` | big | spec | `tolerance:f64 +18`, `owner +26` |
| 26 | 2 | `owner` | `xmt_ref` | big | spec | `owner +26` |

Unstated regions:

- `0..8` (8 B): Type tag, XMT index, and the `node_id:u32` at record offset +4.

## `loop_node`

Spec §5.1 · layout: byte offsets · size: 16 B

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 8 | 2 | `attributes` | `xmt_ref` | big | spec | \| LOOP (15) \| `attributes +8`, `fin +10` |
| 10 | 2 | `fin` | `xmt_ref` | big | spec | `fin +10`, `face +12` |
| 12 | 2 | `face` | `xmt_ref` | big | spec | `face +12`, `next_loop +14` |
| 14 | 2 | `next_loop` | `xmt_ref` | big | spec | `next_loop +14` |

Unstated regions:

- `0..8` (8 B): Type tag, XMT index, and the `node_id:u32` at record offset +4.

## `shell_node`

Spec §5.1 · layout: byte offsets · size: 24 B

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 4 | 4 | `node_id` | `u32` | big | spec | \| SHELL (13) \| `node_id +4`, `attributes +8` (=1) |
| 8 | 2 | `attributes` | `xmt_ref` | big | spec | `attributes +8` (=1), `body_ref +10` |
| 10 | 2 | `body_ref` | `xmt_ref` | big | spec | `body_ref +10`, `next_shell +12` (=1) |
| 12 | 2 | `next_shell` | `xmt_ref` | big | spec | `next_shell +12` (=1), `first_face +14` |
| 14 | 2 | `first_face` | `xmt_ref` | big | spec | `first_face +14`, sentinels `+16/+18` (=1) |
| 16 | 2 | `sentinel_16` | `xmt_ref` | big | spec | sentinels `+16/+18` (=1), `region_ref +20` |
| 18 | 2 | `sentinel_18` | `xmt_ref` | big | spec | sentinels `+16/+18` (=1), `region_ref +20` |
| 20 | 2 | `region_ref` | `xmt_ref` | big | spec | `region_ref +20`, `face_anchor +22` |
| 22 | 2 | `face_anchor` | `xmt_ref` | big | spec | `face_anchor +22` (`1` or `first_face`) |

Unstated regions:

- `0..4` (4 B): Type tag and XMT index; the spec's field list starts at the `node_id` at +4.

## `point_node`

Spec §5.1 · layout: byte offsets · size: 40 B

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 8 | 2 | `attributes` | `xmt_ref` | big | spec | \| POINT (29) \| `attributes +8`, `owner +10` |
| 10 | 2 | `owner` | `xmt_ref` | big | spec | `owner +10`, `next +12` |
| 12 | 2 | `next` | `xmt_ref` | big | spec | `next +12`, `prev +14` |
| 14 | 2 | `prev` | `xmt_ref` | big | spec | `prev +14`, `xyz:3×f64 +16` |
| 16 | 24 | `xyz` | `f64[3]` | big | spec | `xyz:3×f64 +16` (meters) |

Unstated regions:

- `0..8` (8 B): Type tag, XMT index, and the `node_id:u32` at record offset +4.

## `line_payload`

Spec §6.1 · layout: byte offsets · size: 67 B

Payload offsets are relative to the record's type tag, after the common header (§5.1). Each point or vector is three f64 BE. The 67-byte total is the §4.1 fixed record length for type 30.

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 19 | 24 | `point` | `f64[3]` | big | spec | \| LINE (30) \| point `+19`, direction `+43` \| |
| 43 | 24 | `direction` | `f64[3]` | big | spec | point `+19`, direction `+43` |

Unstated regions:

- `0..19` (19 B): Type tag, XMT index, `node_id`, and the §5.1 common header through `sense +18`.

## `circle_payload`

Spec §6.1 · layout: byte offsets · size: 99 B

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 19 | 24 | `center` | `f64[3]` | big | spec | \| CIRCLE (31) \| center `+19`, normal `+43` |
| 43 | 24 | `normal` | `f64[3]` | big | spec | normal `+43`, x_axis `+67`, radius `+91` |
| 67 | 24 | `x_axis` | `f64[3]` | big | spec | x_axis `+67`, radius `+91` |
| 91 | 8 | `radius` | `f64` | big | spec | center `+19`, normal `+43`, x_axis `+67`, radius `+91` |

Unstated regions:

- `0..19` (19 B): Type tag, XMT index, `node_id`, and the §5.1 common header through `sense +18`.

## `ellipse_payload`

Spec §6.1 · layout: byte offsets · size: 107 B

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 19 | 24 | `center` | `f64[3]` | big | spec | \| ELLIPSE (32) \| center `+19`, normal `+43` |
| 43 | 24 | `normal` | `f64[3]` | big | spec | \| ELLIPSE (32) \| center `+19`, normal `+43`, x_axis `+67` |
| 67 | 24 | `x_axis` | `f64[3]` | big | spec | x_axis `+67`, major `+91`, minor `+99` |
| 91 | 8 | `major` | `f64` | big | spec | major `+91`, minor `+99` |
| 99 | 8 | `minor` | `f64` | big | spec | minor `+99` |

Unstated regions:

- `0..19` (19 B): Type tag, XMT index, `node_id`, and the §5.1 common header through `sense +18`.

## `plane_payload`

Spec §6.1 · layout: byte offsets · size: 91 B

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 19 | 24 | `origin` | `f64[3]` | big | spec | \| PLANE (50) \| origin `+19`, normal `+43`, x_axis `+67` \| |
| 43 | 24 | `normal` | `f64[3]` | big | spec | \| PLANE (50) \| origin `+19`, normal `+43`, x_axis `+67` \| |
| 67 | 24 | `x_axis` | `f64[3]` | big | spec | \| PLANE (50) \| origin `+19`, normal `+43`, x_axis `+67` \| |

Unstated regions:

- `0..19` (19 B): Type tag, XMT index, `node_id`, and the §5.1 common header through `sense +18`.

## `cylinder_payload`

Spec §6.1 · layout: byte offsets · size: 99 B

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 19 | 24 | `origin` | `f64[3]` | big | spec | \| CYLINDER (51) \| origin `+19`, axis `+43` |
| 43 | 24 | `axis` | `f64[3]` | big | spec | \| CYLINDER (51) \| origin `+19`, axis `+43`, radius `+67` |
| 67 | 8 | `radius` | `f64` | big | spec | radius `+67`, x_axis `+75` \| |
| 75 | 24 | `x_axis` | `f64[3]` | big | spec | x_axis `+75` \| |

Unstated regions:

- `0..19` (19 B): Type tag, XMT index, `node_id`, and the §5.1 common header through `sense +18`.

## `cone_payload`

Spec §6.1 · layout: byte offsets · size: 115 B

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 19 | 24 | `origin` | `f64[3]` | big | spec | \| CONE (52) \| origin `+19`, axis `+43` |
| 43 | 24 | `axis` | `f64[3]` | big | spec | \| CONE (52) \| origin `+19`, axis `+43`, radius `+67` |
| 67 | 8 | `radius` | `f64` | big | spec | radius `+67`, sin_half `+75` |
| 75 | 8 | `sin_half` | `f64` | big | spec | sin_half `+75`, cos_half `+83` |
| 83 | 8 | `cos_half` | `f64` | big | spec | cos_half `+83`, x_axis `+91` |
| 91 | 24 | `x_axis` | `f64[3]` | big | spec | cos_half `+83`, x_axis `+91` \| |

Unstated regions:

- `0..19` (19 B): Type tag, XMT index, `node_id`, and the §5.1 common header through `sense +18`.

## `sphere_payload`

Spec §6.1 · layout: byte offsets · size: 99 B

Note the slot order: the radius sits between the centre and the axis.

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 19 | 24 | `center` | `f64[3]` | big | spec | \| SPHERE (53) \| center `+19`, radius `+43` |
| 43 | 8 | `radius` | `f64` | big | spec | radius `+43`, axis `+51` |
| 51 | 24 | `axis` | `f64[3]` | big | spec | axis `+51`, x_axis `+75` |
| 75 | 24 | `x_axis` | `f64[3]` | big | spec | \| SPHERE (53) \| center `+19`, radius `+43`, axis `+51`, x_axis `+75` \| |

Unstated regions:

- `0..19` (19 B): Type tag, XMT index, `node_id`, and the §5.1 common header through `sense +18`.

## `torus_payload`

Spec §6.1 · layout: byte offsets · size: 107 B

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 19 | 24 | `center` | `f64[3]` | big | spec | \| TORUS (54) \| center `+19`, axis `+43` |
| 43 | 24 | `axis` | `f64[3]` | big | spec | \| TORUS (54) \| center `+19`, axis `+43`, major `+67` |
| 67 | 8 | `major` | `f64` | big | spec | major `+67`, minor `+75` |
| 75 | 8 | `minor` | `f64` | big | spec | minor `+75`, x_axis `+83` |
| 83 | 24 | `x_axis` | `f64[3]` | big | spec | x_axis `+83` \| |

Unstated regions:

- `0..19` (19 B): Type tag, XMT index, `node_id`, and the §5.1 common header through `sense +18`.

## `swept_surf_payload`

Spec §6.1 · layout: byte offsets · size: 53 B

The compact partition record ends after `scale`, closing the §4.1 length of 53.

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 19 | 2 | `section` | `xmt_ref` | big | spec | `section` ref `+19` |
| 21 | 24 | `sweep` | `f64[3]` | big | spec | `sweep:v` at `+21` in meters |
| 45 | 8 | `scale` | `f64` | big | spec | `scale:f64 +45` |

Unstated regions:

- `0..19` (19 B): Type tag, XMT index, `node_id`, and the §5.1 common header through `sense +18`.

## `spun_surf_payload`

Spec §6.1 · layout: byte offsets · size: 165 B

The compact partition record ends after `scale`, closing the §4.1 length of 165.

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 19 | 2 | `profile` | `xmt_ref` | big | spec | `profile` ref `+19` |
| 21 | 24 | `base` | `f64[3]` | big | spec | `base:v` at `+21` |
| 45 | 24 | `axis` | `f64[3]` | big | spec | `axis:v` at `+45` |
| 69 | 24 | `start` | `f64[3]` | big | spec | `start:v` at `+69` |
| 93 | 24 | `end` | `f64[3]` | big | spec | `end:v` at `+93` |
| 117 | 8 | `start_param` | `f64` | big | spec | `start_param:f64 +117` |
| 125 | 8 | `end_param` | `f64` | big | spec | `end_param:f64 +125` |
| 133 | 24 | `x_axis` | `f64[3]` | big | spec | `x_axis:v` at `+133` |
| 157 | 8 | `scale` | `f64` | big | spec | `scale:f64 +157` |

Unstated regions:

- `0..19` (19 B): Type tag, XMT index, `node_id`, and the §5.1 common header through `sense +18`.

## `offset_surf_payload`

Spec §6.1 · layout: byte offsets · size: 31 B

The compact partition record ends after `offset_distance`, closing the §4.1 length of 31. The status-framed deltas form continues with one finite `state_scalar:f64 BE` outside this extent.

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 19 | 1 | `discriminator` | `u8` | big | spec | discriminator byte `+19` (`V`/`I`/`U`) |
| 20 | 1 | `true_offset` | `u8` | big | spec | `true_offset:u8 +20` (`0`/`1`) |
| 21 | 2 | `base_surface` | `xmt_ref` | big | spec | base surface ref `+21`, finite `offset_distance:f64 +23` |
| 23 | 8 | `offset_distance` | `f64` | big | spec | finite `offset_distance:f64 +23` (meters) |

Unstated regions:

- `0..19` (19 B): Type tag, XMT index, `node_id`, and the §5.1 common header through `sense +18`.

## `trimmed_curve_payload`

Spec §6.4 · layout: byte offsets · size: 85 B

A large-index basis-curve reference shifts every later field by two bytes.

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 19 | 2 | `basis_curve` | `xmt_ref` | big | spec | basis_curve ref `+19` (large-index capable → shifts later fields +2) |
| 21 | 24 | `point_1` | `f64[3]` | big | spec | `point_1 +21`, `point_2 +45` |
| 45 | 24 | `point_2` | `f64[3]` | big | spec | `point_2 +45`, `parm_1:f64 +69` |
| 69 | 8 | `parm_1` | `f64` | big | spec | `parm_1:f64 +69`, `parm_2:f64 +77` |
| 77 | 8 | `parm_2` | `f64` | big | spec | `parm_2:f64 +77` |

Unstated regions:

- `0..19` (19 B): Type tag, XMT index, `node_id`, and the §5.1 common header through `sense +18`.

## `sp_curve_payload`

Spec §6.4 · layout: byte offsets · size: 33 B

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 19 | 2 | `surface` | `xmt_ref` | big | spec | surface ref `+19`, b_curve ref `+21` |
| 21 | 2 | `b_curve` | `xmt_ref` | big | spec | b_curve ref `+21`, original ref `+23` |
| 23 | 2 | `original` | `xmt_ref` | big | spec | original ref `+23`, `tolerance_to_original:f64 +25` |
| 25 | 8 | `tolerance_to_original` | `f64` | big | spec | `tolerance_to_original:f64 +25` (after ref shifts) |

Unstated regions:

- `0..19` (19 B): Type tag, XMT index, `node_id`, and the §5.1 common header through `sense +18`.

## `intersection_type_38`

Spec §6.3 · layout: byte offsets · size: 31 B

The record is 31 bytes with the appended `intersection_data` reference, as §4.1 gives, and 29 bytes without it.

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 19 | 2 | `ref0_primary_support` | `xmt_ref` | big | spec | five construction xmt references at `+19,+21,+23,+25,+27` |
| 21 | 2 | `ref1_second_support_bridge` | `xmt_ref` | big | spec | five construction xmt references at `+19,+21,+23,+25,+27` |
| 23 | 2 | `ref2_chart` | `xmt_ref` | big | spec | \| 2 \| `0x28` CHART_s seed/control polyline \| |
| 25 | 2 | `ref3_term_start` | `xmt_ref` | big | spec | \| 3/4 \| `0x29` term_use start / end endpoint \| |
| 27 | 2 | `ref4_term_end` | `xmt_ref` | big | spec | \| 3/4 \| `0x29` term_use start / end endpoint \| |
| 29 | 2 | `ref5_values_array` | `xmt_ref` | big | spec | adds a sixth reference at `+29` |

Unstated regions:

- `0..19` (19 B): Type tag, XMT index, `node_id`, and the §5.1 common header through `sense +18`.

## `chart_s_preamble`

Spec §6.3 · layout: byte offsets · size: 52 B

Offsets are relative to `pre`, the end of the `count` and `xmt` fields. The Hvec block always starts at `pre+52`. Field offsets are derived by laying the spec's ordered field list out from `pre`; the stated `pre+52` block start confirms the arithmetic.

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 8 | `base_parameter` | `f64` | big | derived | Offset derived by laying the stated ordered field list out from `pre`. |
| 8 | 8 | `base_scale` | `f64` | big | derived | Offset derived by laying the stated ordered field list out from `pre`. |
| 16 | 4 | `chart_count` | `u32` | big | derived | Offset derived by laying the stated ordered field list out from `pre`. |
| 20 | 8 | `chordal_error` | `f64` | big | derived | Offset derived by laying the stated ordered field list out from `pre`. |
| 28 | 8 | `angular_error` | `f64` | big | derived | Offset derived by laying the stated ordered field list out from `pre`. |
| 36 | 16 | `parameter_error` | `f64[2]` | big | derived | Offset derived by laying the stated ordered field list out from `pre`; it closes the stated `pre+52` Hvec block start exactly. |

Cross-checked against code:

- `crates/cadmpeg-parasolid/src/xt/carrier/intersection/chart_samples.rs` — The parser's sentinel matches the stated absent-parameter pair.

## `nurbs_surface_descriptor_prefix`

Spec §6.2 · layout: byte offsets · size: 34 B

Offsets are relative to the type tag after the optional envelope and large-index shift. The prefix ends after the vertex dimension; the later reference layout is variable-width.

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 4 | 1 | `u_periodic` | `u8` | big | spec | `u_periodic +4`, `v_periodic +5` |
| 5 | 1 | `v_periodic` | `u8` | big | spec | `u_periodic +4`, `v_periodic +5` |
| 6 | 2 | `u_degree` | `u16` | big | spec | `u_degree +6`, `v_degree +8` |
| 8 | 2 | `v_degree` | `u16` | big | spec | `u_degree +6`, `v_degree +8` |
| 10 | 4 | `u_pole_count` | `u32` | big | spec | `u_pole_count +10`, `v_pole_count +14` |
| 14 | 4 | `v_pole_count` | `u32` | big | spec | `u_pole_count +10`, `v_pole_count +14` |
| 18 | 1 | `u_knot_type` | `u8` | big | spec | U/V knot types `+18/+19` |
| 19 | 1 | `v_knot_type` | `u8` | big | spec | U/V knot types `+18/+19` |
| 20 | 4 | `u_distinct_knot_count` | `u32` | big | spec | distinct-knot counts `+20/+24` |
| 24 | 4 | `v_distinct_knot_count` | `u32` | big | spec | distinct-knot counts `+20/+24` |
| 28 | 1 | `rational` | `u8` | big | spec | rational `+28` |
| 32 | 2 | `dimension` | `u16` | big | spec | vertex dimension `+32` |

Unstated regions:

- `29..32` (3 B): U/V closed flags and surface form.
- `0..4` (4 B): Type tag and the encoded XMT identity.

## `nurbs_knot_array_count_prefix`

Spec §6.7 · layout: byte offsets · size: 6 B

The type is 127 or 128. Offsets exclude the optional envelope; an envelope shifts the count and following XMT by one byte. The variable-width XMT follows the prefix.

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 2 | `type_tag` | `u16` | big | spec | `00 7f [ff], count:u32 BE, xmt, value[count]:u16 BE` |
| 2 | 4 | `count` | `u32` | big | spec | Without the optional envelope, the count starts at offset 2 and the XMT at offset 6 for types 127 and 128. |

## `nurbs_curve_descriptor_prefix`

Spec §6.2 · layout: byte offsets · size: 21 B

Offsets are relative to the type tag after the optional envelope and large-index shift. The reference lane begins at +21 or +23 depending on the selected descriptor framing.

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 4 | 2 | `degree` | `u16` | big | spec | `degree +4`, `pole_count +6` |
| 6 | 4 | `pole_count` | `u32` | big | spec | `pole_count +6`, `dimension +10` |
| 10 | 2 | `dimension` | `u16` | big | spec | `dimension +10` (2=UV, 3=XYZ) |
| 12 | 4 | `distinct_knot_count` | `u32` | big | spec | distinct-knot `+12` |
| 16 | 1 | `knot_type` | `u8` | big | spec | knot type `+16` |
| 17 | 1 | `periodic` | `u8` | big | spec | periodic/closed/rational `+17/+18/+19` |
| 18 | 1 | `closed` | `u8` | big | spec | periodic/closed/rational `+17/+18/+19` |
| 19 | 1 | `rational` | `u8` | big | spec | periodic/closed/rational `+17/+18/+19` |
| 20 | 1 | `curve_form` | `u8` | big | spec | curve form `+20` |

Unstated regions:

- `0..4` (4 B): Type tag and the encoded XMT identity.

## `b_curve_short`

Spec §6.2 · layout: byte offsets · size: 21 B

Offsets are relative to the byte after the two-byte type tag, with short XMT references and no envelope escape.

Parsed by:
- `crates/cadmpeg-parasolid/src/xt/emitted/spline.rs`
- `crates/cadmpeg-codec-sldprt/src/parasolid/control_vertices.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 6 | 2 | `attributes` | `xmt_ref` | big | derived | The §5.1 common-header `attributes +8` less the two-byte type tag. |
| 16 | 1 | `sense` | `u8` | big | derived | The stated `+18` less the two-byte type tag. |
| 17 | 2 | `nurbs` | `xmt_ref` | big | derived | The stated `+19` less the two-byte type tag. |
| 19 | 2 | `data` | `xmt_ref` | big | derived | The stated `+21` less the two-byte type tag. |

Unstated regions:

- `0..6` (6 B): XMT identity and node identifier of the common header.
- `8..16` (8 B): Owner, next, previous, and fourth common-header references.

## `bspline_vertices_header`

Spec §6.7 · layout: byte offsets · size: 6 B

Offsets are relative to the byte after the type tag and the optional envelope escape, with a short XMT. The values start at +6.

Parsed by:
- `crates/cadmpeg-parasolid/src/xt/emitted/spline.rs`
- `crates/cadmpeg-codec-sldprt/src/parasolid/control_vertices.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `count` | `u32` | big | spec | double_count:u32 BE |
| 4 | 2 | `xmt` | `xmt_ref` | big | spec | double_count:u32 BE, xmt |

## `parasolid_transmit_prefix`

Spec §6.3 · layout: byte offsets · size: 6 B

The counted description starts immediately after this fixed prefix. Its byte length excludes the prefix and the following counted schema.

Parsed by:
- `crates/cadmpeg-parasolid/src/xt/stream.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 2 | `signature` | `bytes[2]` | big | spec | The big-endian u32 at offset 2 after `PS` counts the description bytes that start at offset 6. · value `[80, 83]` |
| 2 | 4 | `description_length` | `u32` | big | spec | The big-endian u32 at offset 2 after `PS` counts the description bytes that start at offset 6. |

## `pmark_scalar_tail`

Spec §4.2 · layout: byte offsets · size: 21 B

Relative to the endpoint of the five variable-width XMT indices, excluding the type tag and first-use schema information.

Parsed by:
- `crates/cadmpeg-parasolid/src/deltas/pmark_state.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `n_new_nodes` | `u32` | big | spec | A PMARK scalar tail starts immediately after the five encoded indices. |
| 4 | 4 | `n_del_nodes` | `u32` | big | spec | A PMARK scalar tail starts immediately after the five encoded indices. |
| 8 | 4 | `n_copy_mod_nodes` | `u32` | big | spec | A PMARK scalar tail starts immediately after the five encoded indices. |
| 12 | 4 | `delta_key` | `u32` | big | spec | A PMARK scalar tail starts immediately after the five encoded indices. |
| 16 | 1 | `delta_is_forward` | `u8` | big | spec | A PMARK scalar tail starts immediately after the five encoded indices. |
| 17 | 4 | `identifier` | `u32` | big | spec | A PMARK scalar tail starts immediately after the five encoded indices. |

## `deltas_section_terminator`

Spec §4.2 · layout: byte offsets · size: 4 B

Closes the enclosing leading, map, or PMARK section. In the exact final position after a map section, the same bytes form FinalTerminator.

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 4 | `terminator` | `bytes[4]` | big | spec | After the prefix, sections have this grammar. `T` is `00 01 00 01`. · value `[0, 1, 0, 1]` |

## `deltas_map_tail`

Spec §4.2 · layout: byte offsets · size: 6 B

Relative to the endpoint of the variable-width nonnull XMT/kind pairs.

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 2 | `null_xmt` | `u16` | big | spec | at `+0` and the terminal bytes at `+2`, relative to the end of the entry pairs. · value `1` |
| 2 | 4 | `terminal_bytes` | `bytes[4]` | big | spec | at `+0` and the terminal bytes at `+2`, relative to the end of the entry pairs. |

## `face_bare`

Spec §5.1 · layout: byte offsets · size: 37 B

Body-relative offsets after the type tag and the optional first-use `ff`, with every index small. Each large index moves the fields after it by two bytes.

Parsed by:
- `crates/cadmpeg-parasolid/src/xt/emitted/topology.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 2 | `identity` | `u16` | big | spec | \| `face_bare` \| 37 \| `identity +0` (u16) |
| 2 | 4 | `node_id` | `u32` | big | spec | `node_id +2` (u32) |
| 6 | 2 | `attributes_head` | `u16` | big | spec | `attributes_head +6` (u16) |
| 8 | 8 | `tolerance` | `f64` | big | spec | `tolerance +8` (f64) |
| 16 | 10 | `refs` | `u16[5]` | big | spec | `refs +16` (u16[5]) |
| 26 | 1 | `sense` | `u8` | big | spec | `sense +26` (u8) |
| 27 | 10 | `surface_front_refs` | `u16[5]` | big | spec | `surface_front_refs +27` (u16[5]) |

## `face_tripled`

Spec §5.1 · layout: byte offsets · size: 48 B

Body-relative offsets after the type tag and the optional first-use `ff`, with every index small. Each large index moves the fields after it by two bytes.

Parsed by:
- `crates/cadmpeg-parasolid/src/xt/emitted/topology.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 2 | `identity` | `u16` | big | spec | \| `face_tripled` \| 48 \| `identity +0` (u16) |
| 2 | 4 | `node_id` | `u32` | big | spec | `node_id +2` (u32) |
| 6 | 3 | `attributes_head` | `bytes[3]` | big | spec | `attributes_head +6` (bytes[3]) |
| 9 | 8 | `tolerance` | `f64` | big | spec | `tolerance +9` (f64) |
| 17 | 15 | `refs` | `bytes[15]` | big | spec | `refs +17` (bytes[15]) |
| 32 | 1 | `sense` | `u8` | big | spec | `sense +32` (u8) |
| 33 | 15 | `surface_front_refs` | `bytes[15]` | big | spec | `surface_front_refs +33` (bytes[15]) |

## `loop_bare`

Spec §5.1 · layout: byte offsets · size: 14 B

Body-relative offsets after the type tag and the optional first-use `ff`, with every index small. Each large index moves the fields after it by two bytes.

Parsed by:
- `crates/cadmpeg-parasolid/src/xt/emitted/topology.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 2 | `identity` | `u16` | big | spec | \| `loop_bare` \| 14 \| `identity +0` (u16) |
| 2 | 4 | `node_id` | `u32` | big | spec | `node_id +2` (u32) |
| 6 | 8 | `refs` | `u16[4]` | big | spec | `refs +6` (u16[4]) |

## `loop_tripled`

Spec §5.1 · layout: byte offsets · size: 18 B

Body-relative offsets after the type tag and the optional first-use `ff`, with every index small. Each large index moves the fields after it by two bytes.

Parsed by:
- `crates/cadmpeg-parasolid/src/xt/emitted/topology.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 2 | `identity` | `u16` | big | spec | \| `loop_tripled` \| 18 \| `identity +0` (u16) |
| 2 | 4 | `node_id` | `u32` | big | spec | `node_id +2` (u32) |
| 6 | 12 | `refs` | `bytes[12]` | big | spec | `refs +6` (bytes[12]) |

## `edge_bare`

Spec §5.1 · layout: byte offsets · size: 30 B

Body-relative offsets after the type tag and the optional first-use `ff`, with every index small. Each large index moves the fields after it by two bytes.

Parsed by:
- `crates/cadmpeg-parasolid/src/xt/emitted/topology.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 2 | `identity` | `u16` | big | spec | \| `edge_bare` \| 30 \| `identity +0` (u16) |
| 2 | 4 | `node_id` | `u32` | big | spec | `node_id +2` (u32) |
| 6 | 2 | `attributes_head` | `u16` | big | spec | `attributes_head +6` (u16) |
| 8 | 8 | `tolerance` | `f64` | big | spec | `tolerance +8` (f64) |
| 16 | 14 | `refs` | `u16[7]` | big | spec | `refs +16` (u16[7]) |

## `edge_tripled`

Spec §5.1 · layout: byte offsets · size: 38 B

Body-relative offsets after the type tag and the optional first-use `ff`, with every index small. Each large index moves the fields after it by two bytes.

Parsed by:
- `crates/cadmpeg-parasolid/src/xt/emitted/topology.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 2 | `identity` | `u16` | big | spec | \| `edge_tripled` \| 38 \| `identity +0` (u16) |
| 2 | 4 | `node_id` | `u32` | big | spec | `node_id +2` (u32) |
| 6 | 3 | `attributes_head` | `bytes[3]` | big | spec | `attributes_head +6` (bytes[3]) |
| 9 | 8 | `tolerance` | `f64` | big | spec | `tolerance +9` (f64) |
| 17 | 21 | `refs` | `bytes[21]` | big | spec | `refs +17` (bytes[21]) |

## `fin_bare`

Spec §5.1 · layout: byte offsets · size: 21 B

Body-relative offsets after the type tag and the optional first-use `ff`, with every index small. Each large index moves the fields after it by two bytes.

Parsed by:
- `crates/cadmpeg-parasolid/src/xt/emitted/topology.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 2 | `identity` | `u16` | big | spec | \| `fin_bare` \| 21 \| `identity +0` (u16) |
| 2 | 18 | `refs` | `u16[9]` | big | spec | `refs +2` (u16[9]) |
| 20 | 1 | `sense` | `u8` | big | spec | `sense +20` (u8) |

## `fin_tripled`

Spec §5.1 · layout: byte offsets · size: 30 B

Body-relative offsets after the type tag and the optional first-use `ff`, with every index small. Each large index moves the fields after it by two bytes.

Parsed by:
- `crates/cadmpeg-parasolid/src/xt/emitted/topology.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 2 | `identity` | `u16` | big | spec | \| `fin_tripled` \| 30 \| `identity +0` (u16) |
| 2 | 27 | `refs` | `bytes[27]` | big | spec | `refs +2` (bytes[27]) |
| 29 | 1 | `sense` | `u8` | big | spec | `sense +29` (u8) |

## `vertex_bare`

Spec §5.1 · layout: byte offsets · size: 26 B

Body-relative offsets after the type tag and the optional first-use `ff`, with every index small. Each large index moves the fields after it by two bytes.

Parsed by:
- `crates/cadmpeg-parasolid/src/xt/emitted/topology.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 2 | `identity` | `u16` | big | spec | \| `vertex_bare` \| 26 \| `identity +0` (u16) |
| 2 | 4 | `node_id` | `u32` | big | spec | `node_id +2` (u32) |
| 6 | 10 | `refs` | `u16[5]` | big | spec | `refs +6` (u16[5]) |
| 16 | 8 | `tolerance` | `f64` | big | spec | `tolerance +16` (f64) |
| 24 | 2 | `owner` | `u16` | big | spec | `owner +24` (u16) |

## `vertex_tripled`

Spec §5.1 · layout: byte offsets · size: 32 B

Body-relative offsets after the type tag and the optional first-use `ff`, with every index small. Each large index moves the fields after it by two bytes.

Parsed by:
- `crates/cadmpeg-parasolid/src/xt/emitted/topology.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 2 | `identity` | `u16` | big | spec | \| `vertex_tripled` \| 32 \| `identity +0` (u16) |
| 2 | 4 | `node_id` | `u32` | big | spec | `node_id +2` (u32) |
| 6 | 15 | `refs` | `bytes[15]` | big | spec | `refs +6` (bytes[15]) |
| 21 | 8 | `tolerance` | `f64` | big | spec | `tolerance +21` (f64) |
| 29 | 3 | `owner` | `bytes[3]` | big | spec | `owner +29` (bytes[3]) |

## `point_bare`

Spec §5.1 · layout: byte offsets · size: 38 B

Body-relative offsets after the type tag and the optional first-use `ff`, with every index small. Each large index moves the fields after it by two bytes.

Parsed by:
- `crates/cadmpeg-parasolid/src/xt/emitted/topology.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 2 | `identity` | `u16` | big | spec | \| `point_bare` \| 38 \| `identity +0` (u16) |
| 2 | 4 | `node_id` | `u32` | big | spec | `node_id +2` (u32) |
| 6 | 8 | `refs` | `u16[4]` | big | spec | `refs +6` (u16[4]) |
| 14 | 24 | `xyz` | `f64[3]` | big | spec | `xyz +14` (f64[3]) |

## `point_tripled`

Spec §5.1 · layout: byte offsets · size: 42 B

Body-relative offsets after the type tag and the optional first-use `ff`, with every index small. Each large index moves the fields after it by two bytes.

Parsed by:
- `crates/cadmpeg-parasolid/src/xt/emitted/topology.rs`

| Offset | Size | Field | Type | Endian | Src | Meaning |
| -----: | ---: | ----- | ---- | ------ | --- | ------- |
| 0 | 2 | `identity` | `u16` | big | spec | \| `point_tripled` \| 42 \| `identity +0` (u16) |
| 2 | 4 | `node_id` | `u32` | big | spec | `node_id +2` (u32) |
| 6 | 12 | `refs` | `bytes[12]` | big | spec | `refs +6` (bytes[12]) |
| 18 | 24 | `xyz` | `f64[3]` | big | spec | `xyz +18` (f64[3]) |

## Not tabulated

| Area | Spec | Reason |
| ---- | ---- | ------ |
| B_SURFACE and B_CURVE counted payload and reference tails (§6.2) | §6.2 | Types 45, 125-128, and 135-136 carry counted arrays and variable-width reference tails whose element counts and XMT widths drive every later position. The fixed descriptor prefixes are tabulated above. |
| Deltas physical record grammars (§4.2) | §4.2 | Effective schema plans determine ordinary-node field order and variable extents. Status-free PARTITION/PMARK prefixes and enclosing sections have distinct grammars; one fixed layout does not describe these productions. |
