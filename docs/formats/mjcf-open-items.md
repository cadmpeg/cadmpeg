<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# MJCF open items

### MJCF-01. Reading bodies, joints, and geometry

**Question.** Which CADIR records state an MJCF model?

**Known.** The XML reference of MuJoCo defines each element and its defaults. Bodies with joints map to occurrences with motion joints, `inertial` to mass properties, `geom` to colliders and tessellations, `equality/joint` to a linear coupling, and `actuator` to drives. The compiler derives values that the text leaves out: the masses of geometry, the frames of `fromto`, and the classes of `default`.

**Need.** A decoder that resolves `default`, `include`, `compiler`, and mesh files, checked against the compiled model of MuJoCo.
