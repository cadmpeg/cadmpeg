<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# MJCF open items

### MJCF-01. External files, closed loops, and MuJoCo-compiled checks

**Question.** Which remaining MJCF features require multi-file or simulator-level lowering?

**Known.** Single-file decoding lowers `<compiler>` (including `inertiafromgeom` and `inertiagrouprange`), `<option>`, nested `<default>` classes with `childclass` propagation, `<asset>` materials (including `emission`) and inline meshes, `<worldbody>` body trees (with `pos`, `quat`, `euler`, `axisangle`, `xyaxes`, `zaxis`), `<inertial>` (`diaginertia` and `fullinertia`), analytic `inertiafromgeom` derivation (primitives, `fromto`, and closed inline meshes), `<camera>` saved views, `<site>` datum frames, `<geom>` primitives (`box`, `sphere`, `capsule`, `cylinder`, `ellipsoid`, `plane`, inline `mesh`, and `fromto`), `<joint>`/`<freejoint>`, linear `<equality><joint>` couplings, `<equality><weld>` and `<equality><connect>` closed-loop constraints, `<tendon><fixed>`, `<contact><exclude>`/`<pair>`, `<sensor>` metadata, and `<actuator>` drives with `<keyframe>` initial controls.

**Need.** Multi-file `<include>` and external `<mesh file="..."/>` resolution, spatial `<tendon><spatial>` routing, `<equality><distance>`/`<flex>`/`<tendon>` constraints, heightfield/SDF geom lowering, and verification against compiled MuJoCo models.
