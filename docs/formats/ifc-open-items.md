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
`ifc.description`, `ifc.object_type`, and `ifc.tag`, plus `ifc.voided_by`,
`ifc.voids_element`, `ifc.filled_by`, and `ifc.fills_opening` metadata from
`IFCRELVOIDSELEMENT` / `IFCRELFILLSELEMENT`, composing relative
`IFCLOCALPLACEMENT` chains with cycle detection (`ifc/placement.cycle` and
`ifc/hierarchy.cycle`), and normalizing units from `IFCUNITASSIGNMENT` (with
`ifc/units.unrecognized` fallback to metres and radians).

**Need.** Decide how non-planar/non-convex `IFCRELVOIDSELEMENT` openings,
`IFCRELFILLSELEMENT` geometry coupling, linear referencing / alignment
placement (`IFCLINEARPLACEMENT`), and multi-project exchanges should project
beyond the current tree and planar opening subtraction.

### IF-5399A. Solid, swept, boolean, and tessellated geometry decoding

**Question.** Which remaining geometry representation items should decode
directly to neutral CADIR B-rep solids or triangle meshes?

**Known.** `IFCTRIANGULATEDFACESET`, `IFCPOLYGONALFACESET` (including
`IFCINDEXEDPOLYGONALFACEWITHVOIDS` and `PnIndex`), `IFCFACETEDBREP`,
`IFCFACETEDBREPWITHVOIDS` (outer and inward-facing inner void shells),
`IFCADVANCEDBREP` and `IFCADVANCEDBREPWITHVOIDS` (exact CADIR B-rep `Body`
topology over `IFCPLANE`, `IFCCYLINDRICALSURFACE`, `IFCCONICALSURFACE`,
`IFCSPHERICALSURFACE`, `IFCTOROIDALSURFACE`, `IFCBSPLINESURFACEWITHKNOTS`,
`IFCRATIONALBSPLINESURFACEWITHKNOTS` with `IFCEDGELOOP` and `IFCVERTEXLOOP`
bounds, `IFCLINE`/`IFCCIRCLE`/`IFCELLIPSE`/B-spline edge curves, explicit
`IFCPCURVE` carriers when present, and procedural 2D `Pcurve` generation with
periodic UV seam unwrapping and Gauss-Newton NURBS projection),
`IFCCSGSOLID` and `IFCCSGPRIMITIVE3D` (`IFCBLOCK`, `IFCRECTANGULARPYRAMID`,
`IFCRIGHTCIRCULARCYLINDER`, `IFCRIGHTCIRCULARCONE`, and `IFCSPHERE` lowered to
exact analytic `BodyKind::Solid` B-reps with `Position` transforms and unit
scaling),
`IFCSHELLBASEDSURFACEMODEL`, `IFCFACEBASEDSURFACEMODEL` (`IFCCLOSEDSHELL`,
`IFCOPENSHELL`, `IFCCONNECTEDFACESET`), `IFCEXTRUDEDAREASOLID` (emitting exact analytic `BodyKind::Solid` B-reps for
straight-edged planar polygonal profiles and perpendicular circular/hollow
profiles, with tessellation fallback for curved/filleted/oblique cases),
`IFCEXTRUDEDAREASOLIDTAPERED`, `IFCREVOLVEDAREASOLID`, and
`IFCREVOLVEDAREASOLIDTAPERED` (with `IFCRECTANGLEPROFILEDEF`,
`IFCRECTANGLEHOLLOWPROFILEDEF`, `IFCCIRCLEPROFILEDEF`,
`IFCCIRCLEHOLLOWPROFILEDEF`, `IFCELLIPSEPROFILEDEF`, `IFCISHAPEPROFILEDEF`,
`IFCLSHAPEPROFILEDEF`, `IFCTSHAPEPROFILEDEF`, `IFCUSHAPEPROFILEDEF`,
`IFCCSHAPEPROFILEDEF`, `IFCARBITRARYCLOSEDPROFILEDEF`, and
`IFCARBITRARYPROFILEDEFWITHVOIDS` over `IFCPOLYLINE`, `IFCINDEXEDPOLYCURVE`
line and `IFCARCINDEX` circular-arc segments, `IFCCOMPOSITECURVE`,
`IFCTRIMMEDCURVE`, `IFCCIRCLE`, and `IFCELLIPSE`), `IFCRELVOIDSELEMENT`
planar opening subtraction (`IFCOPENINGELEMENT`), `IFCGEOMETRICCURVESET` /
`IFCGEOMETRICSET` wireframes and point clouds, `IFCGRID` / `IFCGRIDAXIS`
labeled wire axes, `IFCANNOTATION` text literals (`PmiAnnotation` notes),
`IFCPRESENTATIONLAYERASSIGNMENT` / `IFCPRESENTATIONLAYERWITHSTYLE`, `IFCSWEPTDISKSOLID` (solid
and hollow circular cross sections with `StartParam`/`EndParam` trimming and
Bishop frames), `IFCFIXEDREFERENCESWEPTAREASOLID`,
`IFCSURFACECURVESWEPTAREASOLID` (analytic and B-spline reference surfaces),
`IFCBOOLEANRESULT` and `IFCBOOLEANCLIPPINGRESULT` (`DIFFERENCE` and
`INTERSECTION` against planar `IFCHALFSPACESOLID` and
`IFCPOLYGONALBOUNDEDHALFSPACE` operands, exact `DIFFERENCE`/`INTERSECTION`/
`UNION` over convex planar solids, and disjoint `UNION`), and `IFCMAPPEDITEM`
(reusing shared `IFCREPRESENTATIONMAP` definitions) now decode across
`IFC2X3`, `IFC4`, and `IFC4X3`. Unsupported items emit
`ifc/geometry.unsupported`.

**Need.** Add lowering for non-planar half-space base surfaces, general
non-convex curved boolean combinations, incompatible-topology tapered sweeps,
and exact analytic B-rep emission for oblique circular or filleted extrusions.

### IF-5399B. Property sets, quantities, materials, and surface styles

**Question.** How should remaining property, quantity, material, and
presentation-style entities attach to decoded CADIR products and bodies?

**Known.** `IFCPROPERTYSET` (`IFCPROPERTYSINGLEVALUE`,
`IFCPROPERTYENUMERATEDVALUE`, `IFCPROPERTYLISTVALUE`,
`IFCPROPERTYBOUNDEDVALUE`, `IFCPROPERTYTABLEVALUE`, and recursively flattened
`IFCCOMPLEXPROPERTY` with cycle/depth guards), `IFCELEMENTQUANTITY`
(`IFCQUANTITYLENGTH`, `IFCQUANTITYAREA`, `IFCQUANTITYVOLUME`,
`IFCQUANTITYWEIGHT`, `IFCQUANTITYTIME`, `IFCQUANTITYCOUNT`), per-property and
per-quantity `Unit` overrides, `IFCRELDEFINESBYPROPERTIES`,
`IFCRELDEFINESBYTYPE` (instance-over-type precedence),
`IFCRELASSOCIATESMATERIAL` (`IFCMATERIAL`, `IFCMATERIALLAYERSET`,
`IFCMATERIALLAYERSETUSAGE`, `IFCMATERIALCONSTITUENTSET`, `IFCMATERIALLIST`,
`IFCMATERIALPROFILE`, `IFCMATERIALPROFILESET`, `IFCMATERIALPROFILESETUSAGE`),
`IFCMATERIALPROPERTIES` (`MassDensity`/`Density`, `YoungModulus`,
`PoissonRatio`, `ShearModulus`, `ThermalConductivity`, and
`SpecificHeatCapacity`/`SpecificHeat` into deduplicated `PhysicalMaterial` and
`MassProperties` records with unit normalization), and `IFCSTYLEDITEM`
(`IFCPRESENTATIONSTYLEASSIGNMENT`, `IFCSURFACESTYLE`,
`IFCSURFACESTYLERENDERING`, `IFCSURFACESTYLESHADING`, `IFCCOLOURRGB`,
`Transparency`, including `IFCMATERIALDEFINITIONREPRESENTATION` material
styles with instance-over-type-over-material precedence) now decode to CADIR
`SourceAttribute`, `PhysicalMaterial`, `MassProperties`, `Appearance`, and
`AppearanceBinding` records.

**Need.** Decide how legacy IFC 2x3 specialized material property subtypes,
orthotropic elastic constants, and `IFCPROPERTYREFERENCEVALUE` should project
into CADIR.

### IF-5399C. `ifcXML` alternate encoding grammar

**Question.** Should `cadmpeg-codec-ifc` add an XML reader for standalone
`.ifcxml` files and `.ifcxml` members inside `.ifczip` packages?

**Known.** `ifcXML` documents use an `ifcXML` root element (or `uos` with an
IFC XML namespace) and are detected and refused as `ifc:ifcxml`.

**Need.** Decide whether `ifcXML` support is in scope and, if so, define a
bounded streaming XML parser sharing the Part 21 entity inventory and dialect
classification model.
