<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# MJCF open items

### MJCF-01. External files, closed loops, and MuJoCo-compiled checks

**Question.** Which remaining MJCF features require multi-file or simulator-level lowering?

**Known.** Single-file decoding now lowers `<compiler>`, `<option>`, nested `<default>` classes with `childclass` propagation, `<asset>` materials and inline meshes, `<worldbody>` body trees (with `pos`, `quat`, `euler`, `axisangle`, `xyaxes`, `zaxis`), `<inertial>` (`diaginertia` and `fullinertia`), `<geom>` primitives (`box`, `sphere`, `capsule`, `cylinder`, `ellipsoid`, `plane`, inline `mesh`, and `fromto`), `<joint>`/`<freejoint>`, linear `<equality><joint>` couplings, and `<actuator>` drives with `<keyframe>` initial controls.

**Need.** Multi-file `<include>` and external `<mesh file="..."/>` resolution, `inertiafromgeom` mass derivation when `<inertial>` is omitted, `<equality><weld>`/`<connect>` loop closure, `<tendon>`/`<sensor>`/`<contact><pair>` lowering, and verification against compiled MuJoCo models.
