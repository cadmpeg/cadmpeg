<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# 3DXML open items

### DX-01. `RelativeMatrix` length units

**Question.** Can a document declare a length unit other than millimetres for `<RelativeMatrix>` and for representation coordinates?

**Known.** `<RelativeMatrix>` stores three column basis vectors followed by translation in millimetres ([`3dxml.md` §3.2](3dxml.md#32-productstructure)). No unit declaration element has been established.

**Need.** An export of the same assembly from a millimetre session and from an inch session, compared for matrices and vertex positions.

### DX-02. Texture rotation, flips and wrapping

**Question.** In which unit and about which point does `Rotation` turn a texture, what do `FlipU`, `FlipV`, and each value of `WrappingModeU` and `WrappingModeV` do, and how do `V_Matrix_1` through `V_Matrix_12` of `<CATMatConnection>` transform a mapping?

**Known.** `Rotation` is a double, wrapping modes are integers, flips are booleans, and the twelve connection values follow `<RelativeMatrix>` order ([`3dxml.md` §4.2](3dxml.md#42-rendering-feature-file-formattechrep)). Nonzero rotations, active flips, nonzero wrapping modes, and non-identity connection matrices are reported as `3dxml:material.decode-pending`.

**Need.** A textured face saved with one known rotation, flip, wrapping mode, and connection transform at a time.

### DX-03. Triangle lists against stored normals

**Question.** Does a `triangles` list state the front side by its winding where stored normals of the same face point the opposite way?

**Known.** Triangle strip winding agrees with stored normals. Some triangle lists wind outward on a closed body while storing inward normals on selected faces. Both winding and normals are kept verbatim.

**Need.** A shaded render by the writing application of such a face.

### DX-04. Blend type, mapping side and unrecorded line types

**Question.** Which `blendType` values besides `REPLACE`, `mappingSide` values besides `FRONT_AND_BACK`, and `lineType` values besides `SOLID` occur, and how should each render?

**Known.** Other values than these three are reported as `3dxml:representation.content-unread` ([`3dxml.md` §4.1](3dxml.md#41-xml-tessellated-representation)).

**Need.** Representations that use alternative blend, side, and line-type tokens.

### DX-05. Standalone authored CATIA members

**Question.** Which records of `<ProductStructure>` place the geometry of a standalone `.CATPart` or `.CATShape` archive member named by a `<ReferenceRep>`, and does its framing match a standalone file?

**Known.** Exports with authoring data can store parts in a `.PLMBriefcase` container instead ([`3dxml.md` §6](3dxml.md#6-the-briefcase-of-an-export-with-authoring-data)). Standalone CATIA members remain reported as `3dxml:authored.brep-opaque`.

**Need.** A package that holds standalone CATIA members referenced directly by `<ReferenceRep>`.

### DX-06. Product structure sections and instance attributes

**Question.** Which elements can `<ProductStructure>` and the document root hold besides the records in [`3dxml.md` §3](3dxml.md#3-model_3dxml-documents), and what do attributes on `<Instance3D>` and `<InstanceRep>` records mean for an occurrence?

**Known.** Unread `<ProductStructure>` elements (including `VPMReference`, `VPMInstance`, and `CAT3DRepReference`) emit `3dxml:assembly.element-unread`, unread root sections emit `3dxml:document.section-not-transferred`, and instance attributes emit `3dxml:attributes.not-transferred`.

**Need.** An assembly with connections, ports, and user attributes on instances.

### DX-07. Frame of the viewpoint under a turned root

**Question.** Where `<DefaultView>` turns the root reference, which `<Viewpoint>` vectors are stated in the turned scene?

**Known.** `<Position> + targetDistance * <Sight>` lies in root coordinates. Standard views are level about the model's up axis when `<Sight>`, `<Right>`, and `<Up>` are turned back by the root rotation ([`3dxml.md` §5.1](3dxml.md#51-viewpoint)), while `3dxml:view.frame-assumed` records the assumption.

**Need.** A file with a turned root that holds both a saved viewpoint and a preview image of the same view.

### DX-08. Other content of the default view

**Question.** Which other elements can `<DefaultViewProperty>` and `<GraphicProperties>` hold (such as line attributes, materials, or shown representations), and what are their forms?

**Known.** `<SurfaceAttributes>` (colour and `<MaterialApplication>`) and `<GeneralAttributes>` (`visible` and `selectable`) are read ([`3dxml.md` §5.4](3dxml.md#54-graphic-properties)). Other elements are reported by name as `3dxml:view.property-not-transferred`.

**Need.** Files that set a line style, a material, and a shown representation on an instance.

### DX-09. Packed handle width in large point tables

**Question.** How are handles of a `V5_CFV3` surface representation packed when its point table has more than eight points?

**Known.** [`cgr.md` §2.5](cgr.md#25-v5_cfv3-directory-and-packed-indices) defines the bit-stream form for `V5_CFV3` surface representations. Stream synchronization for non-surface representation kinds remains open.

**Need.** A `UVR` representation of a part with a curved face together with the same part in `TESSELLATED` or `CGR` form.

### DX-10. Per-point values of a point table

**Question.** What do the `k` values per point mean in a point table with the `01 00 01 k` header?

**Known.** The values are `f32` and precede the coordinates. They are reported and not transferred.

**Need.** A representation of a textured part together with the texture coordinates from another form of the same part.

### DX-11. Representation kinds other than surface and wire

**Question.** What do other `FF FF 02 00 xx` representation kinds and `0x73` and `0xA1` spans store?

**Known.** Their span bounds are known ([`cgr.md` §2.3](cgr.md#23-scene-trees)). They are reported and yield no geometry.

**Need.** A representation of a part containing a single point, plane, and axis system with no solid.

### DX-12. Faces of the exact part

**Question.** Does a binary surface representation state which face of the exact part each trim packet displays?

**Known.** Faces are currently identified by packet order only.

**Need.** A binary representation and the matching `.CATPart` for one part whose faces have distinct colours.

### DX-13. Briefcase documents other than parts

**Question.** What do briefcase documents of types `CATData`, `CATDrawing`, `CATSimulation`, and `UDL` add to the model, and does the `cgr` document of a shape differ from its visualization representation?

**Known.** [`3dxml.md` §6.2](3dxml.md#62-tables) lists these document types. They are counted in `3dxml:briefcase.stream-not-read` and not read.

**Need.** A mapping of their records to neutral model entities.

### DX-14. Briefcase streams with several extents

**Question.** How does a `V5_CFV4` directory record list more than one extent?

**Known.** Offset `82` holds the extent count ([`3dxml.md` §6.1](3dxml.md#61-container)). Single-extent streams are read; others are counted as unplaced.

**Need.** A briefcase containing a fragmented stream.

### DX-15. Parts of simulation shapes

**Question.** Which occurrence or definition owns a `CATPart` in a briefcase whose component is referenced by no `<ReferenceRep>` of the product document?

**Known.** Such parts are reported as `3dxml:authored.brep-opaque` and not decoded.

**Need.** The relation records linking simulation-shape components to the product structure.

### DX-16. Non-geometry binary `.3DRep` streams

**Question.** What format governs `.3DRep` members that begin with neither XML nor `V5_CFV2\0` / `V5_CFV3\0`?

**Known.** Such members are counted as opaque representation streams and reported as `3dxml:authored.tessellation-opaque`.

**Need.** Specification of non-geometry replay streams stored as `.3DRep` members.

### DX-17. Precedence between `<CATMatConnection>` and `<DefaultViewProperty>`

**Question.** Where a `<CATMatConnection>` and a `<DefaultViewProperty>` state conflicting colours or materials on the same occurrence path, which record takes precedence?

**Known.** The decoder applies `<CATMatConnection>` above `<DefaultViewProperty>` ([`3dxml.md` §4.3](3dxml.md#43-appearance-precedence)). Precedence of a `<CATMatConnection>` over a differing `<DefaultViewProperty>` colour on the same occurrence path is not yet verified on conflicting files.

**Need.** An export that assigns both a `<CATMatConnection>` material and a differing `<DefaultViewProperty>` colour to the same occurrence path, with a reference render.
