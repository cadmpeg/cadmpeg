# Alibre Design part and assembly: Open Items

This document lists the parts of the Alibre Design `.AD_PRT` and `.AD_ASM` formats that we do not know. The specification `alibre.md` gives the parts that we know.

Each item has these parts:

- **Question** — what we must find.
- **Known** — what the specification gives now.
- **Need** — why we must find the answer.
- **Conflict** — a disagreement between two documents, or between a document and the decoder. An item with this part needs a decision.
- **Note** — a defect in the item or in the specification.

When an item is resolved, delete it in the same change that writes the answer into the specification. Do not keep a Resolved part.

Each item has an identifier. Use the identifier in commit messages and in code comments.

This document uses ASD-STE100 Simplified Technical English.

## 1. Geometry

### ALB-01. Skinning surface construction

**Question.** What do the leading integer, flags, four doubles, and vector after the curve bounds of `skinsur` state, and how do they select section matching and end conditions?

**Known.** The two-section form starts with an integer, three flags, and the integer 2. Each section stores four doubles of `-1`, its section parameter (0 or 1), a `straight` descriptor (position, vector, scalar) or an `ellipse` descriptor (position, two vectors, scalar), two optional curve bounds, a vector, `null_surface`, a double 0, `null_law`, and `null_pcurve`. An integer 0 and an enum 0 precede the solved `nubs` block; its fit tolerance and six zero array counts close the subtype. The cache-fit tolerance is separate from the header `resabs`. The decoder carries the fitted block as the face carrier. It states a ruled surface when the fitted block is linear in `v` (`alibre.md` §2.5), and keeps the construction untyped (`alibre/geometry.procedural-surface-untyped`) in each other case. The three booleans are false, true, and false, the four doubles are -1, the vector is zero, and the law name is `null_law` in every loft that reads. The solved surface of each side face of `loft` is straight between the sections, so these values occur with no end condition and with the section matching of `alibre.md` §4.6. The coedge pcurves decode from `exppc` blocks or from the selected support slot of a summary `parcur` construction.

**Need.** A loft between two sections with a known profile, saved with each guide and tangency control changed in turn, with the leading integer, section flags, four doubles, vector, and law name compared against the controls.

### ALB-23. Spring curve members after the parameter curves

**Question.** What do the members of a `blndsprngcur` record after its two parameter curves state?

**Known.** In `varfillet_revolve.AD_PRT` the second parameter curve is `nullbs`. Two doubles of -1, two false booleans, three integers 0, a double -1, an enum 2, a false boolean, and a true or false boolean follow it. This sequence is not the cache-first tail of `asm.md` §6.3. The decoder reads the two supports and the two parameter curves for the coedge that selects one, and keeps the curve construction untyped.

**Need.** Save variable fillets that differ in one end condition, and a constant fillet that ends on a spring curve. Compare the members after the parameter curves.

## 2. Feature history

### ALB-02. Feature families without a decoded record

**Question.** Which entities and attributes store a pattern, mirror, shell, thread, draft, and rib, and which attributes of a sweep state its condition, its orientation, and its other settings?

**Known.** `alibre.md` §4 lists the operation entities of the extrusion, revolution, fillet, chamfer, hole, loft, sweep, offset plane, and sketch. A sweep of a circle along a path of two lines and an arc (P10a, P10b) stores an empty dimension list at attribute 0, the integer 0 at attribute 1, the profile sketch at attribute 2, the path sketches at attribute 3, nulls at attributes 4 to 6, the logical `.F.` at attribute 7, the integer 2 at attribute 8, a `SWEEPENTIREPATHCONDITION` record with no attribute at attribute 9, and the logical `.F.` at attribute 10 of `SWEEPSKETCHOPERATION`; the decoder does not map attributes 1 and 4 to 10 and reports `alibre/history.sweep-settings-unmapped`. The stored faces show which settings these values occur with (`alibre.md` §4.6), and one set of values does not settle what an attribute means:

| Attribute | Value in P10a and P10b | What the faces show |
|---|---|---|
| 1 | 0 | No setting is tied to this value. |
| 4, 5, 6 | null | The section does not change its size. A guide, a taper, or a twist can be one of these references. |
| 7 | `.F.` | No setting is tied to this value. |
| 8 | 2 | The section keeps its angle to the path. The integer 2 also stands at attribute 7 of the extrusion and attribute 6 of the revolution, so it need not state the orientation. |
| 9 | `SWEEPENTIREPATHCONDITION` | The faces use the whole path, which agrees with the name of the record. |
| 10 | `.F.` | No setting is tied to this value. |

The faces do not show a twist, because the circle is centred on the path, or the corner type, because the path is smooth.

A state with another operation entity is a `DESIGNSTATE` whose operation attribute references that entity. A sweep profile and each planar path sketch use the same whole-sketch selection as an extrusion profile. A `DESIGNSKETCHXYZ` path made only of `LINEXYZ` primitives selects spatial line entities in primitive order. A path with an arc or spline reports `alibre/history.sweep-sketch-unresolved` with its role and record class. The decoder keeps the state as a native feature named after the entity and reports `alibre/history.operation-unmapped`.

**Need.** Parts with one feature of each family, saved in turn, with the new entity families compared against the state list. A sweep saved with each setting changed in turn (a partial path condition, a twist, a guide curve, a fixed section orientation, a taper, a corner type on a path with a sharp corner, a closed path, a path of several sketches, and a square profile, which shows a twist), with the attributes compared against the settings.

### ALB-14. Chamfer side and controls

**Question.** What do the chamfer side and control fields select?

**Known.** `CHAMFERDDOPERATION` stores the first distance at attribute 2, an optional second distance at 3, and an optional angle at 4. Attributes 5 and 6 are logicals and attribute 7 is an integer. The decoder retains all operation attributes as native options and reports `alibre/history.chamfer-settings-unmapped`.

**Need.** Save a two-distance chamfer with its reference side reversed, then change each propagation control separately. Compare attributes 5 to 7 and the selected faces.

### ALB-06. Logicals and integers of the operation entities

**Question.** What do the logical and integer attributes of the operation and end-condition entities state?

**Known.** `BLINDANGLEENDCONDITION` attribute 0 and `THROUGHALLENDCONDITION` attribute 2 are logicals. For an extrusion, the decoder reads the latter as the direction flag and reports `alibre/history.direction-flag-assumed`. `EXTRUDESKETCHOPERATION` attribute 1 selects addition (0) or removal (1); in the proven solid form (`alibre.md` §4.2), attributes 4, 5, 6, and 8 are null, attribute 7 is the integer 2, and attribute 9 is `.F.`. `REVOLVESKETCHOPERATION` attribute 1 is 0 in each revolution read, and each of these revolutions makes the first solid. Thus the meaning of attribute 1 for a later or subtractive revolution is not proven, and the decoder keeps that boolean unset; in the proven solid form, attributes 4 and 5 are null, attribute 6 is the integer 2, and attribute 9 is `.F.`. `HOLEOPERATION` stores the integer 1 at attribute 1 and two logicals after the shape. `SIMPLEHOLE` stores the integer list `(0)` at attribute 0 and integers and logicals after the end condition. `FILLETOPERATION` stores two logicals at attributes 5 and 6, false in every fillet read, constant and variable. `BLOCKPRIMITIVE` attribute 3 is an ordinal (`alibre.md` §4.3), and the record ends with a logical. `DESIGNSKETCH` stores integers at attributes 4 to 6, an integer list such as `(0,4)` at attribute 7, a list of text numbers at attribute 8, and a null at attribute 9. `DESIGNSTATE` holds nine attributes, for example `DESIGNSTATE('Origin',0,#207,.T.,$,#192,#219,$,$)`. The decoder reads the name (0), the index (1), which it checks against the position of the state and reports as `alibre/history.state-index-mismatch` where they disagree, and the operation (2). Attribute 3 is a logical that is true in every committed state, 4 and 7 are null, 5 references a `PRODUCTVERSION` record, 6 references the `DESIGNPARTSTATECONTEXT`, and 8 references a `PRODUCTVERSION` record in the states of sketches and modeling features and is null in the others. The meaning of the logical at 3 and of the references at 4 to 8 is unknown, and the decoder reads none of them.

**Need.** One save of each operation with a single control changed (a revolution that joins a solid, a revolution that cuts a solid, symmetric extrusion, extrusion to a face, hole direction, construction geometry in a sketch, each of the two fillet logicals), with the changed attribute compared.

### ALB-07. Edge and face selection

**Question.** Which edges of a fillet and which face of a sketch does a `TOPOLOGYSIGNATURE` select, in a part with more than one choice?

**Known.** `alibre.md` §4.7 gives the resolution: the text `#<n>` is a signature record of `AUTOGRAPH_DATA`, whose target is a face record or an edge between two face records, and a face of `SAB_DATA` names its face record by its `Autograph-Alibre-attrib`. It resolves a fillet of one edge, of several edges in one operation, and several fillets in turn; a sketch on a cap of an extrusion, normal or reversed, and on a lateral face; and a sketch on a face that a later feature trims. A face that a later feature splits carries the record it was split from and a piece record; selections anchored at `Anchor::Input` strictly before the earliest split resolve to the unsplit `Generated` face name when every surviving piece agrees, while selections at or after the split do not resolve. `FF` names the cap on the plane of the sketch and `BF` the cap at the far end of an extrusion, whichever way it runs. A partial revolution stores `FF` on its angle-zero cap and `BF` on its end-angle cap. A loft stores `FF` on the first section cap and `BF` on the last section cap. The one number of an `LF` record of an extrusion or a revolution is the `BLOCKPRIMITIVE` ordinal of the swept curve: the planes of the extrusions lie on the lines and the cylinders on the circles of those ordinals, and the plane, cylinder, and cone of `cone.AD_PRT` and the faces of `varfillet_revolve.AD_PRT` lie on their profile lines. In every committed sketch the ordinal equals the position of the record in the `BLOCKPRIMITIVE` list.

**Need.** Extrude a profile of two lines and one arc with unequal lengths, and fillet the edge between the arc wall and a line wall: the face records state whether an arc wall takes the ordinal of its arc. Draw four lines, delete the second, draw it again, and extrude: the ordinals then differ from the list positions, and the face records state which of the two they follow. Save a loft with unequal section profiles, change a section segment, and compare the lateral face records with the section segments. Save a hole whose direction selects a face and an extrusion whose end selects a face, and compare their signatures. Save a feature that merges two faces and compare the records before and after the merge. For a split face, save a part with a sketch on one piece and a second sketch on the other piece, each made after the split. Save a fillet of an edge of a face that a later cut splits, before and after the cut, and compare the signature records.

### ALB-16. Variable fillet chain origin and radius law

**Question.** Which stored relation binds attribute 3 of `FILLETOPERATION` to an endpoint of the selected edge? Which stored value, if any, selects the law of the radius between the two ends?

**Known.** A variable `FILLETOPERATION` has an empty list at attribute 0, one `OPERATIONTARGETPROXY` at attribute 1, null at attribute 2, one `DOUBLEPARAMETER` in each list at attributes 3 and 4, and false logicals at attributes 5 and 6. The proxy has null at attribute 0, a `TOPOLOGYSIGNATURE` at attribute 1, and the integers `0,0,3,0` at attributes 2 to 5. The signature selects an edge by its two adjacent faces. The radius at attribute 3 applies at the sketch-plane end in the form described in `alibre.md` §4.5. These attributes give no explicit vertex or station point. The decoder binds the start vertex for a single edge between two lateral faces of one extrusion when its unsplit `FF` cap resolves. For another edge the blend gives the start where it proves the law and has the two stored radii at its ends. Other forms retain `alibre/history.variable-fillet-direction-assumed`. In `varfillet_revolve.AD_PRT` attribute 3 applies at the face `#1`, at the height 10 mm of the edge, and not at a cap of the revolution, because the edge lies in the cap `#4` of the revolution over its whole length. The attributes of `FILLETOPERATION` have the same values, except for the two radii and the references, in every variable fillet read, and the blends of `P04d.AD_PRT`, `P04e.AD_PRT`, `varfillet_forward.AD_PRT`, `varfillet_reversed.AD_PRT`, and `varfillet_revolve.AD_PRT` are linear. The decoder thus states a law only where the blend proves it (`alibre.md`, "Variable fillet radius law"). No file read has a variable fillet on an arc, on a closed edge, or on more than one edge.

**Need.** Save a variable fillet on a revolution with reversed start and end radii, then repeat on a multiple-edge chain. Compare historical edge vertex order and coedge sense with the STEP geometry; the proxy integer tuple alone does not distinguish an endpoint. For the law, save a variable fillet whose radius is not linear between its ends, if the application offers one, and compare its `FILLETOPERATION` with that of a linear fillet on the same edge.

### ALB-08. Loft settings and sketch constraint kinds

**Question.** What do the loft attributes after the section list state, and which kinds of `CONSTRAINTPAIRUV` besides 2, 4, and 6 exist?

**Known.** `CONSTRAINTDISTANCEUV` holds two point references at attribute 0 and an aligned distance at attribute 2. The decoder maps it when the decoded point separation agrees. Unmapped constraint losses state the class, pair-kind code, and reader reason. `LOFTOPERATION` holds after the section list an empty list, the integer 2048, two lists of two reals `(1.,1.)` and `(0.1,0.1)` and `(0.,0.)`, a list of two logicals, the integer 4, and a logical. The stored faces of `loft.AD_PRT` show which settings these values occur with (`alibre.md` §4.6), and one file does not settle what an attribute means:

| Attribute | Value in `loft` | What the faces show |
|---|---|---|
| 0, 3 | empty lists | No setting is tied to these values. |
| 1 | 0 | No setting is tied to this value. |
| 4 | 2048 | No setting is tied to this value. It can hold the matching of the sections as flags. |
| 5 | `(1.,1.)` | No end condition shapes the faces, so a weight of 1 for each section has no effect here. |
| 6 | `(0.1,0.1)` | The same: no value of 0.1 shows in the faces. |
| 7 | `(0.,0.)` | Agrees with no end condition at each of the two sections, if the list holds an angle or a magnitude for each section. |
| 8 | `(.F.,.F.)` | Agrees with no end condition at each of the two sections, if the list holds a flag for each section. |
| 9 | 4 | The loft has four side faces, and the first section has four curves. The file does not show that the value counts either. |
| 10 | `.F.` | The loft is not closed. No other link is known. |

The rule that matches the sections is not known. The corner (10, 10) of the square goes to the start of the circle, and the other corners go to their nearest points. The decoder keeps the joints and states a native coupling mode.

Kind 6 also pairs the circle reference of an arc with its endpoint reference. Their `REFERENCEDEPENDENTUV` records name the same arc; the circle has index 1 and the endpoint has index 2 or 3. The kinds 2, 4, and 6 agree with the stored geometry (`alibre.md` §4.3). A `CONSTRAINTPAIRUV` of another kind, with another pair of operands, or that the geometry does not hold, is reported by `alibre/history.sketch-constraint-unmapped`.

**Need.** The loft of `loft.AD_PRT` saved again with one change in each file: a normal end condition at one section, that condition with another weight, another setting for the matching of the sections, a circle that starts at another angle, a square that starts at another corner, and a third section. The attributes, the poles of the side faces, and the joints are then compared. A loft with tangent end conditions, and sketches with one constraint of each kind (tangent, equal, perpendicular, dimension), with the records compared.

### ALB-15. Counterbore parameter order

**Question.** Which roles do the three counterbore parameters have?

**Known.** `COUNTERBOREDHOLE` attribute 1 holds three parameter references. Attribute 2 references the end condition. The decoder reads the list as bore diameter, recess diameter, and recess depth with `alibre/history.hole-shape-assumed`.

**Need.** Save a counterbore with each diameter and depth changed in turn. Compare the parameter references.

### ALB-13. Spatial sketch curves and constraints

**Question.** Which records store spatial sketch arcs and splines, and which kinds of spatial constraint exist?

**Known.** `DEFINESKETCHXYZOPERATION` attribute 1 references `DESIGNSKETCHXYZ`, whose attribute 1 references `SKETCHXYZ`. The sketch lists `FIGUREPRIMITIVEXYZ` records at attribute 1 and its `CONSTRAINTCONTEXTXYZ` at attribute 4. A primitive references geometry at attribute 2 and reference points at attribute 1. `LINEXYZ` holds a three-coordinate start point and a vector. `CONSTRAINTCONTEXTXYZ` lists `CONSTRAINTPAIRXYZ` records at attribute 0. The decoder retains lines and reference points; other geometry and each constraint carry a loss with the record class.

**Need.** A spatial sketch with one arc, one spline, and one constraint of each kind, saved after each addition; compare the new geometry and constraint records.

### ALB-03. Other streams

**Question.** What are the auxiliary configuration fields, hole-operation payload fields, nonempty property and thread records, and the remaining `PROP_DATA`, `VERSION`, and `AUTOGRAPH_DATA` fields?

**Known.** The empty forms of §1.2 of `alibre.md` are known with no content, and the decoder does not list them. §1.3 of that file gives the decoded and verified layouts of `PROP_DATA`, `VERSION`, and `LIGHT_CONFIGURATION_DATA`, and states what settles each unverified variant. `DESIGN_PARAMETER_DATA` holds parameter names, scalar types, configuration data, and values. Its extent changes with the parameter list. `HOLE_OPERATIONS_DATA` has a 20-byte empty form and a 362-byte populated form; `alibre.md` §1.3 gives the layout of the populated form for one through-all hole. The stream repeats the sketch plane and the diameter of the hole. The roles of its constants are not known: the integers 1, 2, 0, 0, 1, 0, 2, and 0 and the bytes `01 01` of the head, the identity matrix, the two values −1, and the integers 1, 0, 2, and 2 of the tail. The second integer equals attribute 1 of the `DESIGNSTATE` of the hole in both files, but one value does not prove that role. `EXTERNAL_THREAD_OPERATIONS_DATA`, `CUSTOM_ITEM_PROP_DATA`, and `STANDARD_DESIGN_PROP_DATA` have 12-byte empty forms. `GLOBAL_PARAMETER_DATA_CACHE` has a 20-byte zero-filled form. `LIGHT_CONFIGURATION_DATA` has a 48-byte single-configuration form and an 86-byte two-configuration form; its names, indices, flag byte, and part colour pair match `STEP_DATA` configurations, while the trailing 16 bytes are zero and remain uninterpreted when non-zero. `PROP_DATA` mirrors `STEP_DATA` `PROFILE` and `HATCHPATTERN` records and carries document provenance metadata; unknown keys or non-matching entries remain uninterpreted. `AUTOGRAPH_DATA` holds face, fillet-face, piece, and signature records (§4.7); the second and fourth fields of a face record and the two fields after an edge record's class have the value zero and remain uninterpreted.

**Need.** Save a part with two configurations and distinct parameter values, then change only the active configuration. Compare the parameter and light-configuration streams against the configuration records in `STEP_DATA`. Add a second hole, then change its diameter, depth, and placement separately and compare the hole stream. Add one external thread and one custom property separately and compare their nonempty records. Change one standard design property and compare its stream.

### ALB-21. Design parameter stream with more than one set of values

**Question.** What do the two integers between the entries and the values of `DESIGN_PARAMETER_DATA` state, and how does the stream hold the parameters of a part with more than one configuration?

**Known.** `alibre.md` §4.4.2 gives the form with one set of values. The two integers are 1 and 0, also where the parameter count is 0, and each part has one configuration. The first integer agrees with a count of value sets. No stream shows a second set. A stream with other integers is listed by `alibre/source.streams-undecoded`.

**Need.** Save a part with two configurations that give one parameter two values. Then change only the active configuration and save again. Compare the two integers and the values with the configuration records of `STEP_DATA`.

## 3. Documents other than parts

### ALB-04. Sheet metal

**Question.** How do sheet-metal parts store their geometry and their flat pattern?

**Known.** `alibre.md` §2 and §4 describe a solid part. A sheet-metal part stores the same streams as a part, and its settings are parameters (`alibre.md` §4.4.1). The sheet-metal features that a flange or a bend adds are not read; a part with one flange would show their entities.

**Need.** A part with one flange, with its `SAB_DATA` records and its `STEP_DATA` entities compared against a plain extrusion.

### ALB-05. Entity base integers

**Question.** What do the extra integer of the entity base and the extra integer of the `body` record mean?

**Known.** The extra base integer takes the value `-1`, and the `body` integer the value `0`. Every record of the corpus parts stores these constants, and the entity id integer of every record is also `-1`. The decoder removes both before it reads the class fields, and it reports `alibre/source.record-extensions-unprojected` only for a record that stores another value.

**Need.** A save of a part with several bodies, with the `body` integers compared.

### ALB-09. Assembly constraints

**Question.** What do the logicals of a mate operation state, and what does a signature of an edge name?

**Known.** `alibre.md` §5.2.1 lists the entities of a constraint. The specimens `M01a` to `M05a` hold a coincident, a distance (7.5 and 20 mm), a concentric, and an angle (30 and 60 degrees) mate, and an Insert as two constraints. A bracketed signature is a face record of the `AUTOGRAPH_DATA` stream of the component, and the decoder resolves it to the face that the part names and states the joint: `Coincident` for a coincident or a distance mate of two planar faces (with the signed separation as the offset for a distance), `Concentric` for a concentric mate of two cylindrical faces or two datum axes, and `Angle` for an angle mate of two planar faces, each checked against the solved placements of the file. The decoder reports as `alibre/assembly.constraint-unresolved` an operand that no face of the component states, a face that is neither planar nor cylindrical, a signature in the form of an edge, a fillet face, or a piece of a split face, each by name, and a mate whose placements do not hold its value, and a field that differs from the value of its class as `alibre/assembly.constraint-field-unmapped`. Mapped joints retain the logicals at attributes 3 to 6 and 8 in order as the native boolean list `alibre:mate-logicals`; their control meanings remain unknown, because every specimen of a class states the same values. The integer after the second zero of a record is 3 in every specimen; the decoder compares it as stated.

**Need.** A coincident mate with the aligned sense and a mate with the second operand flipped, to compare the logicals at attributes 3 to 6 and 8; a mate with a lock, a limit, or a second distance, one at a time, to compare attributes 10 to 12; a distance mate with a negative distance; a mate on an edge, a cone, a sphere, or a face of a feature that is not an extrusion or a hole, to read the signature that names it; a part whose faces carry a record with an integer other than 3 after the second zero; an angle mate whose second operand is flipped, to state which of the angle and its supplement the mate holds; an angle mate whose normals turn about another axis than x, to state whether the vector at attribute 10 is the turning axis.

**Note.** Operand saves needed: Save an assembly with one mate on a member origin plane, then replace that operand with an offset datum plane. Repeat with an origin axis and a derived axis. Save each state with its component parts and a STEP export. Save separate mates on a split face, a sketch line, and an edge, before and after a parameter edit that changes the referenced feature. Include a suppressed component and a nested member. These saves must distinguish datum GUID lookup, member ownership, and persistent topology selection. A meaning without corpus evidence remains unmapped.

### ALB-10. Component references and document streams of an assembly

**Question.** What does the last integer of a component reference mean, and what does a reference state when the component file changes?

**Known.** `alibre.md` §5.3 gives the framing and the fields of `CONSTITUENTS`, of `VERSION`, and of a `REPOSITORYVERSIONREFERENCE`. The three agree in all 16 public assemblies. The integer after the document GUID is 1 for a part, 2 for an assembly, and 7 for the sheet-metal part `smp_box.AD_SMP`. The last integer is 1 everywhere, so no file shows whether it is a version. The decoder finds a component by its file name and its document GUID; it reports a file that is missing with the GUID, a file that is another document, and a file whose integers are not those of the reference. `VERSION`, `PROP_DATA`, and `LIGHT_CONFIGURATION_DATA` are decoded and verified when they hold their known forms (`alibre.md` §1.3); the meaning of `<n>` when other than 1 and of a non-nil repository GUID remains open.

**Need.** An assembly and a component that was saved again after the assembly, to show whether the document GUID or the last integer changes. An assembly that places a part from another drive, and one that places a sheet-metal part. A component that was renamed in Alibre and one that was renamed in the file system, each with the assembly that places it.

### ALB-11. Assembly configurations

**Question.** How do the configurations of an assembly differ in the state they give to each occurrence, and what does the configuration name of an inclusion select?

**Known.** `alibre.md` §5.2 gives the suppressed and hidden lists of the `DESIGNASSEMBLYCONFIGURATION`. A new assembly holds one configuration, `Config<1>`, and an inclusion names the component configuration `Config<1>`. The specimen `M05a` holds a second configuration, `Alt`, whose attributes differ from `Config<1>` only in attribute 1 (1 instead of 0); its lists are empty. The decoder states the state of the active configuration on the occurrences, states every other configuration as a design configuration that overrides the occurrences whose suppressed, visible, or flexible state (attribute 27) differs. The configurations and the active one of a component are in the component file (`alibre.md` §5.2.3). An occurrence that names a configuration of a subassembly that is not active states it. The decoder reports `alibre/assembly.configuration-unmapped` for a name that it cannot state, for a configuration attribute with a value that no public file has, and when the assembly holds configurations and none is active. Attribute 5 of a configuration is 1 in the assemblies without a constraint and 2 in those with one; its meaning is unknown.

**Need.** An assembly with a second configuration that suppresses and moves one occurrence, with the lists and the placement compared; a component with a second configuration that an inclusion selects.

### ALB-12. Suppressed nested components and placed components of a flexible subassembly

**Question.** How does an inclusion of a subassembly state a suppressed component below it, and a component of a flexible subassembly that the top assembly moves?

**Known.** Attribute 10 of the inclusion states a flexible subassembly, and attribute 27 of the configuration lists the flexible inclusions. A hidden nested member stores true at attribute 3 and is named by the hidden list of the configuration (`alibre.md` §5.2.2). The decoder states both, and places each component of a flexible subassembly where the file of the subassembly places it, as the STEP exports of `top_flex` and `top_two_subs` do. A mate on a component of a subassembly states a joint through both occurrences when the placements hold it; no public file has such a mate. When the file of a subassembly hides a component and the member of the top assembly states false, the decoder keeps the component hidden and reports the assumption. The API could not suppress a nested component, and it could not move a child of a flexible instance.

**Need.** A subassembly with one suppressed component, and a flexible subassembly with a moved component, with the members, the configuration lists, and the placement compared. A mate on a component of a rigid subassembly, and one on a component of a flexible subassembly that the mate moves. An assembly that places `asm_nested` and hides the cylinder of its `asm_two`. A subassembly that hides one of its own components, placed in an assembly that shows it.

### ALB-17. Thin extrusion, revolution, and sweep output

**Question.** Which attributes store the wall thickness and side of a thin extrusion, revolution, or sweep?

**Known.** `alibre.md` §4.2 lists the attribute shapes of the full-solid records. The decoder states a solid only for these shapes; any other arity, value, null, or reference leaves the body form unset and reports `alibre/history.body-form-unresolved`. `LOFTOPERATION` has solid output; the loft record has no thickness parameter. No thin specimen has been read.

**Need.** Save a thin extrusion, a thin revolution, and a thin sweep. Change the wall thickness and the wall side in separate saves. Compare the operation attributes and the parameter references.

### ALB-18. Block dimension references

**Question.** What do the two references of `BLOCKDIMENSION` select?

**Known.** `BLOCKDIMENSION` has two reference attributes. The history reader has no class-specific projection for this record.

**Need.** Save a block primitive with three unequal dimensions. Change each dimension separately, then rename one dimension. Compare both references and their target records before and after each edit.

### ALB-19. Spatial sketch constraint and axis references

**Question.** What do the fields of `CONSTRAINTPAIRXYZ`, `REFERENCEAXISXYZ`, and `REFERENCEDEPENDENTXYZ` select?

**Known.** `CONSTRAINTPAIRXYZ` has a list, a reference, three integers, two nulls, and a real. `REFERENCEAXISXYZ` has an enumeration, three references, and a list. `REFERENCEDEPENDENTXYZ` has a reference and an integer. `CONSTRAINTCONTEXTXYZ` stores its constraint list at attribute 0. The sketch reader retains unmapped constraints with their class.

**Need.** Save a spatial sketch of two unequal lines. Add coincidence, parallelism, perpendicularity, and an axis constraint in separate saves. Change one constrained point and reverse one line. Compare the constraint records, the axis references, the dependent references, and the referenced geometry after each change.

### ALB-20. Tangent mate controls

**Question.** Which attributes of `TANGENTMATEOPERATION` select the tangent geometry, contact side, and offset?

**Known.** The attribute types are list, reference, list, four enumerations, integer, enumeration, null, real, integer, and enumeration. The assembly reader has no class-specific tangent mate projection.

**Need.** Save an assembly with a cylinder tangent to a plane. Reverse the contact side, change the offset, and suppress the mate in separate saves. Repeat with two cylinders. Compare the operation attributes, selection records, and occurrence transforms after each change.

### ALB-22. Presentation controls and part configurations

**Question.** Which profile controls state decimal precision, which records select a part configuration, and which document fields have portable meaning?

**Known.** `INTEGERVALUEPAIR` stores `Distance Units` with value 3, `Distance Precision` with value 3, and `Angle Precision` with value 2. `MEASUREMENTFORMATPAIR` selects primary and dual distance formats by name. A primary single-segment format stores the suffix `"` and scale 25.4; a dual format stores `mm` and scale 1. The segment also stores integers and logicals. The integer 3 of each length segment equals `Distance Precision`, but the angle segment also stores 3 where `Angle Precision` is 2. The primary inch unit maps independently of these controls. The decoder keeps the font, hatch, configuration, version, and remaining profile records in one native record, and states `Face Color` as the appearance of a part (`alibre.md` §4.9). The part configurations differ only in attribute 6, which is 1, 2, 3, or 4. The density pairs have one value, and no committed file states a mass that their unit codes can be compared with. No evidence shows what `Edge Color`, `Face Reflectivity`, or the `Face Color` of an assembly controls.

**Need.** Save a dimensioned part with primary units changed from inches to millimetres, then change decimal precision, fractional display, dual units, font, and hatch separately. Compare profile pairs, segment fields, and dimension formats. Save a second named part configuration with one changed parameter and one suppressed feature; compare configuration records and the active selection. Change one non-identity document field at a time and compare its STEP records. Change the face colour and the edge colour of a part, and the face colour of an assembly that places it, in separate saves. Change the density, then its mass unit and its distance unit, in separate saves, and compare the density pairs. Exclude property-stream and identity values.

### ALB-26. Dimension annotation placement and format controls

**Question.** Which field places the text and the arrows of a linear dimension, and which roles do the presentation controls have?

**Known.** `DESIGNDIMENSION` references a presentation, a plane, and a parameter at attributes 1, 2, and 3. `LINEARDIMENSION` repeats the parameter at attribute 2, references planar points at attributes 16, 17, and 21, and references `OWNEDAXISUV` at attribute 18. `DIMENSIONANNOTATION` references a point holder, a composite measurement, and text bundles. The decoder states the plane and the three points as a dimension and its presentation, and keeps the text of the records in the native record of the document settings (`alibre.md` §4.9). The extent parameter is bound through the operation end condition. No sketch entity reference occurs in these fields. The first foot lies on a profile curve of the extrusion. The points of attributes 16 and 17 are the feet, and the point of attribute 21 lies over their middle at twice their height (`alibre.md` §4.2). The decoder reads the point of attribute 21 as a point of the dimension line, because no other stored point lies off the line of the feet. A text whose place was not changed agrees with that point, and no record shows a changed one. Each `MEASUREMENT` repeats the value of the parameter, and no `TOLERANCE` holds a value, so the roles of the tolerance fields are not known. `POINTHOLDERXYZ` holds (0, 0, 0), attribute 1 of `DIMENSIONANNOTATION` holds 9.0, attribute 26 of `LINEARDIMENSION` holds 0.5, and its attributes 19, 20, 24, and 25 hold 0.0. No attribute is known to state the arrows. No committed file has a dimension of a revolution. `alibre.md` §4.2 gives the conditions for `alibre/history.dimension-annotation-unmapped`.

**Need.** Save an extrusion with only dimension text moved, then with its witness-line spacing changed, then with its measurement unit, decimal count, and tolerance changed separately. Compare the three point fields, the owned axis, the annotation point holder, and the measurement and text records. Repeat for a revolution with a displayed angle dimension.

### ALB-4065. Bend relief type codes and sheet-metal parameter kinds

**Question.** Which bend relief shape does each integer value of `AD_BendReliefType` select, and what rules govern non-standard kinds on sheet-metal parameters?

**Known.** A sheet-metal part stores its settings in `PARAMETERTABLE` (`alibre.md` §4.4.1). The decoder maps `AD_Thickness`, `AD_GlobalBendRadius`, `AD_BendReliefWidth`, `AD_BendReliefDepth`, and `AD_KFactor` into the neutral sheet-metal rule, and stores `AD_MinimumBendRadius`, `AD_MINIMUM_RIP_WIDTH`, and `AD_BendReliefType` as native options. It reports `alibre/history.sheet-metal-settings-unmapped` for every `AD_BendReliefType` code (no relief shape is mapped) and for any sheet-metal parameter outside its expected kind (positive length, non-negative length for `AD_GlobalBendRadius`, unitless real for `AD_KFactor`, integer for `AD_BendReliefType`).

**Need.** Save a sheet-metal part with each bend relief shape (rectangular, round, tear, and any other offered option) in separate saves, with all other settings unchanged. Compare `AD_BendReliefType` and the relief geometry.

### ALB-4065A. Parameter equation grammar

**Question.** Which operators, functions, constants, and unit terms can `DOUBLEPARAMETER` attribute 1 store in parameter equations?

**Known.** The stored forms are a parameter name, and a parameter name followed by `/` and a number (`alibre.md` §4.4). The decoder reads `+`, `-`, `*`, `/`, a leading `-`, and parentheses as ordinary arithmetic where the result equals the stored value, and reports `alibre/history.parameter-equation-assumed`. A function call, `^`, a unit suffix, and a number added to a length or an angle keep the text and the stored value, and report `alibre/history.parameter-equation-unmapped`. The unit of a number added to a length is not known: the document stores centimetres and can display inches.

**Need.** Save a part with parameters using addition, subtraction, parentheses, negation, trigonometric functions, unit suffixes, and cross-parameter multiplication or division, one control per parameter. Compare attribute 1 text and unit codes.

### ALB-4065B. Assembly workspace units, datums, and extra lists

**Question.** Which unit tokens can `Default Units` in `DESIGNWORKSPACE` hold, what do non-empty lists at `DESIGNASSEMBLY` attributes 22 and 23 store, and when can assembly origin datums lie off the origin?

**Known.** `alibre.md` §5.2 and §5.4 accept only `cm` for `Default Units` (reporting `alibre/assembly.unit-unverified` otherwise, while still reading lengths in centimetres), expect origin datums at the origin (`alibre/assembly.datums-unread` otherwise), and expect empty lists at `DESIGNASSEMBLY` attributes 22 and 23 (`alibre/assembly.entities-unread` otherwise, and for any unknown assembly entity class).

**Need.** Save an assembly with workspace units changed to millimetres and inches, one with assembly-level features or reference geometry, and one with an assembly-level sketch or section view. Compare `Default Units`, origin datums, attributes 22 and 23, and new entity classes.

### ALB-4065C. Non-default `DESIGNINCLUSION` fields and unlinked member GUIDs

**Question.** What do `DESIGNINCLUSION` attributes 0, 4, 6, 8, 11, 12, 13, and any attributes past index 14 store when non-default, and when can an inclusion omit attribute 9 while its `DESIGNMEMBER` records carry GUIDs?

**Known.** `alibre.md` §5.2 and §5.4 describe attributes 0 (empty list), 4, 6, 8, 13 (null), 11 (empty `PROFILE`), and 12 (`0`). Non-default values, a non-empty or non-`PROFILE` attribute 11, a missing GUID at attribute 9, or extra attributes past index 14 report `alibre/assembly.inclusion-field-unmapped`. When attribute 9 is absent, `DESIGNMEMBER` GUIDs at attributes 5 and 6 have no native inclusion record and report `alibre/assembly.member-guid-unmapped`.

**Need.** Save assemblies with a patterned component, a mirrored component, a suppressed/reference/virtual component, and a non-default inclusion property or override, one change per save. Compare `DESIGNINCLUSION` attributes and `DESIGNMEMBER` GUIDs.

### ALB-27. Drawing (`.AD_DRW`) binary streams, 2D views, dimensions, and annotations

**Question.** What exact stream names and binary or Part 21 layouts do real Alibre Design `.AD_DRW` files use for sheet frames, projected/section/detail views, 2D sketch geometry, dimensions, tolerances, notes, balloons, and BOM tables?

**Known.** `alibre.md` §6 classifies `.AD_DRW` compound files as `alibre:ad-drw`, extracts container summaries, document metadata (`VERSION`, `PROP_DATA`, `STEP_DATA`), sheet/template metadata records, and external 3D model references (`CONSTITUENTS` and `REPOSITORYVERSIONREFERENCE`), and emits explicit typed losses (`alibre/drawing.sheets-not-transferred`, `alibre/drawing.views-not-transferred`, `alibre/drawing.dimensions-not-transferred`, `alibre/drawing.annotations-not-transferred`, `alibre/drawing.models-external`, and `alibre/source.streams-undecoded` for unread binary streams). No committed `.AD_DRW` specimen exists in `corpus/alibre/` yet.

**Need.** Save minimal clean-room `.AD_DRW` specimens from Alibre Design: an empty single-sheet drawing, a drawing with standard orthographic views of `box.AD_PRT`, a drawing with a section view and linear/diameter dimensions, a drawing with notes and a BOM table of `asm_two.AD_ASM`, and a multi-sheet drawing. Compare the CFB directory entries, `VERSION`, `PROP_DATA`, `CONSTITUENTS`, `STEP_DATA`, and any dedicated binary drawing streams.
