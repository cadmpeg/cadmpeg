// SPDX-License-Identifier: Apache-2.0
use super::*;
use cadmpeg_ir::geometry::analytic::CylinderSurface;
use cadmpeg_ir::geometry::Surface;
use cadmpeg_ir::ids::{FaceId, ShellId, SurfaceId};
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::scalar::{NonNegativeLength, PositiveLength};
use cadmpeg_ir::topology::{Face, FaceLoops, Sense};
use cadmpeg_test_support::ids::mint;

use crate::feature::edge_selection::SourceNames;
use crate::feature::operation::operands::{
    Bend, BendRelief, EdgeRead, GeneratedEdge, PlateSide, UnattachedPlate,
};
use crate::loss::InventorLossCode;
use crate::record_identity::Located;
use crate::test_support::sheet_metal::Fixture;

const THICKNESS: f64 = 2.0;
const INSIDE_RADIUS: f64 = 3.0;

type NamedFace = (&'static str, SolvedSurfaceGeometry);

fn plane(name: &'static str, origin: [f64; 3], normal: [f64; 3]) -> NamedFace {
    let [x, y, z] = origin;
    let [nx, ny, nz] = normal;
    let plane = PlaneSurface::try_new(
        Point3::new(x, y, z),
        Vector3::new(nx, ny, nz),
        Vector3::new(ny, nz, nx),
    )
    .expect("plane along an axis");
    (name, SolvedSurfaceGeometry::Plane(plane))
}

fn cylinder(name: &'static str, origin: [f64; 3], radius: f64) -> NamedFace {
    let [x, y, z] = origin;
    let cylinder = CylinderSurface::try_new(
        Point3::new(x, y, z),
        Vector3::new(0.0, 1.0, 0.0),
        Vector3::new(1.0, 0.0, 0.0),
        radius,
    )
    .expect("cylinder along the joined edge");
    (name, SolvedSurfaceGeometry::Cylinder(cylinder))
}

fn body(faces: impl IntoIterator<Item = NamedFace>) -> Topology {
    let mut topology = Topology::default();
    for (name, geometry) in faces {
        let surface = mint::<SurfaceId>(&format!("test:model:surface#{name}"));
        topology.faces.push(Face {
            id: mint::<FaceId>(&format!("test:model:face#{name}")),
            shell: mint::<ShellId>("test:model:shell#sheet"),
            surface: surface.clone(),
            sense: Sense::Forward,
            loops: FaceLoops::Unspecified { loops: Vec::new() },
            name: None,
            color: None,
            tolerance: None,
        });
        topology.surfaces.push(Surface {
            id: surface,
            geometry: SurfaceGeometry::Solved(geometry),
            source_object: None,
        });
    }
    topology
}

fn sheet() -> Vec<NamedFace> {
    vec![
        plane("sheet-top", [0.0, 0.0, 2.0], [0.0, 0.0, 1.0]),
        plane("sheet-bottom", [0.0, 0.0, 0.0], [0.0, 0.0, -1.0]),
        plane("sheet-back", [-20.0, 0.0, 0.0], [-1.0, 0.0, 0.0]),
        plane("sheet-left", [0.0, 0.0, 0.0], [0.0, -1.0, 0.0]),
        plane("sheet-right", [0.0, 10.0, 0.0], [0.0, 1.0, 0.0]),
    ]
}

fn sheet_end() -> NamedFace {
    plane("sheet-end", [0.0, 0.0, 0.0], [1.0, 0.0, 0.0])
}

fn bend_and_plate() -> Vec<NamedFace> {
    let center = [0.0, 0.0, 5.0];
    vec![
        cylinder("bend-inside", center, INSIDE_RADIUS),
        cylinder("bend-outside", center, INSIDE_RADIUS + THICKNESS),
        plane("bend-left", [0.0, 0.0, 0.0], [0.0, -1.0, 0.0]),
        plane("bend-right", [0.0, 10.0, 0.0], [0.0, 1.0, 0.0]),
        plane("plate-inner", [3.0, 0.0, 5.0], [-1.0, 0.0, 0.0]),
        plane("plate-outer", [5.0, 0.0, 5.0], [1.0, 0.0, 0.0]),
        plane("plate-left", [3.0, 0.0, 5.0], [0.0, -1.0, 0.0]),
        plane("plate-right", [3.0, 10.0, 5.0], [0.0, 1.0, 0.0]),
        plane("plate-end", [3.0, 0.0, 30.0], [0.0, 0.0, 1.0]),
    ]
}

fn joint() -> Joint {
    Joint {
        normal: Vector3::new(1.0, 0.0, 0.0),
        sides: 4,
        thickness: THICKNESS,
        inside_radius: INSIDE_RADIUS,
    }
}

fn before() -> Topology {
    body(sheet().into_iter().chain([sheet_end()]))
}

fn after(edit: impl FnOnce(&mut Vec<NamedFace>)) -> Topology {
    let mut faces = sheet();
    faces.extend(bend_and_plate());
    edit(&mut faces);
    body(faces)
}

#[test]
fn a_bend_that_replaces_the_whole_end_face_takes_the_whole_edge() {
    assert!(joint().takes_whole_edge(&before(), &after(|_| {})));
}

#[test]
fn a_bend_that_ends_inside_the_edge_is_not_proved() {
    assert!(!joint().takes_whole_edge(&before(), &after(|faces| faces.push(sheet_end()))));
    assert!(!joint().takes_whole_edge(
        &before(),
        &after(|faces| {
            faces.push(plane("relief-side", [0.0, 2.0, 0.0], [0.0, 1.0, 0.0]));
            faces.push(plane("relief-floor", [-3.0, 0.0, 0.0], [1.0, 0.0, 0.0]));
        }),
    ));
}

#[test]
fn a_step_that_changes_another_face_is_not_proved() {
    assert!(!joint().takes_whole_edge(
        &before(),
        &after(|faces| faces[2] = plane("sheet-back", [-21.0, 0.0, 0.0], [-1.0, 0.0, 0.0])),
    ));
    assert!(!joint().takes_whole_edge(
        &before(),
        &after(|faces| faces.retain(|(name, _)| *name != "plate-end")),
    ));
}

#[test]
fn a_bend_of_other_dimensions_is_not_proved() {
    let step = after(|_| {});
    for joint in [
        Joint {
            inside_radius: INSIDE_RADIUS + 1.0,
            ..joint()
        },
        Joint {
            thickness: THICKNESS + 1.0,
            ..joint()
        },
        Joint {
            sides: 5,
            ..joint()
        },
        Joint {
            normal: Vector3::new(0.0, 0.0, 1.0),
            ..joint()
        },
    ] {
        assert!(!joint.takes_whole_edge(&before(), &step));
    }
    assert!(!joint().takes_whole_edge(
        &before(),
        &after(|faces| {
            for face in faces.iter_mut().filter(|(name, _)| *name == "bend-outside") {
                *face = cylinder("bend-outside", [0.0, 0.0, 6.0], INSIDE_RADIUS + THICKNESS);
            }
        }),
    ));
}

struct Unattached {
    nodes: [Node; 2],
    operations: Operations,
    inventory: FeatureInventory,
}

const PLATE_SOURCE: u32 = 41;
const BEND_SOURCE: u32 = 42;

fn unattached() -> Unattached {
    let Fixture { plate, bend, .. } = Fixture::unattached();
    let [plate, bend] =
        [(plate, PLATE_SOURCE), (bend, BEND_SOURCE)].map(|(record, source_index)| {
            let mut payload = (*record).clone();
            payload.header.source_index = source_index;
            Located::new(
                payload,
                record.identity.type_id.clone(),
                record.identity.segment_token.clone(),
                record.identity.record_ordinal,
            )
        });
    let nodes = [&plate, &bend].map(|source| Node {
        placed: true,
        ..Node::feature(&source.identity, source.id(), 0, None).expect("node")
    });
    let operations = Operations::from([
        (
            plate.id(),
            Operation::WallWithUnreadAttachment {
                profile: ProfileRead::Regions {
                    sketch: mint("test:design:sketch#plate"),
                    regions: Vec::new(),
                },
                thickness: PositiveLength::new(THICKNESS).expect("thickness"),
                side: Some(PlateSide::Reverse),
                attachment: "attachment".to_owned(),
                selection: None,
            },
        ),
        (
            bend.id(),
            Operation::BendWithUnreadLine {
                native: bend.id(),
                inside_radius: NonNegativeLength::new(INSIDE_RADIUS).expect("radius"),
                plate: Some(UnattachedPlate {
                    plate: nodes[0].id.clone(),
                    attachment: "attachment".to_owned(),
                }),
                controls: None,
            },
        ),
    ]);
    let inventory = FeatureInventory {
        features: vec![plate, bend],
        edge_inputs: EdgeInventory {
            generated_sources: Some(HashMap::from([(PLATE_SOURCE, face_names())])),
            generated_sources_complete: true,
            ..EdgeInventory::default()
        },
        ..FeatureInventory::default()
    };
    Unattached {
        nodes,
        operations,
        inventory,
    }
}

fn face_names() -> SourceNames {
    SourceNames {
        face_revisions: 1,
        edge_revisions: 0,
    }
}

fn settled(edit: impl FnOnce(&mut Unattached)) -> bool {
    let mut pair = unattached();
    edit(&mut pair);
    settle_unattached(&pair.nodes, &mut pair.operations, &pair.inventory);
    let [plate, bend] = &pair.nodes;
    match (
        plate.operation(&pair.operations),
        bend.operation(&pair.operations),
    ) {
        (
            Some(Operation::Wall {
                side: PlateSide::Reverse,
                ..
            }),
            Some(Operation::UnchangedBend { plate: pair, .. }),
        ) => {
            assert_eq!(pair.plate, plate.id);
            true
        }
        (
            Some(Operation::WallWithUnreadAttachment { .. }),
            Some(Operation::BendWithUnreadLine { .. }),
        ) => false,
        _ => panic!("a pair settles as a whole"),
    }
}

#[test]
fn a_bend_that_made_no_face_leaves_its_unattached_plate_a_wall() {
    assert!(settled(|_| {}));
}

#[test]
fn an_unattached_pair_needs_complete_names_of_the_plate_alone() {
    let names = |pair: &mut Unattached, edit: fn(&mut HashMap<u32, SourceNames>)| {
        edit(
            pair.inventory
                .edge_inputs
                .generated_sources
                .as_mut()
                .expect("names"),
        );
    };
    assert!(!settled(|pair| {
        pair.inventory.edge_inputs.generated_sources_complete = false;
    }));
    assert!(!settled(|pair| names(pair, |names| {
        names.insert(BEND_SOURCE, face_names());
    })));
    assert!(!settled(|pair| names(pair, HashMap::clear)));
    assert!(!settled(|pair| pair.nodes[1].suppressed = Some(true)));
}

#[test]
fn an_unread_side_or_profile_keeps_the_plate_unattached() {
    let edits: [fn(&mut Operation); 2] = [
        |operation| {
            if let Operation::WallWithUnreadAttachment { side, .. } = operation {
                *side = None;
            }
        },
        |operation| {
            if let Operation::WallWithUnreadAttachment { profile, .. } = operation {
                *profile = ProfileRead::Native("selection".to_owned());
            }
        },
    ];
    for edit in edits {
        assert!(!settled(|pair| {
            let record = pair.nodes[0].record.clone();
            edit(pair.operations.get_mut(&record).expect("plate"));
        }));
    }
}

#[test]
fn a_proved_joint_retains_no_control_of_its_plate_bend_or_corner() {
    let Unattached { nodes, .. } = unattached();
    let [plate, bend] = nodes;
    let corner = crate::test_support::design_node("corner", 2);
    let length = |value| PositiveLength::new(value).expect("length");
    let clearance = NonNegativeLength::new(0.0).expect("clearance");
    let attachment = EdgeRead::Generated {
        edges: vec![GeneratedEdge {
            feature: mint("test:design:feature#base"),
            local_id: cadmpeg_core::text::NonBlankString::new("edge").expect("name"),
        }],
        native: "attachment".to_owned(),
    };
    let operations = Operations::from([
        (
            plate.record.clone(),
            Operation::AttachedPlate {
                profile: ProfileRead::Native("profile".to_owned()),
                thickness: length(THICKNESS),
                side: PlateSide::Forward,
                attachment: attachment.clone(),
            },
        ),
        (
            bend.record.clone(),
            Operation::Bend(Box::new(Bend {
                plate: plate.id.clone(),
                attachment,
                inside_radius: length(INSIDE_RADIUS),
                relief: BendRelief {
                    width: length(1.0),
                    depth: length(1.0),
                    minimum_remnant: clearance,
                    seam_gap: clearance,
                },
                transition: clearance,
            })),
        ),
        (
            corner.record.clone(),
            Operation::Corner {
                bend: bend.id.clone(),
            },
        ),
    ]);
    let proved = HashSet::from([plate.id.clone(), bend.id.clone()]);
    let nodes = [plate, bend, corner];
    let nodes = Nodes {
        nodes: &nodes,
        operations: &operations,
    };
    let codes = |proved: &HashSet<FeatureId>| {
        super::super::retained_control_losses(nodes, proved)
            .into_iter()
            .map(|loss| loss.code)
            .collect::<Vec<_>>()
    };
    assert!(codes(&proved).is_empty());
    assert_eq!(
        codes(&HashSet::new()),
        [
            InventorLossCode::FeatureSheetMetalAttachmentControlsRetained,
            InventorLossCode::FeatureSheetMetalBendControlsRetained,
            InventorLossCode::FeatureSheetMetalStyleFormsNative,
            InventorLossCode::FeatureSheetMetalCornerControlsRetained,
        ]
        .map(|code| code.note("retained").code)
    );
}
