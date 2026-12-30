<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# Industry Foundation Classes open items

### IF-5399. Spatial hierarchy and product tree projection into CADIR

**Question.** How should `IFCRELAGGREGATES` and
`IFCRELCONTAINEDINSPATIALSTRUCTURE` graphs across `IFCPROJECT`, `IFCSITE`,
`IFCBUILDING`, `IFCBUILDINGSTOREY`, `IFCSPACE`, and IFC 4.3 facility entities
project into neutral CADIR product definitions and assembly occurrences?

**Known.** `IFCPROJECT`, `IFCSITE`, `IFCBUILDING`, `IFCBUILDINGSTOREY`,
`IFCSPACE`, and facility entities carry `GlobalId`, `Name`, `Description`, and
`ObjectPlacement` references linked through `IFCRELAGGREGATES` and
`IFCRELCONTAINEDINSPATIALSTRUCTURE`.

**Need.** Define deterministic CADIR mapping rules for IFC spatial containment,
relative `IFCLOCALPLACEMENT` chains, and `GlobalId` preservation across `IFC2X3`,
`IFC4`, and `IFC4X3`.

### IF-5399A. Solid, swept, boolean, and tessellated geometry decoding

**Question.** Which geometry representation items (`IFCEXTRUDEDAREASOLID`,
`IFCREVOLVEDAREASOLID`, `IFCSWEPTDISKSOLID`, `IFCADVANCEDBREP`,
`IFCFACETEDBREP`, `IFCTRIANGULATEDFACESET`, `IFCPOLYGONALFACESET`,
`IFCBOOLEANCLIPPINGRESULT`, `IFCMAPPEDITEM`) should decode directly to neutral
CADIR B-rep solids and triangle meshes?

**Known.** `IFCPRODUCTDEFINITIONSHAPE` binds `IFCSHAPEREPRESENTATION` items to
products, sharing `IFCAXIS2PLACEMENT3D` frames and length/angle units from
`IFCUNITASSIGNMENT`.

**Need.** Specify unit normalization, profile-to-sketch/extrusion lowering,
boolean clipping boundaries, and indexed face-set triangulation order with
synthetic regression fixtures covering `IFC2X3`, `IFC4`, and `IFC4X3`.

### IF-5399B. Property sets, quantities, materials, and surface styles

**Question.** How should `IFCPROPERTYSET`, `IFCELEMENTQUANTITY`,
`IFCRELDEFINESBYPROPERTIES`, `IFCRELDEFINESBYTYPE`,
`IFCRELASSOCIATESMATERIAL`, and `IFCSTYLEDITEM` attach to decoded CADIR
products and bodies?

**Known.** Properties and quantities bind through relationship entities and
carry typed values (`IFCLABEL`, `IFCLENGTHMEASURE`, `IFCREAL`, etc.); surface
colors and materials bind via `IFCSTYLEDITEM` and material layer or
constituent sets.

**Need.** Establish neutral attribute naming, unit conversion rules for
property measures, and appearance precedence between type-level and
instance-level material styles.

### IF-5399C. `ifcXML` alternate encoding grammar

**Question.** Should `cadmpeg-codec-ifc` add an XML reader for standalone
`.ifcxml` files and `.ifcxml` members inside `.ifczip` packages?

**Known.** `ifcXML` documents use an `ifcXML` root element (or `uos` with an
IFC XML namespace) and are detected and refused as `ifc:ifcxml`.

**Need.** Decide whether `ifcXML` support is in scope and, if so, define a
bounded streaming XML parser sharing the Part 21 entity inventory and dialect
classification model.
