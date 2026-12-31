// SPDX-License-Identifier: Apache-2.0
//! Features that are the mirror image of another feature.

use std::collections::{BTreeMap, BTreeSet, HashMap};

use cadmpeg_core::collections::insert_consistent;
use cadmpeg_core::decode::{exactly_one, unique_index};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::reference::derive_reference_direction;

use super::draft::datum_plane_operation;
use crate::container::ContainerScan;
use crate::datum::DatumPlane;
use crate::decode::feature_record::FeatureRecord;
use crate::decode::operation::{
    Extrude, FillBoundary, MirrorCopy, Operation, PlaneFrame, Profile, Revolve,
};
use crate::decode::source_carriers::SourceUnitCarriers;
use crate::feature::definitions::copies::FeatureCopy;
use crate::feature::definitions::FeatureParameterFrameOwner;
use crate::feature::schema::SchemaClass;
use crate::loss::CreoLossCode;
use crate::surface::{SurfaceKind, SurfaceRow};
use crate::vecmath::{dot, local_system_columns, normalize, points_agree_within, scale, sub};

const EPS_REFLECTION: f64 = 1.0e-9;

/// The rows of a matrix, then the origin.
type Map = [[f64; 3]; 4];

const IDENTITY: Map = [
    [1.0, 0.0, 0.0],
    [0.0, 1.0, 0.0],
    [0.0, 0.0, 1.0],
    [0.0, 0.0, 0.0],
];

#[derive(Debug, Clone, Copy, PartialEq)]
struct Mirror {
    normal: [f64; 3],
    origin: [f64; 3],
}

impl Mirror {
    /// The reflection that maps the feature placed by `source` onto the one
    /// placed by `copy`. A rotation, a translation, and a reflection with a
    /// shift along its plane give none.
    fn between(source: Map, copy: Map) -> Option<Self> {
        let [sx, sy, sz, source_origin] = source;
        let [cx, cy, cz, copy_origin] = copy;
        let turn = [cx, cy, cz].map(|row| [sx, sy, sz].map(|other| dot(row, other)));
        let [[xx, xy, xz], [yx, yy, yz], [zx, zy, zz]] = turn;
        let doubled = [
            [1.0 - xx, 0.0 - xy, 0.0 - xz],
            [0.0 - yx, 1.0 - yy, 0.0 - yz],
            [0.0 - zx, 0.0 - zy, 1.0 - zz],
        ];
        let [x, y, z] = doubled;
        let [[along_x, ..], [_, along_y, _], [.., along_z]] = doubled;
        let longest = if along_x >= along_y && along_x >= along_z {
            x
        } else if along_y >= along_z {
            y
        } else {
            z
        };
        let normal = normalize(longest)?;
        let shift = sub(copy_origin, turn.map(|row| dot(row, source_origin)));
        let origin = scale(normal, dot(shift, normal) / 2.0);
        let mirrored = normal.map(|component| scale(normal, 2.0 * component));
        (doubled
            .into_iter()
            .zip(mirrored)
            .all(|(row, expected)| points_agree_within(row, expected, EPS_REFLECTION))
            && points_agree_within(shift, scale(origin, 2.0), EPS_REFLECTION))
        .then_some(Self { normal, origin })
    }

    fn lies_on(self, plane: DatumPlane) -> bool {
        let normal = plane.normal();
        (dot(normal, self.normal).abs() - 1.0).abs() <= EPS_REFLECTION
            && points_agree_within([dot(normal, self.origin)], [plane.offset()], EPS_REFLECTION)
    }

    /// Whether the reflection maps an axis-aligned box to an axis-aligned box.
    fn keeps_boxes(self) -> bool {
        self.normal
            .into_iter()
            .any(|component| component.abs() >= 1.0 - EPS_REFLECTION)
    }

    fn image(self, point: [f64; 3]) -> [f64; 3] {
        let height = dot(sub(point, self.origin), self.normal);
        sub(point, scale(self.normal, 2.0 * height))
    }

    fn frame(self) -> Option<PlaneFrame> {
        let normal = Vector3::from(self.normal);
        PlaneFrame::new(
            Point3::from(self.origin),
            normal,
            derive_reference_direction(normal),
        )
    }
}

/// How the faces of a copy compare with the mirror image of its source.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Image {
    /// All faces are planes, and each image is one face of the copy.
    Confirmed,
    /// A face has no box that states its image.
    Unproven,
    Contradicted,
}

type Corners = [[f64; 3]; 2];

fn plane_boxes(scan: &ContainerScan<'_>, faces: &[&SurfaceRow]) -> Option<Vec<Corners>> {
    faces
        .iter()
        .filter(|face| face.kind == SurfaceKind::Plane)
        .map(|face| {
            let envelopes = scan.planes.envelopes.iter();
            let envelope =
                exactly_one(envelopes.filter(|envelope| envelope.surface_id == face.id))?;
            let [[ax, ay, az], [bx, by, bz]] = *envelope.corners_3d();
            Some(ordered([[ax?, ay?, az?], [bx?, by?, bz?]]))
        })
        .collect()
}

fn ordered([a, b]: Corners) -> Corners {
    let ([ax, ay, az], [bx, by, bz]) = (a, b);
    [
        [ax.min(bx), ay.min(by), az.min(bz)],
        [ax.max(bx), ay.max(by), az.max(bz)],
    ]
}

fn image(
    scan: &ContainerScan<'_>,
    source: &[&SurfaceRow],
    copy: &[&SurfaceRow],
    mirror: Mirror,
) -> Image {
    if !mirror.keeps_boxes() {
        return Image::Unproven;
    }
    let (Some(expected), Some(mut stated)) = (plane_boxes(scan, source), plane_boxes(scan, copy))
    else {
        return Image::Unproven;
    };
    let only_planes = expected.len() == source.len() && stated.len() == copy.len();
    for corners in expected {
        let corners = ordered(corners.map(|corner| mirror.image(corner)));
        let same = stated.iter().position(|other| {
            corners
                .into_iter()
                .zip(*other)
                .all(|(a, b)| points_agree_within(a, b, EPS_REFLECTION))
        });
        let Some(same) = same else {
            return Image::Contradicted;
        };
        stated.swap_remove(same);
    }
    if !stated.is_empty() {
        Image::Contradicted
    } else if only_planes {
        Image::Confirmed
    } else {
        Image::Unproven
    }
}

/// Whether a step builds geometry that a mirror can repeat.
fn builds_geometry(record: &FeatureRecord) -> bool {
    !matches!(
        record.operation,
        Operation::Sketch(_)
            | Operation::DatumPlane(_)
            | Operation::CoordinateSystem(_)
            | Operation::CurveEquation { .. }
            | Operation::Helix(_)
            | Operation::StoredGeometry
            | Operation::TreeNode(_)
    ) && !record.class.is_some_and(SchemaClass::is_reference_geometry)
}

fn profile(operation: &Operation) -> Profile {
    match operation {
        Operation::Extrude(Extrude { profile, .. })
        | Operation::Revolve(Revolve { profile, .. })
        | Operation::Wall { profile, .. } => profile.clone(),
        Operation::Fill(FillBoundary::Sketch(sketch)) => Profile::Sketch(sketch.clone()),
        _ => Profile::Unread,
    }
}

/// The rows of the matrix that moves a copy, then its origin.
fn map(copy: &FeatureCopy) -> Option<Map> {
    Some(local_system_columns(copy.transform?.get()))
}

struct Steps<'a, 'data> {
    scan: &'a ContainerScan<'data>,
    /// The record of each copied feature, or nothing where its records differ.
    copies: HashMap<u32, Option<&'a FeatureCopy>>,
    positions: HashMap<u32, Option<usize>>,
    records: &'a [FeatureRecord],
}

impl<'a, 'data> Steps<'a, 'data> {
    fn new(scan: &'a ContainerScan<'data>, records: &'a [FeatureRecord]) -> Self {
        let numbered = |record: &FeatureRecord| {
            crate::identity::numbered_identity(record.id.as_str(), "creo:model:feature#")
        };
        let mut copies = HashMap::new();
        for copy in &scan.features.copies {
            insert_consistent(&mut copies, copy.feature_id, copy);
        }
        Self {
            scan,
            copies,
            positions: unique_index(
                records
                    .iter()
                    .enumerate()
                    .filter_map(|(position, record)| Some((numbered(record)?, position))),
            ),
            records,
        }
    }

    fn position(&self, feature: u32) -> Option<usize> {
        self.positions.get(&feature).copied().flatten()
    }

    fn before(&self, feature: u32, position: usize) -> Option<&'a FeatureRecord> {
        self.position(feature)
            .filter(|found| *found < position)
            .and_then(|found| self.records.get(found))
    }

    fn faces(&self, feature: u32) -> Vec<&'a SurfaceRow> {
        let rows = &self.scan.surfaces.rows;
        rows.iter()
            .filter(|row| row.feature_id == feature)
            .collect()
    }

    /// Whether a definition of `feature` holds a copy row without a positional
    /// feature record.
    fn has_labelled_copy_row(&self, feature: u32) -> bool {
        let definitions = self.scan.features.definitions.iter();
        definitions
            .filter(|definition| definition.identity.owner_feature_id() == Some(feature))
            .flat_map(|definition| &definition.parameter_frames)
            .any(|frame| frame.owner == FeatureParameterFrameOwner::CopyTransform)
    }

    /// The map from the first feature of a chain of copies to `feature`.
    fn placement(&self, feature: u32) -> Option<Map> {
        match self.copies.get(&feature) {
            None => (!self.has_labelled_copy_row(feature)).then_some(IDENTITY),
            Some(copy) => map((*copy)?),
        }
    }

    /// The mirror step of the copy at `position` and whether its shape is
    /// assumed, nothing for a copy that is no mirror image, or the reason that
    /// keeps the step as its own operation.
    fn mirror(
        &self,
        copy: &FeatureCopy,
        record: &FeatureRecord,
        position: usize,
    ) -> Result<Option<(MirrorCopy, bool)>, &'static str> {
        let Some(source_id) = copy.source else {
            return Err("The record of this mirrored copy names no source");
        };
        let (Some(from), Some(to)) = (self.placement(source_id), map(copy)) else {
            return Err("The transform of this copy or of its source is unread");
        };
        let Some(mirror) = Mirror::between(from, to) else {
            return Ok(None);
        };
        let Some(source) = self.before(source_id, position) else {
            return Err("No step before this mirrored copy is its source");
        };
        let datums = self.scan.planes.datums.iter();
        let datum = copy
            .plane
            .and_then(|plane| exactly_one(datums.filter(|datum| datum.id == plane)));
        if datum.is_some_and(|datum| !mirror.lies_on(datum.plane())) {
            return Err("The named datum plane of this mirrored copy is not its mirror plane");
        }
        let image = image(
            self.scan,
            &self.faces(source_id),
            &self.faces(copy.feature_id),
            mirror,
        );
        if image == Image::Contradicted {
            return Err("The faces of this mirrored copy are not the image of its source");
        }
        let plane = match datum.map(datum_plane_operation) {
            Some(Operation::DatumPlane(Some(frame))) => Some(frame),
            _ => mirror.frame(),
        };
        let step = MirrorCopy {
            source: source.id.clone(),
            plane_feature: datum
                .and_then(|datum| self.before(datum.feature_id, position))
                .map(|datum| datum.id.clone()),
            plane,
            profile: profile(&record.operation),
        };
        Ok(Some((step, image == Image::Unproven)))
    }
}

/// States each step that is the mirror image of an earlier step as a mirror of
/// that step. The order of the steps must be complete.
pub(in super::super) fn state_mirror_copies(
    scan: &ContainerScan<'_>,
    source_carriers: &mut SourceUnitCarriers,
) {
    let mut mirrors = BTreeMap::new();
    let mut assumed = Vec::new();
    let mut unnamed_planes = Vec::new();
    let mut unread = BTreeMap::<&str, Vec<String>>::new();
    let mut visited = BTreeSet::new();
    let steps = Steps::new(scan, source_carriers.features());
    for copy in &scan.features.copies {
        if (copy.source.is_none() && copy.plane.is_none())
            || !visited.insert(copy.feature_id)
            || steps.faces(copy.feature_id).is_empty()
        {
            continue;
        }
        let Some(position) = steps.position(copy.feature_id) else {
            continue;
        };
        let Some(record) = steps.records.get(position) else {
            continue;
        };
        if !builds_geometry(record) {
            continue;
        }
        let mirror = match steps.copies.get(&copy.feature_id) {
            Some(Some(copy)) => steps.mirror(copy, record, position),
            _ => Err("The records of this copy disagree"),
        };
        match mirror {
            Ok(None) => {}
            Ok(Some((step, shape_assumed))) => {
                let plane_unnamed = step.plane_feature.is_none();
                let length_scale_mm = source_carriers.length_scale_mm();
                let (step, dropped) = Operation::read(Operation::MirrorCopy(step), length_scale_mm);
                if dropped.is_empty() {
                    if shape_assumed {
                        assumed.push(record.id.to_string());
                    }
                    if plane_unnamed {
                        unnamed_planes.push(record.id.to_string());
                    }
                    mirrors.insert(position, step);
                } else {
                    unread
                        .entry("The mirror plane of this copy overflows millimetres")
                        .or_default()
                        .push(record.id.to_string());
                }
            }
            Err(reason) => unread
                .entry(reason)
                .or_default()
                .push(record.id.to_string()),
        }
    }
    for note in CreoLossCode::FeatureMirrorCopyAssumed.notes_about(
        "This mirrored copy is assumed to keep the shape of its source",
        &assumed,
    ) {
        source_carriers.push_loss(note);
    }
    for note in CreoLossCode::FeatureMirrorPlaneReferenceUnread.notes_about(
        "No datum plane before this mirrored copy is its named mirror plane; its transform gives the plane",
        &unnamed_planes,
    ) {
        source_carriers.push_loss(note);
    }
    for (reason, features) in &unread {
        for note in CreoLossCode::FeatureMirrorCopyUnread.notes_about(reason, features) {
            source_carriers.push_loss(note);
        }
    }
    for (position, record) in source_carriers.features_mut().iter_mut().enumerate() {
        if let Some(step) = mirrors.remove(&position) {
            record.operation = step;
        }
    }
}

#[cfg(test)]
mod tests;
