// SPDX-License-Identifier: Apache-2.0
//! Projection of edge and face treatments.

use std::collections::BTreeMap;

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::dressup::{
    BlendControls, Chamfer, ChamferSet, ChamferSize, FaceSide, Fillet, FilletSection, FilletSet,
    FilletSize,
};
use cadmpeg_ir::design::selection::{Anchor, MemberOrder, Picks, Selection};
use cadmpeg_ir::features::edge_treatments::{ChamferSpec, RadiusSpec};
use cadmpeg_ir::features::selections::{EdgeSelection, FaceSelection};
use cadmpeg_ir::features::FeatureOperation as LegacyOperation;
use cadmpeg_ir::scalar::PositiveReal;

fn selection<O: MemberOrder>(native: Option<&str>) -> Option<Selection<O>> {
    Some(Selection {
        at: Anchor::Input,
        picks: Picks::Unread,
        native: native
            .map(|value| vec![value.to_owned()].try_into())
            .transpose()
            .ok()?,
    })
}

fn edge<O: MemberOrder>(value: &EdgeSelection) -> Option<(Selection<O>, bool)> {
    let native = match value {
        EdgeSelection::Unresolved => None,
        EdgeSelection::Native(native) => Some(native.as_str()),
        _ => return None,
    };
    Some((selection(native)?, native.is_some()))
}

fn face<O: MemberOrder>(value: &FaceSelection) -> Option<(Selection<O>, bool)> {
    let native = match value {
        FaceSelection::Unresolved => None,
        FaceSelection::Native(native) => Some(native.as_str()),
        _ => return None,
    };
    Some((selection(native)?, native.is_some()))
}

fn radius(value: &RadiusSpec) -> Result<Option<FilletSize>, ()> {
    Ok(match value {
        RadiusSpec::Unresolved { form: None } => None,
        RadiusSpec::Constant { radius } => Some(FilletSize::Radius(Dimension::Literal(*radius))),
        RadiusSpec::Chordal { chord_length } => {
            Some(FilletSize::Chord(Dimension::Literal(*chord_length)))
        }
        RadiusSpec::Asymmetric {
            offset_one,
            offset_two,
        } => Some(FilletSize::Offsets {
            first: Dimension::Literal(*offset_one),
            second: Dimension::Literal(*offset_two),
        }),
        _ => return Err(()),
    })
}

fn controls() -> BlendControls {
    BlendControls {
        corner_style: None,
        corners: Vec::new(),
        limits: Vec::new(),
        keep: None,
        transitions: Vec::new(),
        overflow: None,
        keep_features: None,
        round_corners: None,
    }
}

pub(super) fn operation(value: &LegacyOperation) -> Option<FeatureOperation> {
    let mut read = false;
    match value {
        LegacyOperation::Fillet { groups } => {
            let mut sets = Vec::new();
            for group in groups {
                let (edges, selected) = edge(&group.edges)?;
                let size = radius(&group.radius).ok()?;
                let weight = match group.tangency_weight {
                    Some(value) => Some(Dimension::Literal(PositiveReal::new(value.get())?)),
                    None => None,
                };
                read |= selected || size.is_some() || weight.is_some();
                sets.push(FilletSet::Edges {
                    edges,
                    section: FilletSection {
                        size,
                        profile: None,
                        weight,
                    },
                    spine: None,
                    hold: [None, None],
                });
            }
            read.then(|| {
                FeatureOperation::Fillet(Box::new(Fillet {
                    sets,
                    controls: controls(),
                    native_options: BTreeMap::new(),
                    source_settings: BTreeMap::new(),
                }))
            })
        }
        LegacyOperation::FaceBlend {
            operands,
            radius: value,
        } => {
            let (first, first_read) = face(operands.first_faces())?;
            let (second, second_read) = face(operands.second_faces())?;
            let size = radius(value).ok()?;
            (first_read || second_read || size.is_some()).then(|| {
                FeatureOperation::Fillet(Box::new(Fillet {
                    sets: vec![FilletSet::Faces {
                        first: FaceSide {
                            faces: first,
                            hold: None,
                        },
                        second: Box::new(FaceSide {
                            faces: second,
                            hold: None,
                        }),
                        section: FilletSection {
                            size,
                            profile: None,
                            weight: None,
                        },
                        spine: None,
                        near: None,
                        trim: None,
                    }],
                    controls: controls(),
                    native_options: BTreeMap::new(),
                    source_settings: BTreeMap::new(),
                }))
            })
        }
        LegacyOperation::Chamfer {
            groups,
            flip_direction: false,
        } => {
            let mut sets = Vec::new();
            for group in groups {
                let (edges, selected) = edge(&group.edges)?;
                let size = match group.spec {
                    ChamferSpec::Unresolved { form: None } => None,
                    ChamferSpec::Distance { distance } => {
                        Some(ChamferSize::Distance(Dimension::Literal(distance)))
                    }
                    ChamferSpec::TwoDistances { first, second } if first == second => {
                        Some(ChamferSize::Distance(Dimension::Literal(first)))
                    }
                    _ => return None,
                };
                read |= selected || size.is_some();
                sets.push(ChamferSet {
                    edges,
                    size,
                    reference: None,
                    flip: None,
                    measure: None,
                });
            }
            read.then(|| {
                FeatureOperation::Chamfer(Box::new(Chamfer {
                    sets,
                    controls: controls(),
                    native_options: BTreeMap::new(),
                    source_settings: BTreeMap::new(),
                }))
            })
        }
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use cadmpeg_ir::features::edge_treatments::{ChamferGroup, FilletGroup};
    use cadmpeg_ir::features::selections::NonEmptyMembers;
    use cadmpeg_ir::features::FaceBlendOperands;
    use cadmpeg_ir::scalar::PositiveLength;

    #[test]
    fn edge_blend_retains_native_edges_and_radius() {
        let value = LegacyOperation::Fillet {
            groups: NonEmptyMembers::one(FilletGroup {
                edges: EdgeSelection::Native("nx:edges#1".to_owned()),
                radius: RadiusSpec::Constant {
                    radius: PositiveLength::new(2.0).unwrap(),
                },
                tangency_weight: None,
            }),
        };
        let Some(FeatureOperation::Fillet(fillet)) = operation(&value) else {
            panic!("fillet")
        };
        let [FilletSet::Edges { edges, section, .. }] = fillet.sets.as_slice() else {
            panic!("edges")
        };
        assert_eq!(edges.native.as_ref().unwrap().as_slice(), ["nx:edges#1"]);
        assert!(
            matches!(section.size, Some(FilletSize::Radius(Dimension::Literal(radius))) if radius.get() == 2.0)
        );
    }

    #[test]
    fn face_blend_retains_face_selections_and_radius() {
        let value = LegacyOperation::FaceBlend {
            operands: FaceBlendOperands::new(
                FaceSelection::Native("nx:faces#1".to_owned()),
                FaceSelection::Native("nx:faces#2".to_owned()),
            )
            .unwrap(),
            radius: RadiusSpec::Constant {
                radius: PositiveLength::new(3.0).unwrap(),
            },
        };
        let Some(FeatureOperation::Fillet(fillet)) = operation(&value) else {
            panic!("face blend")
        };
        let [FilletSet::Faces {
            first,
            second,
            section,
            ..
        }] = fillet.sets.as_slice()
        else {
            panic!("faces")
        };
        assert_eq!(
            first.faces.native.as_ref().unwrap().as_slice(),
            ["nx:faces#1"]
        );
        assert_eq!(
            second.faces.native.as_ref().unwrap().as_slice(),
            ["nx:faces#2"]
        );
        assert!(
            matches!(section.size, Some(FilletSize::Radius(Dimension::Literal(radius))) if radius.get() == 3.0)
        );
    }

    #[test]
    fn chamfer_retains_distance_without_inventing_flip() {
        let value = LegacyOperation::Chamfer {
            groups: NonEmptyMembers::one(ChamferGroup {
                edges: EdgeSelection::Unresolved,
                spec: ChamferSpec::Distance {
                    distance: PositiveLength::new(4.0).unwrap(),
                },
            }),
            flip_direction: false,
        };
        let Some(FeatureOperation::Chamfer(chamfer)) = operation(&value) else {
            panic!("chamfer")
        };
        let [set] = chamfer.sets.as_slice() else {
            panic!("one set")
        };
        assert!(
            matches!(set.size, Some(ChamferSize::Distance(Dimension::Literal(distance))) if distance.get() == 4.0)
        );
        assert!(set.flip.is_none());
    }

    #[test]
    fn unread_fillet_stays_unresolved() {
        let value = LegacyOperation::Fillet {
            groups: NonEmptyMembers::one(FilletGroup {
                edges: EdgeSelection::Unresolved,
                radius: RadiusSpec::Unresolved { form: None },
                tangency_weight: None,
            }),
        };
        assert!(operation(&value).is_none());
    }
}
