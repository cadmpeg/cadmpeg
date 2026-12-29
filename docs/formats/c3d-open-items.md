<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# C3D Labs Geometric Kernel open items

### CD-01. Native C3D Toolkit binary stream preamble and version table across kernel releases

**Question.** What exact leading byte magic, version/compatibility word layout, endianness/io-mode flags, and stream-level compression markers do real `.c3d` files emitted by C3D Viewer and KOMPAS-3D write across C3D Toolkit release generations?

**Known.** Public C3D Labs documentation describes `.c3d` as the native binary serialization format for `MbModel` objects in the C3D Toolkit, with backwards-compatible version tracking inside the stream, but does not publish a byte-level preamble specification.

**Need.** Author minimal single-primitive `.c3d` models (for example, an empty model, a unit cube, and a translated cube) in a legally licensed C3D-based application across at least two saved format versions, then diff the leading bytes to verify the exact real-world header signature, version word encoding, and endianness/compression flags.

### CD-02. Internal section directory, object table, and class-type tag encoding

**Question.** How are `MbModel` item lists, shared-pointer object references, numeric class-type IDs (for `MbSolid`, `MbFaceShell`, `MbAssembly`, `MbInstance`, `MbMesh`, `MbWireFrame`), and per-object byte boundaries framed inside native `.c3d` binary streams?

**Known.** Public C3D Modeler architecture documentation states that `MbModel` holds a tree of `MbItem` subclasses (`MbSolid`, `MbAssembly`, `MbInstance`, `MbWireFrame`, `MbPointFrame`, `MbMesh`) with shared geometry references and optional polygonal representations.

**Need.** Diff minimal authored `.c3d` files containing one `MbSolid`, two instanced solids inside an `MbAssembly`, and one `MbWireFrame` to map object-record framing, class-tag integers, and cross-reference indices.

### CD-03. B-rep topology (`MbSolid`/`MbFace`/`MbSurface`) and curve/surface parameterization

**Question.** How are `MbFaceShell`, `MbFace`, `MbLoop`, `MbCurveEdge`, `MbOrientedEdge`, `MbVertex`, analytic surfaces (`MbPlane`, `MbCylinderSurface`, `MbConeSurface`, `MbSphereSurface`, `MbTorusSurface`), NURBS surfaces (`MbSplineSurface`), and 2D/3D curves (`MbCurve`, `MbCurve3D`, `MbNurbs`, `MbNurbs3D`) laid out in bytes, including face/edge orientation bits and knot/weight vectors?

**Known.** C3D Modeler represents solid bodies as exact boundary representations with explicit surface geometry, trimming loops of pcurves/edges, and double-precision floating-point coordinates (defaulting to millimeters in KOMPAS-3D).

**Need.** Author controlled unit-cube, cylinder, sphere, and degree-3 NURBS-surface `.c3d` parts with known dimensions and orientations, then verify decoded B-rep topology and evaluated surface points against the authored geometry.

### CD-04. Assembly placements (`MbPlacement3D`), visual attributes (`MbColor`/`MbVisual`), and MB-PMI annotations

**Question.** How are 3D affine placement frames (`MbPlacement3D`), hierarchical `MbInstance` transforms, visual/material attributes (`MbColor`, `MbVisual`, `MbAttribute`), layer assignments, and MB-PMI semantic annotations serialized and attached to `MbItem` and `MbFace` records?

**Known.** Public C3D Labs product notes state that `.c3d` files preserve assembly hierarchies (`MbAssembly` + `MbInstance`), per-item/per-face visual attributes, and KOMPAS-3D PMI annotations (`MB-PMI`) viewable in C3D Viewer.

**Need.** Author a two-part translated and rotated `.c3d` assembly with one colored face, one named part attribute, and one dimension/tolerance PMI annotation, then diff the resulting `.c3d` streams to map transform matrices, attribute tags, and topology bindings.
