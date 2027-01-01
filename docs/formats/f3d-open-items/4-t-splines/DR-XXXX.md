### DR-XXXX. Target of an Extrude whose end face shows its plane

**Question.** Which entity did the termination group of a one-sided `Extrude` select, when no face of the stored states or of the model carries the names of its recipe? Does the end follow the plane of the stored end face when the design before the `Extrude` changes?

**Known.** `f3d.md` §3.1 "**Lost target of a one-sided Extrude.**" gives the plane in which the stored step ends. A planar target across the travel, a target surface that meets the whole profile at one height, and the nearest place of a target with several faces can give the same end face.

**Need.** A one-sided Extrude to a planar face of an inserted component, and one to a face that a later edit removes, each saved again after the edit. The same Extrudes with an offset from the target, positive and negative. One Extrude to a cylinder that touches the plane of the end face along a line of the profile.

**Note.** The decoder states the plane of the end face, keeps the native selection as its input, and reports `feature.extrude-end-from-stored-face-assumed` and `feature.extrude-limit-face-unresolved`. It keeps the selection alone for an offset from the target, because the lost face gives no side of the offset, and for face-extend option `2`, because the faces that adjoin the target can then end the travel.

**Conflict.** None.
