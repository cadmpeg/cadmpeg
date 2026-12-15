# Alibre loss census

The CLI inspected and decoded 41 corpus inputs and 46 private inputs. Both groups had zero command failures. Each input had a 120-second command limit. Counts below precede the direction correction. Occurrences count report loss entries, including component entries; they do not count affected records inside an aggregated entry. Private results contain counts only.

| Loss code | Corpus files | Corpus occurrences | Private files | Private occurrences |
|---|---:|---:|---:|---:|
| alibre/source.streams-undecoded | 41 | 72 | 46 | 80 |
| alibre/source.record-extensions-unprojected | 41 | 52 | 46 | 63 |
| alibre/history.presentation-unmapped | 41 | 52 | 46 | 63 |
| alibre/history.dimension-annotation-unmapped | 37 | 59 | 38 | 42 |
| alibre/history.direction-flag-assumed | 37 | 48 | 38 | 42 |
| alibre/assembly.member-design-unmerged | 16 | 31 | 17 | 34 |
| alibre/assembly.member-dialect-unverified | 16 | 27 | 17 | 34 |
| alibre/assembly.member-tolerance-unmerged | 16 | 27 | 17 | 34 |
| alibre/source.kernel-dialect-unverified | 25 | 25 | 29 | 29 |
| alibre/assembly.member-guid-unmapped | 16 | 20 | 17 | 17 |
| alibre/assembly.constraint-field-unmapped | 8 | 8 | 8 | 8 |
| alibre/history.spatial-sketch-constraint-unmapped | 0 | 0 | 2 | 8 |
| alibre/history.chamfer-settings-unmapped | 0 | 0 | 6 | 6 |
| alibre/history.sweep-settings-unmapped | 2 | 2 | 2 | 2 |
| alibre/history.variable-fillet-direction-assumed | 2 | 2 | 2 | 2 |
| alibre/geometry.procedural-surface-untyped | 1 | 1 | 2 | 2 |
| alibre/history.loft-settings-unmapped | 1 | 1 | 2 | 2 |
| alibre/history.face-selection-unresolved | 1 | 2 | 0 | 0 |
| alibre/assembly.entities-unread | 0 | 0 | 2 | 2 |
| alibre/assembly.record-unreadable | 0 | 0 | 2 | 2 |
| alibre/history.state-unread | 0 | 0 | 2 | 2 |
| alibre/history.sweep-sketch-unresolved | 0 | 0 | 2 | 2 |
| alibre/history.hole-shape-assumed | 0 | 0 | 1 | 1 |
| alibre/assembly.constraint-unresolved | 0 | 0 | 1 | 1 |
| alibre/history.sheet-metal-settings-unmapped | 1 | 1 | 0 | 0 |

## Corpus results

Every row passed CLI inspect and decode. Loss counts include resolved components.

| Input | Loss occurrences |
|---|---:|
| corpus/alibre/M01a.AD_ASM | 11 |
| corpus/alibre/M02a.AD_ASM | 19 |
| corpus/alibre/M02b.AD_ASM | 19 |
| corpus/alibre/M03a.AD_ASM | 11 |
| corpus/alibre/M03b.AD_ASM | 11 |
| corpus/alibre/M04a.AD_ASM | 11 |
| corpus/alibre/M04b.AD_ASM | 11 |
| corpus/alibre/M05a.AD_ASM | 11 |
| corpus/alibre/P01a.AD_PRT | 6 |
| corpus/alibre/P03a.AD_PRT | 6 |
| corpus/alibre/P04d.AD_PRT | 7 |
| corpus/alibre/P04e.AD_PRT | 7 |
| corpus/alibre/P10a.AD_PRT | 5 |
| corpus/alibre/P10b.AD_PRT | 5 |
| corpus/alibre/P16a.AD_PRT | 6 |
| corpus/alibre/T01a.AD_PRT | 6 |
| corpus/alibre/T02a.AD_PRT | 6 |
| corpus/alibre/T03a.AD_PRT | 8 |
| corpus/alibre/T03b.AD_PRT | 8 |
| corpus/alibre/T04a.AD_PRT | 8 |
| corpus/alibre/T04b.AD_PRT | 10 |
| corpus/alibre/T05a.AD_PRT | 7 |
| corpus/alibre/T05b.AD_PRT | 7 |
| corpus/alibre/T05c.AD_PRT | 7 |
| corpus/alibre/asm_box.AD_PRT | 6 |
| corpus/alibre/asm_cylinder.AD_PRT | 6 |
| corpus/alibre/asm_nested.AD_ASM | 29 |
| corpus/alibre/asm_repeat.AD_ASM | 18 |
| corpus/alibre/asm_rotated.AD_ASM | 18 |
| corpus/alibre/asm_two.AD_ASM | 18 |
| corpus/alibre/box.AD_PRT | 6 |
| corpus/alibre/box_hole.AD_PRT | 6 |
| corpus/alibre/cone.AD_PRT | 4 |
| corpus/alibre/cylinder.AD_PRT | 6 |
| corpus/alibre/cylinder_fillet.AD_PRT | 6 |
| corpus/alibre/loft.AD_PRT | 6 |
| corpus/alibre/smp_box.AD_SMP | 7 |
| corpus/alibre/sub3.AD_ASM | 18 |
| corpus/alibre/top_flex.AD_ASM | 21 |
| corpus/alibre/top_nested_hidden.AD_ASM | 21 |
| corpus/alibre/top_two_subs.AD_ASM | 21 |

## Selection and correction

`T05a.AD_PRT` and `T05c.AD_PRT` have the end cap at z = -10 mm. `T05b.AD_PRT` has the end cap at z = 10 mm. The regression test checks the decoded reversal against these caps. The blind end-condition logical is false along the sketch normal and true along its reverse. Remove `history.direction-flag-assumed`; retain the reversal and its parameter-bound extent.

The higher ranked losses are streams-undecoded (152 occurrences), record-extensions-unprojected (115), presentation-unmapped (115), and dimension-annotation-unmapped (101). These require document-property or presentation fields, or entity extension meanings that the current paired files do not establish. The direction assumption (90 occurrences) is the first ranked loss with both logical senses established by committed cap geometry. No guessed mapping replaces the higher losses.

## Remaining evidence

| Loss | Save or comparison required |
|---|---|
| alibre/source.streams-undecoded | Change one document property, hole option, or thread option per save; compare the corresponding streams (ALB-03). |
| alibre/source.record-extensions-unprojected | Save one body and several bodies; compare entity base and body extension integers (ALB-05). |
| alibre/history.presentation-unmapped | Change one font, hatch, display format, or document profile field per save; compare the profile records. |
| alibre/history.dimension-annotation-unmapped | Move one extrusion or revolution dimension label per save; compare DESIGNDIMENSION references, placement, and parameter binding. |
| alibre/assembly.member-design-unmerged | Compare a placed component with its standalone decode and editable scope; no new save is required for scope projection. |
| alibre/assembly.member-dialect-unverified | Compare the embedded component header and grammar against its standalone part; a new save in each declared format band must establish dialect admission. |
| alibre/assembly.member-tolerance-unmerged | Save an assembly with component tolerances changed independently; compare assembly and component tolerance scopes. |
| alibre/source.kernel-dialect-unverified | Save the same construction in each declared save-format band; compare record grammar before admitting the band. |
| alibre/assembly.member-guid-unmapped | Save a component replacement and a new component version separately; compare member and inclusion GUID fields (ALB-10). |
| alibre/assembly.constraint-field-unmapped | Flip each mate operand separately and change alignment; compare mate logicals (ALB-09). |
| alibre/history.spatial-sketch-constraint-unmapped | Add one spatial constraint per save; compare its operands and constraint class (ALB-13). |
| alibre/history.chamfer-settings-unmapped | Reverse a two-distance chamfer side and change each propagation control separately (ALB-14). |
| alibre/history.sweep-settings-unmapped | Change path extent, twist, guide and corner controls separately; compare SWEEPSKETCHOPERATION fields (ALB-02). |
| alibre/history.variable-fillet-direction-assumed | Reverse the selected edge and swap start/end radii separately; compare radius parameters against both chain ends. |
| alibre/geometry.procedural-surface-untyped | Change loft end tangency and section matching separately; compare skinsur construction fields (ALB-01). |
| alibre/history.loft-settings-unmapped | Change section count and end tangency separately; compare LOFTOPERATION fields (ALB-08). |
| alibre/history.face-selection-unresolved | Split and merge the selected face separately; compare topology signatures and piece ancestry (ALB-07). |
| alibre/assembly.entities-unread | Add one assembly operation per save; compare new operation and state entities. |
| alibre/assembly.record-unreadable | Save one inclusion, then change flexible status; compare required records and flexible lists (ALB-12). |
| alibre/history.state-unread | Add one feature per save and compare the state operation and its dependencies (ALB-02). |
| alibre/history.sweep-sketch-unresolved | Save the same path as a spatial sketch and as planar sketches; compare profile/path references (ALB-13). |
| alibre/history.hole-shape-assumed | Change each counterbore diameter and depth separately; compare the three parameter references (ALB-15). |
| alibre/assembly.constraint-unresolved | Save one mate on an edge or curved face; compare signatures and solved placements (ALB-09). |
| alibre/history.sheet-metal-settings-unmapped | Change the bend relief shape separately; compare AD_BendReliefType and flat-pattern geometry (ALB-04). |

## Validation

CLI census: passed. Codec tests: 175 passed. Clippy with warnings denied and formatting: passed. Workspace golden regeneration: passed; 32 changed snapshots reviewed as direction-loss removal only. Parameter edit, suppression, cache-free reopen and target rebuild behavior: not tested; this change retains the existing parametric direction mapping.
