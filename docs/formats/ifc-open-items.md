<!-- SPDX-License-Identifier: CC-BY-4.0 -->

# Industry Foundation Classes open items

### IF-5399. Spatial hierarchy and product tree projection into CADIR

**Question.** How should `IFCRELAGGREGATES` and
`IFCRELCONTAINEDINSPATIALSTRUCTURE` graphs across `IFCPROJECT`, `IFCSITE`,
`IFCBUILDING`, `IFCBUILDINGSTOREY`, `IFCSPACE`, and IFC 4.3 facility entities
project into neutral CADIR product definitions and assembly occurrences?

**Known.** `IFCPROJECT`, `IFCSITE`, `IFCBUILDING`, `IFCBUILDINGSTOREY`,
`IFCSPACE`, facility entities, and building product elements now project into
deterministic CADIR `ProductDefinition` and `Occurrence` trees under
`UpAxis::Z`, preserving `ifc.class`, `ifc.global_id`, `ifc.name`,
`ifc.description`, `ifc.object_type`, and `ifc.tag`, composing relative
`IFCLOCALPLACEMENT` chains with cycle detection (`ifc/placement.cycle` and
`ifc/hierarchy.cycle`), and normalizing units from `IFCUNITASSIGNMENT` (with
`ifc/units.unrecognized` fallback to metres and radians).

**Need.** Decide whether `IFCRELVOIDSELEMENT` / `IFCRELFILLSELEMENT`
relationships, linear referencing / alignment placement
(`IFCLINEARPLACEMENT`), and multi-project exchanges need dedicated neutral
records or occurrence groupings beyond the current tree projection.

### IF-5399A. Solid, swept, boolean, and tessellated geometry decoding

**Question.** Which remaining geometry representation items should decode
directly to neutral CADIR B-rep solids or triangle meshes?

**Known.** `IFCTRIANGULATEDFACESET`, `IFCPOLYGONALFACESET` (including
`IFCINDEXEDPOLYGONALFACEWITHVOIDS` and `PnIndex`), `IFCFACETEDBREP` (and outer
shell of `IFCFACETEDBREPWITHVOIDS`), `IFCEXTRUDEDAREASOLID`
(`IFCRECTANGLEPROFILEDEF`, `IFCCIRCLEPROFILEDEF`, `IFCCIRCLEHOLLOWPROFILEDEF`,
`IFCARBITRARYCLOSEDPROFILEDEF` via `IFCPOLYLINE` and line-segmented
`IFCINDEXEDPOLYCURVE` tessellated to closed meshes), and `IFCMAPPEDITEM`
(reusing shared `IFCREPRESENTATIONMAP` definitions) now decode across `IFC2X3`,
`IFC4`, and `IFC4X3`. Unsupported items emit `ifc/geometry.unsupported`.

**Need.** Add lowering for `IFCBOOLEANCLIPPINGRESULT`, `IFCBOOLEANRESULT`,
`IFCHALFSPACESOLID`, `IFCADVANCEDBREP`, `IFCREVOLVEDAREASOLID`,
`IFCSWEPTDISKSOLID`, `IFCSURFACECURVESWEPTAREASOLID`, arc segments inside
`IFCINDEXEDPOLYCURVE`, inner voids on `IFCFACETEDBREPWITHVOIDS` and
`IFCARBITRARYPROFILEDEFWITHVOIDS`, and optional exact analytic B-rep emission
for planar/cylindrical extrusions.

### IF-5399B. Property sets, quantities, materials, and surface styles

**Question.** How should remaining property, quantity, material, and
presentation-style entities attach to decoded CADIR products and bodies?

**Known.** `IFCPROPERTYSET` (`IFCPROPERTYSINGLEVALUE`), `IFCELEMENTQUANTITY`
(`IFCQUANTITYLENGTH`, `IFCQUANTITYAREA`, `IFCQUANTITYVOLUME`,
`IFCQUANTITYWEIGHT`, `IFCQUANTITYCOUNT`), `IFCRELDEFINESBYPROPERTIES`,
`IFCRELDEFINESBYTYPE` (instance-over-type precedence),
`IFCRELASSOCIATESMATERIAL` (`IFCMATERIAL`, `IFCMATERIALLAYERSET`,
`IFCMATERIALLAYERSETUSAGE`, `IFCMATERIALCONSTITUENTSET`, `IFCMATERIALLIST`),
and `IFCSTYLEDITEM` (`IFCPRESENTATIONSTYLEASSIGNMENT`, `IFCSURFACESTYLE`,
`IFCSURFACESTYLERENDERING`, `IFCSURFACESTYLESHADING`, `IFCCOLOURRGB`,
`Transparency`, including `IFCMATERIALDEFINITIONREPRESENTATION` material
styles with instance-over-type-over-material precedence) now decode to CADIR
`SourceAttribute`, `Appearance`, and `AppearanceBinding` records.

**Need.** Handle `IFCPROPERTYENUMERATEDVALUE`, `IFCPROPERTYLISTVALUE`,
`IFCPROPERTYBOUNDEDVALUE`, `IFCPROPERTYTABLEVALUE`, `IFCCOMPLEXPROPERTY`,
`IFCQUANTITYTIME`, `IFCPROPERTYSINGLEVALUE` unit overrides beyond the exchange
default, `IFCMATERIALPROFILE` / `IFCMATERIALPROFILESET`, and physical material
properties (for example density into `PhysicalMaterial`).

### IF-5399C. `ifcXML` alternate encoding grammar

**Question.** Should `cadmpeg-codec-ifc` add an XML reader for standalone
`.ifcxml` files and `.ifcxml` members inside `.ifczip` packages?

**Known.** `ifcXML` documents use an `ifcXML` root element (or `uos` with an
IFC XML namespace) and are detected and refused as `ifc:ifcxml`.

**Need.** Decide whether `ifcXML` support is in scope and, if so, define a
bounded streaming XML parser sharing the Part 21 entity inventory and dialect
classification model.
