// SPDX-License-Identifier: Apache-2.0
//! Synthetic `.slvs` fixture builders for tests.

/// Minimal header-only `SolveSpaceREVa` document.
pub(crate) fn minimal_header_only() -> Vec<u8> {
    b"\xb1\xb2\xb3SolveSpaceREVa\n".to_vec()
}

/// Synthetic `.slvs` document covering groups, remap blocks, external links,
/// params, requests, entities (point, normal, distance, workplane, line,
/// circle, arc), constraints, styles, cached surfaces, and cached curves.
pub(crate) fn synthetic_full_document() -> Vec<u8> {
    let mut out = b"\xb1\xb2\xb3SolveSpaceREVa\n\n".to_vec();
    out.extend_from_slice(
        br"Group.h.v=00000001
Group.type=5000
Group.name=#references
Group.skipFirst=0
Group.visible=1
Group.suppress=0
Group.remap={
}
Group.impFile=
Group.impFileRel=
AddGroup

Group.h.v=00000002
Group.type=5001
Group.order=1
Group.name=sketch-in-plane
Group.activeWorkplane.v=80020000
Group.subtype=6000
Group.visible=1
Group.suppress=0
Group.remap={
    1 00040000 1002
    2 00040001 1002
}
Group.impFile=
Group.impFileRel=
AddGroup

Group.h.v=00000003
Group.type=5300
Group.order=2
Group.name=part-link
Group.visible=1
Group.suppress=1
Group.remap={
}
Group.impFile=C:\parts\bracket.slvs
Group.impFileRel=bracket.slvs
AddGroup

Param.h.v.=00010010
Param.val=25.00000000000000000000
AddParam

Param.h.v.=00010011
AddParam

Request.h.v=00000001
Request.type=100
Request.group.v=00000001
Request.construction=0
AddRequest

Request.h.v=00000002
Request.type=200
Request.group.v=00000002
Request.workplane.v=80020000
Request.construction=0
AddRequest

Entity.h.v=00010001
Entity.type=2000
Entity.construction=0
Entity.actVisible=1
AddEntity

Entity.h.v=00010020
Entity.type=3000
Entity.construction=0
Entity.point[0].v=00010001
Entity.actNormal.w=1.00000000000000000000
Entity.actVisible=1
AddEntity

Entity.h.v=00010000
Entity.type=10000
Entity.construction=0
Entity.point[0].v=00010001
Entity.normal.v=00010020
Entity.actVisible=1
AddEntity

Entity.h.v=00020001
Entity.type=2001
Entity.construction=0
Entity.workplane.v=00010000
Entity.actPoint.x=10.00000000000000000000
Entity.actVisible=1
AddEntity

Entity.h.v=00020002
Entity.type=2001
Entity.construction=0
Entity.workplane.v=00010000
Entity.actPoint.y=10.00000000000000000000
Entity.actVisible=1
AddEntity

Entity.h.v=00020000
Entity.type=11000
Entity.construction=0
Entity.point[0].v=00010001
Entity.point[1].v=00020001
Entity.workplane.v=00010000
Entity.actVisible=1
AddEntity

Entity.h.v=00020040
Entity.type=4000
Entity.construction=0
Entity.workplane.v=00010000
Entity.actDistance=5.00000000000000000000
Entity.actVisible=1
AddEntity

Entity.h.v=00030000
Entity.type=13000
Entity.construction=0
Entity.point[0].v=00010001
Entity.normal.v=00010020
Entity.distance.v=00020040
Entity.workplane.v=00010000
Entity.actVisible=1
AddEntity

Entity.h.v=00040000
Entity.type=14000
Entity.construction=0
Entity.point[0].v=00010001
Entity.point[1].v=00020001
Entity.point[2].v=00020002
Entity.normal.v=00010020
Entity.workplane.v=00010000
Entity.actVisible=1
AddEntity

Entity.h.v=00050000
Entity.type=11000
Entity.construction=1
Entity.point[0].v=00010001
Entity.point[1].v=00020001
Entity.actVisible=1
AddEntity

Constraint.h.v=00000001
Constraint.type=30
Constraint.group.v=00000002
Constraint.workplane.v=00010000
Constraint.ptA.v=00010001
Constraint.ptB.v=00020001
Constraint.valA=10.00000000000000000000
Constraint.other=0
Constraint.reference=0
AddConstraint

Style.h.v=00000100
Style.name=custom
Style.width=2.00000000000000000000
Style.color=00ffffff
Style.visible=1
Style.exportable=1
AddStyle

Surface 00000001 00646464 80030001 1 1
SCtrl 0 0 0.0 0.0 0.0 Weight 1.0
SCtrl 0 1 10.0 0.0 0.0 Weight 1.0
SCtrl 1 0 0.0 10.0 0.0 Weight 1.0
SCtrl 1 1 10.0 10.0 0.0 Weight 1.0
TrimBy 00000001 0 0.0 0.0 0.0 10.0 0.0 0.0
AddSurface

Curve 00000001 1 1 00000001 00000002
CCtrl 0 0.0 0.0 0.0 Weight 1.0
CCtrl 1 10.0 0.0 0.0 Weight 1.0
CurvePt 1 0.0 0.0 0.0
CurvePt 1 10.0 0.0 0.0
AddCurve
",
    );
    out
}
