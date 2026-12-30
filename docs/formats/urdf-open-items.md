<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# URDF open items

### URDF-01. Reading links, joints, and geometry

**Question.** Which CADIR records state a URDF model?

**Known.** The XML specification defines each element and its defaults. Links with joints map to occurrences with motion joints, `inertial` to mass properties, `visual` and `collision` to tessellations and colliders, `mimic` to a linear coupling, and `dynamics` to a damping drive. The meshes are STL, COLLADA, or OBJ files, and a path that starts with `package://` names a ROS package.

**Need.** A decoder that finds the mesh files through the assets of the caller, checked against the poses that urdfdom gives.
