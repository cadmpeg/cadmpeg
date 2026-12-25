// SPDX-License-Identifier: Apache-2.0
//! Hole constructions, their tangent points and face selections.

use crate::records::feature::direction_frame::DesignDirectionFrame;
use crate::records::feature::work_geometry::DesignWorkPointInput;
use crate::records::identity::{DesignSecondaryIdentity, Located};
use crate::records::mesh::DesignRelaxedGuidText;
use crate::records::references::DesignClassTag;
use crate::records::topology::entity_selection::DesignEntitySelectionFaceCandidate;
use crate::records::topology::entity_selection::SelectionSerializationForm;
use cadmpeg_ir::scalar::FiniteReal;
use serde::{Deserialize, Serialize};

cadmpeg_core::named_optional_field!(
    deserialize_curve_secondary_identity,
    u64,
    "curve_secondary_identity"
);
cadmpeg_core::named_optional_field!(
    deserialize_curve_secondary_identity_offset,
    u64,
    "curve_secondary_identity_offset"
);
cadmpeg_core::named_optional_field!(
    deserialize_face_selection,
    DesignHoleFaceSelection,
    "face_selection"
);
cadmpeg_core::named_optional_field!(
    deserialize_plane_selection,
    DesignHoleFaceSelection,
    "plane_selection"
);
cadmpeg_core::named_optional_field!(deserialize_secondary_identity, u64, "secondary_identity");
cadmpeg_core::named_optional_field!(
    deserialize_placement_face,
    DesignPlacementFace,
    "placement_face"
);
cadmpeg_core::named_optional_field!(
    deserialize_secondary_identity_offset,
    u64,
    "secondary_identity_offset"
);
cadmpeg_core::named_optional_field!(
    deserialize_tangent_point_data,
    [FiniteReal; 3],
    "tangent_point_data"
);
cadmpeg_core::named_optional_field!(
    deserialize_tangent_point_data_offset,
    u64,
    "tangent_point_data_offset"
);
cadmpeg_core::named_optional_field!(
    deserialize_tangent_point_data_prefix,
    u8,
    "tangent_point_data_prefix"
);
cadmpeg_core::named_optional_field!(deserialize_extent_control, u8, "extent_control");
cadmpeg_core::named_optional_field!(
    deserialize_vertex_input,
    DesignWorkPointInput,
    "vertex_input"
);
cadmpeg_core::named_optional_field!(deserialize_location_plane, DesignHolePlane, "plane");
cadmpeg_core::named_optional_field!(deserialize_location_edge, DesignHoleEdge, "edge");
cadmpeg_core::named_optional_field!(deserialize_edge_fraction, Located<FiniteReal>, "fraction");
cadmpeg_core::named_optional_field!(
    deserialize_extent_leading_word,
    Located<u32>,
    "leading_word"
);
cadmpeg_core::named_optional_field!(
    deserialize_saved_non_distance_depth,
    Located<FiniteReal>,
    "saved_non_distance_depth"
);
cadmpeg_core::named_optional_field!(
    deserialize_direction_control,
    Located<u8>,
    "direction_control"
);
cadmpeg_core::named_optional_field!(deserialize_standard, DesignHoleStandard, "standard");
cadmpeg_core::named_optional_field!(deserialize_hole_type, Located<u32>, "hole_type");

/// Standard sizing names that a type-version-5 or -7 Hole stores after its
/// extent controls when its standard flag is `1`, in source order.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct DesignHoleStandard {
    /// Byte offset of the first name's length word.
    pub(crate) offset: u64,
    pub(crate) standard: String,
    pub(crate) fit: String,
    pub(crate) size: String,
    pub(crate) fastener: String,
}

pub(crate) fn valid_hole_extent_control(control: u8) -> bool {
    matches!(control, 0 | 1)
}

pub(crate) fn valid_hole_direction_control(control: u8) -> bool {
    matches!(control, 0 | 1)
}

/// Hole type word after the standard sizing names: `0` simple, `1`
/// counterbore, `2` countersink.
pub(crate) fn valid_hole_type(hole_type: u32) -> bool {
    matches!(hole_type, 0..=2)
}

/// Carrier `refType` of a Hole placed by its sketch-point records.
const HOLE_CARRIER_SKETCH_POINTS: u32 = 13;
/// Carrier `refType` of a Hole placed at one point on its support face.
const HOLE_CARRIER_FACE_POINT: u32 = 19;
/// Carrier `refType` of a Hole placed at one point on a construction plane.
const HOLE_CARRIER_PLANE_POINT: u32 = 14;
/// Point-data `refType` of a sketch-point record.
const POINT_DATA_SKETCH_POINT: u32 = 10;
/// Point-data `refType` of a point on a construction plane.
const POINT_DATA_PLANE_POINT: u32 = 12;
/// Point-data `refType` of a point on a face or reconstructed plane.
const POINT_DATA_HOST_POINT: u32 = 17;
/// Point-data `refType` of the center of a circular edge.
pub(crate) const POINT_DATA_EDGE_CENTER: u32 = 5;
/// Point-data `refType` of a point at a fraction of an edge.
pub(crate) const POINT_DATA_EDGE_POINT: u32 = 11;
/// Accepted difference, in source centimetres, between a carrier position and
/// the value that the placement form requires.
const EPS_HOLE_CARRIER_POSITION_CM: f64 = 1.0e-9;
/// Accepted difference between a unit plane axis length, an axis dot product,
/// or a direction alignment and its exact value.
const EPS_HOLE_PLANE_FRAME: f64 = 1.0e-9;

fn hole_position_matches(left: &[FiniteReal; 3], right: &[f64; 3]) -> bool {
    left.iter()
        .zip(right)
        .all(|(left, right)| (left.get() - right).abs() <= EPS_HOLE_CARRIER_POSITION_CM)
}

/// One point-data record that a `Hole` scope references.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct DesignHoleLocation {
    /// Point-data record referenced by the Hole scope.
    pub(crate) record_index: u32,
    /// Stored point coordinates in centimetres.
    pub(crate) position: [FiniteReal; 3],
    /// Byte offset of the first position coordinate.
    pub(crate) position_offset: u64,
    /// The frame of `position` and `plane`.
    #[serde(default, skip_serializing_if = "crate::history_records::is_default")]
    pub(crate) frame: DesignDirectionFrame,
    /// `refType` of the point-data record.
    pub(crate) reference_type: u32,
    /// Sole input reference of a vertex-rule (`refType` 10) record.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_vertex_input"
    )]
    pub(crate) vertex_input: Option<DesignWorkPointInput>,
    /// Reconstructed construction plane that the sole input of a
    /// `refType` 17 record selects.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_location_plane"
    )]
    pub(crate) plane: Option<DesignHolePlane>,
    /// Edge that the sole input of a `refType` 5 or 11 record selects.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_location_edge"
    )]
    pub(crate) edge: Option<DesignHoleEdge>,
}

/// A stored point and its frame.
type StoredEntry<'a> = (&'a [FiniteReal; 3], &'a DesignDirectionFrame);

impl DesignHoleLocation {
    fn stored_entry(&self) -> StoredEntry<'_> {
        (&self.position, &self.frame)
    }

    /// The stored point in the frame of the component that owns the Hole.
    fn own_point(&self) -> Option<[f64; 3]> {
        Some(self.frame.point(self.position)?.map(FiniteReal::get))
    }
}

/// Edge that a Hole point record places its point on, or at the center of.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct DesignHoleEdge {
    /// Edge selection record that the point record references.
    pub(crate) record_index: u32,
    /// Place of a `refType` 11 point on the edge: `0` at its start and `1` at
    /// its end.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_edge_fraction"
    )]
    pub(crate) fraction: Option<Located<FiniteReal>>,
}

/// Frame of a reconstructed construction plane that a Hole point record
/// selects through a direct persistent selection.
///
/// The plane normal is `u_axis × v_axis`. Coordinates are source centimetres.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct DesignHolePlane {
    /// Direct persistent selection record that the point record references.
    pub(crate) selection_record_index: u32,
    /// Plane record that the selection owns.
    pub(crate) record_index: u32,
    /// Plane origin in centimetres, in the frame of its point record.
    pub(crate) origin: [FiniteReal; 3],
    /// Byte offset of the first origin coordinate. The in-plane axes follow it.
    pub(crate) origin_offset: u64,
    /// Unit in-plane u axis in the frame of its point record.
    pub(crate) u_axis: [FiniteReal; 3],
    /// Unit in-plane v axis in the frame of its point record.
    pub(crate) v_axis: [FiniteReal; 3],
}

impl DesignHolePlane {
    /// Unit plane normal `u × v`, when the axes form an orthonormal frame.
    fn normal(&self) -> Option<[FiniteReal; 3]> {
        let u = self.u_axis.map(FiniteReal::get);
        let v = self.v_axis.map(FiniteReal::get);
        let dot = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
        let orthonormal = (dot(u, u) - 1.0).abs() <= EPS_HOLE_PLANE_FRAME
            && (dot(v, v) - 1.0).abs() <= EPS_HOLE_PLANE_FRAME
            && dot(u, v).abs() <= EPS_HOLE_PLANE_FRAME;
        if !orthonormal {
            return None;
        }
        Some([
            FiniteReal::new(u[1] * v[2] - u[2] * v[1])?,
            FiniteReal::new(u[2] * v[0] - u[0] * v[2])?,
            FiniteReal::new(u[0] * v[1] - u[1] * v[0])?,
        ])
    }

    /// Whether the stored point of `location` lies on the plane and `direction`,
    /// in the frame of the Hole, is parallel to the normal of the plane.
    fn places(&self, location: &DesignHoleLocation, direction: &[FiniteReal; 3]) -> bool {
        let Some(normal) = self.normal() else {
            return false;
        };
        let Some(own_normal) = location.frame.vector(normal) else {
            return false;
        };
        let distance: f64 = (0..3)
            .map(|axis| {
                (location.position[axis].get() - self.origin[axis].get()) * normal[axis].get()
            })
            .sum();
        let alignment: f64 = (0..3)
            .map(|axis| direction[axis].get() * own_normal[axis].get())
            .sum();
        distance.abs() <= EPS_HOLE_CARRIER_POSITION_CM
            && (alignment.abs() - 1.0).abs() <= EPS_HOLE_PLANE_FRAME
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(try_from = "DesignHoleExtentWire")]
pub(crate) struct DesignHoleExtent {
    /// Located u32 word before the extent controls in type versions 5 and 7.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) leading_word: Option<Located<u32>>,
    /// Extent control; type version 3 stores none.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) extent_control: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) saved_non_distance_depth: Option<Located<FiniteReal>>,
    /// Located control of type versions 5 and 7: `0` travels against the
    /// carrier normal and `1` travels along it.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) direction_control: Option<Located<u8>>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) standard: Option<DesignHoleStandard>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub(crate) hole_type: Option<Located<u32>>,
}

#[derive(Deserialize)]
struct DesignHoleExtentWire {
    #[serde(default, deserialize_with = "deserialize_extent_leading_word")]
    leading_word: Option<Located<u32>>,
    #[serde(default, deserialize_with = "deserialize_extent_control")]
    extent_control: Option<u8>,
    #[serde(default, deserialize_with = "deserialize_saved_non_distance_depth")]
    saved_non_distance_depth: Option<Located<FiniteReal>>,
    #[serde(default, deserialize_with = "deserialize_direction_control")]
    direction_control: Option<Located<u8>>,
    #[serde(default, deserialize_with = "deserialize_standard")]
    standard: Option<DesignHoleStandard>,
    #[serde(default, deserialize_with = "deserialize_hole_type")]
    hole_type: Option<Located<u32>>,
}

impl TryFrom<DesignHoleExtentWire> for DesignHoleExtent {
    type Error = &'static str;

    fn try_from(wire: DesignHoleExtentWire) -> Result<Self, Self::Error> {
        if wire
            .extent_control
            .is_some_and(|control| !valid_hole_extent_control(control))
        {
            return Err("invalid Hole extent control");
        }
        if wire
            .direction_control
            .is_some_and(|control| !valid_hole_direction_control(control.value))
        {
            return Err("invalid Hole direction control");
        }
        if wire
            .hole_type
            .as_ref()
            .is_some_and(|hole_type| !valid_hole_type(hole_type.value))
        {
            return Err("invalid Hole type");
        }
        Ok(Self {
            leading_word: wire.leading_word,
            extent_control: wire.extent_control,
            saved_non_distance_depth: wire.saved_non_distance_depth,
            direction_control: wire.direction_control,
            standard: wire.standard,
            hole_type: wire.hole_type,
        })
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct DesignHoleScope {
    pub(crate) point: Option<DesignHoleConstruction>,
    pub(crate) extent: Option<DesignHoleExtent>,
}

/// Tangent-point payload of a Hole point carrier.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct DesignHoleTangentPoint {
    pub(crate) prefix: Option<u8>,
    pub(crate) data: Located<[FiniteReal; 3]>,
}

/// Exact point-and-direction construction carried by a `Hole` scope.
///
/// The native point carrier stores the coordinates in centimetres and the
/// direction as a unit vector, both in its own frame. The remaining fields preserve
/// the carrier's base-level evidence so later Hole forms can bind their input
/// records without reparsing the byte stream.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(try_from = "DesignHoleConstructionWire")]
pub(crate) struct DesignHoleConstruction {
    /// Point-data record selected by the Hole scope.
    pub(crate) point_record_index: u32,
    /// Byte offset of the point-data record header.
    pub(crate) point_record_byte_offset: u64,
    /// Stored carrier position in centimetres.
    pub(crate) position: [FiniteReal; 3],
    /// Byte offset of the first position coordinate.
    pub(crate) position_offset: u64,
    /// Stored carrier normal.
    pub(crate) direction: [FiniteReal; 3],
    /// Byte offset of the first direction component.
    pub(crate) direction_offset: u64,
    /// The frame of `position` and `direction`.
    pub(crate) frame: DesignDirectionFrame,
    /// Two point-construction parameters carried by the point-data base level.
    pub(crate) point_parameters: [FiniteReal; 2],
    /// Byte offsets of the two point-construction parameters.
    pub(crate) point_parameter_offsets: [u64; 2],
    /// `refType` construction rule carried by the point-data record.
    pub(crate) reference_type: u32,
    /// Byte offset of `reference_type`.
    pub(crate) reference_type_offset: u64,
    /// Version-four tangent-point data with its prefix and source location.
    pub(crate) tangent_point_data: Option<DesignHoleTangentPoint>,
    /// Located targets of the counted input-reference run.
    pub(crate) input_records: Vec<Located<u32>>,
    /// Direct persistent face selection carried by the Hole scope.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) face_selection: Option<DesignHoleFaceSelection>,
    /// Direct persistent selection that the one input of a plane-point
    /// carrier names.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) plane_selection: Option<DesignHoleFaceSelection>,
    /// Point-data records of the Hole scope, in reference order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) locations: Vec<DesignHoleLocation>,
}

impl DesignHoleConstruction {
    /// Entry point of each placed Hole, in centimetres in the frame of the
    /// component that owns the Hole. `None` when the carrier and its point-data
    /// records do not form an admitted placement.
    pub(crate) fn entry_points(&self) -> Option<Vec<[FiniteReal; 3]>> {
        self.stored_entries()?
            .into_iter()
            .map(|(stored, frame)| frame.point(*stored))
            .collect()
    }

    /// The frames of the stored numbers that give the entry points.
    pub(crate) fn entry_frames(&self) -> Vec<&DesignDirectionFrame> {
        self.stored_entries()
            .unwrap_or_default()
            .into_iter()
            .map(|(_, frame)| frame)
            .collect()
    }

    /// The frame of the point record whose point places the Hole because it lies
    /// on the reconstructed plane that the record names.
    pub(crate) fn plane_frame(&self) -> Option<&DesignDirectionFrame> {
        let [location] = self.locations.as_slice() else {
            return None;
        };
        let entries = self.stored_entries()?;
        let [(point, frame)] = entries.as_slice() else {
            return None;
        };
        (location.plane.is_some() && std::ptr::eq(*point, std::ptr::from_ref(&location.position)))
            .then_some(*frame)
    }

    /// The stored point of each placed Hole, with its frame.
    fn stored_entries(&self) -> Option<Vec<StoredEntry<'_>>> {
        if self.locations.is_empty() {
            return None;
        }
        match self.reference_type {
            HOLE_CARRIER_SKETCH_POINTS => (hole_position_matches(&self.position, &[0.0; 3])
                && self
                    .locations
                    .iter()
                    .all(|location| location.reference_type == POINT_DATA_SKETCH_POINT))
            .then(|| {
                self.locations
                    .iter()
                    .map(DesignHoleLocation::stored_entry)
                    .collect()
            }),
            HOLE_CARRIER_FACE_POINT => {
                let own = self
                    .locations
                    .iter()
                    .map(|location| location.frame.point(location.position))
                    .collect::<Option<Vec<_>>>()?;
                let all_at = |point: &[FiniteReal; 3]| {
                    own.iter()
                        .all(|other| hole_position_matches(point, &other.map(FiniteReal::get)))
                };
                if all_at(&self.frame.point(self.position)?) {
                    return Some(vec![(&self.position, &self.frame)]);
                }
                // A point record on a reconstructed plane places the Hole at its
                // own point; the carrier position is not that point.
                if let [location] = self.locations.as_slice() {
                    let direction = self.frame.vector(self.direction)?;
                    if location.reference_type == POINT_DATA_HOST_POINT
                        && location
                            .plane
                            .as_ref()
                            .is_some_and(|plane| plane.places(location, &direction))
                    {
                        return Some(vec![location.stored_entry()]);
                    }
                }
                // Records that name no plane and lie at one point, one of
                // them a face point, place the Hole at that point.
                if self
                    .locations
                    .iter()
                    .any(|location| location.reference_type == POINT_DATA_HOST_POINT)
                    && self
                        .locations
                        .iter()
                        .all(|location| location.plane.is_none())
                    && all_at(own.first()?)
                {
                    return Some(vec![self.locations.first()?.stored_entry()]);
                }
                self.centered_on_edge_axis()
                    .then_some(vec![(&self.position, &self.frame)])
            }
            HOLE_CARRIER_PLANE_POINT => match self.locations.as_slice() {
                [location]
                    if hole_position_matches(&self.position, &[0.0; 3])
                        && location.reference_type == POINT_DATA_PLANE_POINT =>
                {
                    Some(vec![location.stored_entry()])
                }
                _ => None,
            },
            _ => None,
        }
    }

    /// Whether face points and edge centers place the Hole at the carrier
    /// position: the face points lie in the plane through that position across
    /// the carrier normal, and the edge centers on the line along the normal.
    fn centered_on_edge_axis(&self) -> bool {
        let (Some(origin), Some(normal)) = (self.frame.point(self.position), self.normal()) else {
            return false;
        };
        let origin = origin.map(FiniteReal::get);
        let lies = |location: &DesignHoleLocation| {
            let Some(point) = location.own_point() else {
                return false;
            };
            let offset: [f64; 3] = std::array::from_fn(|axis| point[axis] - origin[axis]);
            let along: f64 = (0..3).map(|axis| offset[axis] * normal[axis]).sum();
            match location.reference_type {
                POINT_DATA_HOST_POINT => {
                    location.plane.is_none() && along.abs() <= EPS_HOLE_CARRIER_POSITION_CM
                }
                POINT_DATA_EDGE_CENTER => (0..3).all(|axis| {
                    (offset[axis] - along * normal[axis]).abs() <= EPS_HOLE_CARRIER_POSITION_CM
                }),
                _ => false,
            }
        };
        let holds = |reference_type: u32| {
            self.locations
                .iter()
                .any(|location| location.reference_type == reference_type)
        };
        holds(POINT_DATA_HOST_POINT)
            && holds(POINT_DATA_EDGE_CENTER)
            && self.locations.iter().all(lies)
    }

    /// Whether the point of `location` is an entry point of the Hole.
    pub(crate) fn enters_at(&self, location: &DesignHoleLocation) -> bool {
        let (Some(entries), Some(point)) = (self.entry_points(), location.own_point()) else {
            return false;
        };
        entries
            .iter()
            .any(|entry| hole_position_matches(entry, &point))
    }

    /// Whether the carrier states that sketch-point records place the Hole.
    pub(crate) fn placed_by_sketch_points(&self) -> bool {
        self.reference_type == HOLE_CARRIER_SKETCH_POINTS
    }

    pub(crate) fn placed_at_face_point(&self) -> bool {
        self.reference_type == HOLE_CARRIER_FACE_POINT
    }

    /// Whether the carrier places the Hole at a point on a construction plane.
    pub(crate) fn placed_on_plane(&self) -> bool {
        self.reference_type == HOLE_CARRIER_PLANE_POINT
    }

    /// Carrier normal in the frame of the component that owns the Hole.
    pub(crate) fn normal(&self) -> Option<[f64; 3]> {
        Some(self.frame.vector(self.direction)?.map(FiniteReal::get))
    }

    /// Drilling vector under the scope's direction control, in the frame of
    /// the component that owns the Hole.
    pub(crate) fn drilling_direction(&self, direction_control: u8) -> Option<[f64; 3]> {
        match direction_control {
            0 => Some(self.normal()?.map(|component| -component)),
            1 => self.normal(),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct DesignHoleConstructionWire {
    /// Point-data record selected by the Hole scope.
    point_record_index: u32,
    /// Byte offset of the point-data record header.
    point_record_byte_offset: u64,
    /// Stored carrier position in centimetres.
    position: [FiniteReal; 3],
    /// Byte offset of the first position coordinate.
    position_offset: u64,
    /// Stored carrier normal.
    direction: [FiniteReal; 3],
    /// Byte offset of the first direction component.
    direction_offset: u64,
    /// The frame of `position` and `direction`.
    #[serde(default, skip_serializing_if = "crate::history_records::is_default")]
    frame: DesignDirectionFrame,
    /// Two point-construction parameters carried by the point-data base level.
    point_parameters: [FiniteReal; 2],
    /// Byte offsets of the two point-construction parameters.
    point_parameter_offsets: [u64; 2],
    /// `refType` construction rule carried by the point-data record.
    reference_type: u32,
    /// Byte offset of `reference_type`.
    reference_type_offset: u64,
    /// Tangent-point data carried by the version-four point-data base level.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_tangent_point_data"
    )]
    tangent_point_data: Option<[FiniteReal; 3]>,
    /// Serialized byte immediately before the version-four tangent-point data.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_tangent_point_data_prefix"
    )]
    tangent_point_data_prefix: Option<u8>,
    /// Byte offset of the first version-four tangent-point component.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_tangent_point_data_offset"
    )]
    tangent_point_data_offset: Option<u64>,
    /// Record indices of the counted input-reference run.
    input_record_indices: Vec<u32>,
    /// Byte offsets of the input-reference targets.
    input_record_offsets: Vec<u64>,
    /// Direct persistent face selection carried by the Hole scope.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_face_selection"
    )]
    face_selection: Option<DesignHoleFaceSelection>,
    /// Direct persistent selection that the one input of a plane-point
    /// carrier names.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_plane_selection"
    )]
    plane_selection: Option<DesignHoleFaceSelection>,
    /// Point-data records of the Hole scope, in reference order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    locations: Vec<DesignHoleLocation>,
}

impl TryFrom<DesignHoleConstructionWire> for DesignHoleConstruction {
    type Error = String;
    fn try_from(wire: DesignHoleConstructionWire) -> Result<Self, Self::Error> {
        if wire.input_record_indices.len() != wire.input_record_offsets.len() {
            return Err(
                "input_record_indices and input_record_offsets must have equal lengths".into(),
            );
        }
        if wire.plane_selection.as_ref().is_some_and(|selection| {
            wire.reference_type != HOLE_CARRIER_PLANE_POINT
                || wire.input_record_indices != [selection.record_index]
        }) {
            return Err(
                "plane_selection requires a plane-point carrier whose one input names it".into(),
            );
        }
        Ok(Self {
            point_record_index: wire.point_record_index,
            point_record_byte_offset: wire.point_record_byte_offset,
            position: wire.position,
            position_offset: wire.position_offset,
            direction: wire.direction,
            direction_offset: wire.direction_offset,
            frame: wire.frame,
            point_parameters: wire.point_parameters,
            point_parameter_offsets: wire.point_parameter_offsets,
            reference_type: wire.reference_type,
            reference_type_offset: wire.reference_type_offset,
            tangent_point_data: match (wire.tangent_point_data, wire.tangent_point_data_prefix, wire.tangent_point_data_offset) {
                (None, None, None) => None,
                (Some(value), prefix, Some(offset)) => Some(DesignHoleTangentPoint { prefix, data: Located { value, offset } }),
                _ => return Err("tangent_point_data and tangent_point_data_offset must occur together; tangent_point_data_prefix requires both".into()),
            },
            input_records: wire.input_record_indices.into_iter().zip(wire.input_record_offsets).map(|(value, offset)| Located { value, offset }).collect(),
            face_selection: wire.face_selection,
            plane_selection: wire.plane_selection,
            locations: wire.locations,
        })
    }
}

struct InputRecordIndices<'a>(&'a [Located<u32>]);

impl Serialize for InputRecordIndices<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_seq(self.0.iter().map(|record| &record.value))
    }
}

struct InputRecordOffsets<'a>(&'a [Located<u32>]);

impl Serialize for InputRecordOffsets<'_> {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_seq(self.0.iter().map(|record| &record.offset))
    }
}

#[derive(Serialize)]
struct HoleConstructionView<'a> {
    point_record_index: u32,
    point_record_byte_offset: u64,
    position: &'a [FiniteReal; 3],
    position_offset: u64,
    direction: &'a [FiniteReal; 3],
    direction_offset: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    frame: Option<&'a DesignDirectionFrame>,
    point_parameters: &'a [FiniteReal; 2],
    point_parameter_offsets: &'a [u64; 2],
    reference_type: u32,
    reference_type_offset: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    tangent_point_data: Option<&'a [FiniteReal; 3]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    tangent_point_data_prefix: Option<u8>,
    #[serde(skip_serializing_if = "Option::is_none")]
    tangent_point_data_offset: Option<u64>,
    input_record_indices: InputRecordIndices<'a>,
    input_record_offsets: InputRecordOffsets<'a>,
    #[serde(skip_serializing_if = "Option::is_none")]
    face_selection: Option<&'a DesignHoleFaceSelection>,
    #[serde(skip_serializing_if = "Option::is_none")]
    plane_selection: Option<&'a DesignHoleFaceSelection>,
    #[serde(skip_serializing_if = "<[DesignHoleLocation]>::is_empty")]
    locations: &'a [DesignHoleLocation],
}

impl Serialize for DesignHoleConstruction {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let tangent = self.tangent_point_data.as_ref();
        HoleConstructionView {
            point_record_index: self.point_record_index,
            point_record_byte_offset: self.point_record_byte_offset,
            position: &self.position,
            position_offset: self.position_offset,
            direction: &self.direction,
            direction_offset: self.direction_offset,
            frame: (self.frame != DesignDirectionFrame::Owner).then_some(&self.frame),
            point_parameters: &self.point_parameters,
            point_parameter_offsets: &self.point_parameter_offsets,
            reference_type: self.reference_type,
            reference_type_offset: self.reference_type_offset,
            tangent_point_data: tangent.map(|value| &value.data.value),
            tangent_point_data_prefix: tangent.and_then(|value| value.prefix),
            tangent_point_data_offset: tangent.map(|value| value.data.offset),
            input_record_indices: InputRecordIndices(&self.input_records),
            input_record_offsets: InputRecordOffsets(&self.input_records),
            face_selection: self.face_selection.as_ref(),
            plane_selection: self.plane_selection.as_ref(),
            locations: &self.locations,
        }
        .serialize(serializer)
    }
}

/// Direct persistent face selection carried by a `Hole` scope.
///
/// Hole selections are scope references rather than construction-group
/// members. Their envelope is the same persistent entity-selection grammar
/// used by grouped operands, but the scope owns the selection directly.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(try_from = "DesignHoleFaceSelectionWire")]
pub(crate) struct DesignHoleFaceSelection {
    /// Indexed record carrying the persistent selection envelope.
    pub(crate) record_index: u32,
    /// Byte offset of the selection envelope header.
    pub(crate) byte_offset: u64,
    /// Source per-file dynamic primary class tag.
    pub(crate) class_tag: DesignClassTag,
    /// Asset UUID qualifying the selection namespace.
    pub(crate) asset_id: DesignRelaxedGuidText,
    /// Byte offset of the asset identifier's UTF-16LE code units.
    pub(crate) asset_id_offset: u64,
    /// UUID of the selection context.
    pub(crate) context_id: DesignRelaxedGuidText,
    /// Byte offset of the context UUID's UTF-16LE code units.
    pub(crate) context_id_offset: u64,
    pub(crate) serialization_form: SelectionSerializationForm,
    /// Nested indexed record carrying the persistent identity.
    pub(crate) identity_record_index: u32,
    /// Byte offset of the nested identity record.
    pub(crate) identity_record_offset: u64,
    /// Primary persistent identity of the selected face.
    pub(crate) primary_identity: u64,
    /// Byte offset of the primary persistent identity.
    pub(crate) primary_identity_offset: u64,
    /// Secondary identity and any dependent curve identity, with their source locations.
    pub(crate) secondary: Option<DesignSecondaryIdentity<Located<u64>>>,
    /// History-qualified face proofs for the primary identity.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) historical_face_candidates: Vec<DesignEntitySelectionFaceCandidate>,
    /// Face of the state before the Hole that its stored placement selects where
    /// the primary identity binds no face.
    pub(crate) placement_face: Option<DesignPlacementFace>,
    /// Indexed record immediately following the selection envelope.
    pub(crate) next_record_index: u32,
    /// Byte offset of the following indexed record.
    pub(crate) next_byte_offset: u64,
}

/// The face of the state before a Hole that its stored placement selects.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct DesignPlacementFace {
    pub(crate) slot: i64,
    /// Whether the transition that drills the Hole states the face as its
    /// support: it bores every hole of the Hole into the face.
    pub(crate) drilled: bool,
}

impl DesignHoleFaceSelection {
    /// The face slot that the selection names in the state before its Hole of
    /// the history `history_id`: the one face that every identity proof of that
    /// history gives, else the face that the stored placement selects. The flag
    /// is set for a placement face that the transition of the Hole does not
    /// state.
    pub(crate) fn input_face_slot(
        &self,
        history_id: Option<&str>,
        previous_state_id: Option<i64>,
    ) -> Option<(i64, bool)> {
        let mut proven = self
            .historical_face_candidates
            .iter()
            .filter(|candidate| history_id.is_none_or(|id| candidate.history_id == id))
            .filter(|candidate| {
                previous_state_id.is_some_and(|id| candidate.historical.state_ids.contains(&id))
            })
            .map(|candidate| candidate.face_slot);
        match proven.next() {
            Some(first) => proven.all(|slot| slot == first).then_some((first, false)),
            None => self
                .placement_face
                .map(|placed| (placed.slot, !placed.drilled)),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct DesignHoleFaceSelectionWire {
    /// Indexed record carrying the persistent selection envelope.
    record_index: u32,
    /// Byte offset of the selection envelope header.
    byte_offset: u64,
    /// Source per-file dynamic primary class tag.
    class_tag: String,
    /// Asset UUID qualifying the selection namespace.
    asset_id: DesignRelaxedGuidText,
    /// Byte offset of the asset identifier's UTF-16LE code units.
    asset_id_offset: u64,
    /// UUID of the selection context.
    context_id: DesignRelaxedGuidText,
    /// Byte offset of the context UUID's UTF-16LE code units.
    context_id_offset: u64,
    #[serde(default, skip_serializing_if = "crate::history_records::is_default")]
    serialization_form: SelectionSerializationForm,
    /// Nested indexed record carrying the persistent identity.
    identity_record_index: u32,
    /// Byte offset of the nested identity record.
    identity_record_offset: u64,
    /// Primary persistent identity of the selected face.
    primary_identity: u64,
    /// Byte offset of the primary persistent identity.
    primary_identity_offset: u64,
    /// Optional secondary persistent identity.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_secondary_identity"
    )]
    secondary_identity: Option<u64>,
    /// Byte offset of the optional secondary persistent identity.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_secondary_identity_offset"
    )]
    secondary_identity_offset: Option<u64>,
    /// Optional secondary identity of a selected Sketch curve.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_curve_secondary_identity"
    )]
    curve_secondary_identity: Option<u64>,
    /// Byte offset of the optional Sketch-curve secondary identity.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_curve_secondary_identity_offset"
    )]
    curve_secondary_identity_offset: Option<u64>,
    /// History-qualified face proofs for the primary identity.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    historical_face_candidates: Vec<DesignEntitySelectionFaceCandidate>,
    /// Face slot that the stored placement selects where the identity binds no face.
    #[serde(
        default,
        skip_serializing_if = "Option::is_none",
        deserialize_with = "deserialize_placement_face"
    )]
    placement_face: Option<DesignPlacementFace>,
    /// Indexed record immediately following the selection envelope.
    next_record_index: u32,
    /// Byte offset of the following indexed record.
    next_byte_offset: u64,
}

impl TryFrom<DesignHoleFaceSelectionWire> for DesignHoleFaceSelection {
    type Error = String;
    fn try_from(wire: DesignHoleFaceSelectionWire) -> Result<Self, Self::Error> {
        Ok(Self {
            record_index: wire.record_index,
            byte_offset: wire.byte_offset,
            class_tag: wire.class_tag.try_into()?,
            asset_id: wire.asset_id,
            asset_id_offset: wire.asset_id_offset,
            context_id: wire.context_id,
            context_id_offset: wire.context_id_offset,
            serialization_form: wire.serialization_form,
            identity_record_index: wire.identity_record_index,
            identity_record_offset: wire.identity_record_offset,
            primary_identity: wire.primary_identity,
            primary_identity_offset: wire.primary_identity_offset,
            secondary: DesignSecondaryIdentity::from_wire(
                Located::from_wire(
                    wire.secondary_identity,
                    wire.secondary_identity_offset,
                    "secondary_identity",
                )?,
                Located::from_wire(
                    wire.curve_secondary_identity,
                    wire.curve_secondary_identity_offset,
                    "curve_secondary_identity",
                )?,
            )?,
            historical_face_candidates: wire.historical_face_candidates,
            placement_face: wire.placement_face,
            next_record_index: wire.next_record_index,
            next_byte_offset: wire.next_byte_offset,
        })
    }
}

#[derive(Serialize)]
struct HoleFaceSelectionView<'a> {
    record_index: u32,
    byte_offset: u64,
    class_tag: &'a str,
    asset_id: &'a DesignRelaxedGuidText,
    asset_id_offset: u64,
    context_id: &'a DesignRelaxedGuidText,
    context_id_offset: u64,
    #[serde(skip_serializing_if = "crate::history_records::is_default")]
    serialization_form: SelectionSerializationForm,
    identity_record_index: u32,
    identity_record_offset: u64,
    primary_identity: u64,
    primary_identity_offset: u64,
    #[serde(skip_serializing_if = "Option::is_none")]
    secondary_identity: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    secondary_identity_offset: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    curve_secondary_identity: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    curve_secondary_identity_offset: Option<u64>,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    historical_face_candidates: &'a Vec<DesignEntitySelectionFaceCandidate>,
    #[serde(skip_serializing_if = "Option::is_none")]
    placement_face: Option<DesignPlacementFace>,
    next_record_index: u32,
    next_byte_offset: u64,
}

impl Serialize for DesignHoleFaceSelection {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        let secondary = self.secondary;
        let curve = secondary.and_then(|value| value.curve_identity);
        HoleFaceSelectionView {
            record_index: self.record_index,
            byte_offset: self.byte_offset,
            class_tag: self.class_tag.as_str(),
            asset_id: &self.asset_id,
            asset_id_offset: self.asset_id_offset,
            context_id: &self.context_id,
            context_id_offset: self.context_id_offset,
            serialization_form: self.serialization_form,
            identity_record_index: self.identity_record_index,
            identity_record_offset: self.identity_record_offset,
            primary_identity: self.primary_identity,
            primary_identity_offset: self.primary_identity_offset,
            secondary_identity: secondary.map(|value| value.identity.value),
            secondary_identity_offset: secondary.map(|value| value.identity.offset),
            curve_secondary_identity: curve.map(|value| value.value),
            curve_secondary_identity_offset: curve.map(|value| value.offset),
            historical_face_candidates: &self.historical_face_candidates,
            placement_face: self.placement_face,
            next_record_index: self.next_record_index,
            next_byte_offset: self.next_byte_offset,
        }
        .serialize(serializer)
    }
}

#[cfg(test)]
mod tests {
    use super::{DesignHoleConstruction, DesignHoleFaceSelection};
    use cadmpeg_core::serde_erase::json;
    use cadmpeg_test_support::native_serialization::assert_native_limit;

    #[test]
    fn hole_extent_round_trip_checks_control() {
        for control in [0, 1] {
            let value = cadmpeg_core::json!({"extent_control": control, "saved_non_distance_depth": {"value": 1.0, "offset": 5}});
            let extent: super::DesignHoleExtent = json::from_value(value.clone()).unwrap();
            assert_eq!(json::to_value(extent).unwrap(), value);
        }
        let directed = cadmpeg_core::json!({
            "extent_control": 0, "direction_control": {"value": 1, "offset": 7}
        });
        let extent: super::DesignHoleExtent = json::from_value(directed.clone()).unwrap();
        assert_eq!(json::to_value(extent).unwrap(), directed);
        assert!(json::from_value::<super::DesignHoleExtent>(
            cadmpeg_core::json!({"direction_control": {"value": 2, "offset": 7}})
        )
        .is_err());
        assert!(json::from_value::<super::DesignHoleExtent>(
            cadmpeg_core::json!({"direction_control": null})
        )
        .is_err());
        let worded =
            cadmpeg_core::json!({"leading_word": {"value": 2, "offset": 3}, "extent_control": 0});
        let extent: super::DesignHoleExtent = json::from_value(worded.clone()).unwrap();
        assert_eq!(json::to_value(extent).unwrap(), worded);
        assert!(json::from_value::<super::DesignHoleExtent>(
            cadmpeg_core::json!({"leading_word": null, "extent_control": 0})
        )
        .is_err());
        let bare = cadmpeg_core::json!({});
        let extent: super::DesignHoleExtent = json::from_value(bare.clone()).unwrap();
        assert_eq!(extent.extent_control, None);
        assert_eq!(json::to_value(extent).unwrap(), bare);
        assert!(json::from_value::<super::DesignHoleExtent>(
            cadmpeg_core::json!({"extent_control": null})
        )
        .is_err());
        assert!(json::from_value::<super::DesignHoleExtent>(
            cadmpeg_core::json!({"extent_control": 2})
        )
        .is_err());
        assert!(json::from_value::<super::DesignHoleExtent>(
            cadmpeg_core::json!({"extent_control": 1, "saved_non_distance_depth": null})
        )
        .is_err());
    }

    fn carrier(
        reference_type: u32,
        position: [f64; 3],
        locations: &[(u32, [f64; 3])],
    ) -> DesignHoleConstruction {
        let locations: Vec<_> = locations
            .iter()
            .enumerate()
            .map(|(index, (reference_type, position))| {
                cadmpeg_core::json!({
                    "record_index": index, "position": position,
                    "position_offset": index, "reference_type": reference_type
                })
            })
            .collect();
        json::from_value(cadmpeg_core::json!({
            "point_record_index": 1, "point_record_byte_offset": 2,
            "position": position, "position_offset": 3,
            "direction": [0.0, 0.0, 1.0], "direction_offset": 4,
            "point_parameters": [0.0, 0.0], "point_parameter_offsets": [5, 6],
            "reference_type": reference_type, "reference_type_offset": 7,
            "input_record_indices": [8], "input_record_offsets": [9],
            "locations": locations
        }))
        .unwrap()
    }

    fn entry_points(construction: &DesignHoleConstruction) -> Option<Vec<[f64; 3]>> {
        construction.entry_points().map(|points| {
            points
                .into_iter()
                .map(|point| point.map(cadmpeg_ir::scalar::FiniteReal::get))
                .collect()
        })
    }

    const A: [f64; 3] = [1.0, 1.5, 2.0];
    const B: [f64; 3] = [3.0, 1.5, 2.0];
    const ZERO: [f64; 3] = [0.0, 0.0, 0.0];

    #[test]
    fn sketch_point_carrier_places_one_hole_per_point_record() {
        let two = carrier(13, ZERO, &[(10, A), (10, B)]);
        assert_eq!(entry_points(&two), Some(vec![A, B]));
        let one = carrier(13, ZERO, &[(10, B)]);
        assert_eq!(entry_points(&one), Some(vec![B]));
    }

    fn assert_places(construction: &DesignHoleConstruction, expected: [f64; 3]) {
        let points = entry_points(construction).unwrap();
        let [point] = points.as_slice() else {
            panic!("one entry point: {points:?}")
        };
        for (value, expected) in point.iter().zip(expected) {
            assert!((value - expected).abs() < 1.0e-12, "{point:?}");
        }
    }

    /// The component of the Hole has a quarter turn about X, and that of the
    /// picked entity a quarter turn about Y.
    #[test]
    fn a_point_of_another_component_places_the_hole_in_its_own_component() {
        use crate::test_support::direction_frame::located_direction;
        const STORED: [f64; 3] = [0.3, 0.5, 0.7];
        const OWN: [f64; 3] = [5.7, -0.3, -0.5];
        for (carrier_type, record_type) in [(13, 10), (14, 12)] {
            let mut hole = carrier(carrier_type, ZERO, &[(record_type, STORED)]);
            hole.locations[0].frame = located_direction();
            assert_places(&hole, OWN);
        }
        let mut hole = carrier(19, STORED, &[(17, STORED), (5, STORED)]);
        hole.frame = located_direction();
        for location in &mut hole.locations {
            location.frame = located_direction();
        }
        assert_places(&hole, OWN);
        let mut own_carrier = carrier(19, OWN, &[(5, STORED)]);
        own_carrier.locations[0].frame = located_direction();
        assert_places(&own_carrier, OWN);
        let mut own_record = carrier(19, STORED, &[(5, OWN)]);
        own_record.frame = located_direction();
        assert_places(&own_record, OWN);
        let mut equal_numbers = carrier(19, STORED, &[(5, STORED)]);
        equal_numbers.frame = located_direction();
        assert_eq!(entry_points(&equal_numbers), None);
    }

    #[test]
    fn a_plane_of_another_component_is_compared_in_one_frame() {
        use crate::test_support::direction_frame::located_direction;
        // The plane z = 2 of the other component; its normal is +x of the Hole.
        let mut hole = plane_located(B, [0.0, 0.0, 2.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
        hole.locations[0].frame = located_direction();
        assert_eq!(entry_points(&hole), None);
        hole.direction = crate::test_support::reals([1.0, 0.0, 0.0]);
        assert_places(&hole, [7.0, -3.0, -1.5]);
    }

    #[test]
    fn a_direction_of_another_component_drills_in_the_frame_of_the_hole() {
        let mut hole = carrier(13, ZERO, &[(10, A)]);
        hole.frame = crate::test_support::direction_frame::located_direction();
        for (control, expected) in [(0, [-1.0, 0.0, 0.0]), (1, [1.0, 0.0, 0.0])] {
            let drilling = hole.drilling_direction(control).unwrap();
            for (value, expected) in drilling.into_iter().zip(expected) {
                assert!((value - expected).abs() < 1.0e-12, "{drilling:?}");
            }
        }
        hole.locations[0].frame = crate::test_support::direction_frame::root_direction();
        let value = json::to_value(&hole).unwrap();
        assert_eq!(value["direction"], cadmpeg_core::json!([0.0, 0.0, 1.0]));
        assert_eq!(value["frame"]["kind"], "located");
        assert_eq!(
            json::from_value::<DesignHoleConstruction>(value).unwrap(),
            hole
        );
        let own = json::to_value(carrier(13, ZERO, &[(10, A)])).unwrap();
        assert!(own.get("frame").is_none() && own["locations"][0].get("frame").is_none());
    }

    #[test]
    fn sketch_point_carrier_needs_every_record_to_be_a_sketch_point() {
        assert_eq!(entry_points(&carrier(13, ZERO, &[(10, A), (17, B)])), None);
        assert_eq!(entry_points(&carrier(13, ZERO, &[(17, A), (10, B)])), None);
        assert_eq!(entry_points(&carrier(13, ZERO, &[(17, A), (17, B)])), None);
    }

    #[test]
    fn sketch_point_carrier_with_a_stored_position_defines_no_placement() {
        assert_eq!(entry_points(&carrier(13, A, &[(10, A)])), None);
        assert_eq!(
            entry_points(&carrier(13, [0.0, 0.0, 1.0], &[(10, A)])),
            None
        );
    }

    #[test]
    fn face_point_carrier_needs_every_record_at_its_position() {
        assert_eq!(entry_points(&carrier(19, A, &[(17, A)])), Some(vec![A]));
        assert_eq!(
            entry_points(&carrier(19, A, &[(6, A), (5, A)])),
            Some(vec![A])
        );
        assert_eq!(entry_points(&carrier(19, A, &[(6, A), (5, B)])), None);
        assert_eq!(entry_points(&carrier(19, A, &[(6, B), (5, A)])), None);
        assert_eq!(entry_points(&carrier(19, A, &[(6, B), (5, B)])), None);
    }

    /// A face-point carrier at `A` with one `refType` 17 record at `position`
    /// that selects a reconstructed plane with the given frame.
    fn plane_located(
        position: [f64; 3],
        origin: [f64; 3],
        u_axis: [f64; 3],
        v_axis: [f64; 3],
    ) -> DesignHoleConstruction {
        let mut value = json::to_value(carrier(19, A, &[(17, position)])).unwrap();
        value["locations"][0]["plane"] = cadmpeg_core::json!({
            "selection_record_index": 1, "record_index": 2,
            "origin": origin, "origin_offset": 3,
            "u_axis": u_axis, "v_axis": v_axis
        });
        json::from_value(value).unwrap()
    }

    #[test]
    fn face_point_carrier_places_a_hole_at_its_record_on_a_reconstructed_plane() {
        // The plane z = 2 with normal +z; the carrier direction is +z.
        let on_plane = plane_located(B, [0.0, 0.0, 2.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
        assert_eq!(entry_points(&on_plane), Some(vec![B]));
        // A record off the plane places no Hole.
        let off_plane = plane_located(B, [0.0, 0.0, 2.5], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
        assert_eq!(entry_points(&off_plane), None);
        // A plane whose normal is not the carrier direction places no Hole.
        let slanted = plane_located(B, [0.0, 1.5, 0.0], [1.0, 0.0, 0.0], [0.0, 0.0, 1.0]);
        assert_eq!(entry_points(&slanted), None);
        // Either sign of the normal is parallel to the carrier direction.
        let flipped = plane_located(B, [0.0, 0.0, 2.0], [0.0, 1.0, 0.0], [1.0, 0.0, 0.0]);
        assert_eq!(entry_points(&flipped), Some(vec![B]));
        // Axes that are not an orthonormal frame give no normal.
        let scaled = plane_located(B, [0.0, 0.0, 2.0], [2.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
        assert_eq!(entry_points(&scaled), None);
        let skew = plane_located(B, [0.0, 0.0, 2.0], [1.0, 0.0, 0.0], [0.6, 0.8, 0.0]);
        assert_eq!(entry_points(&skew), None);
    }

    #[test]
    fn face_point_carrier_off_its_record_needs_the_plane_and_one_record() {
        let mut two = json::to_value(plane_located(
            B,
            [0.0, 0.0, 2.0],
            [1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
        ))
        .unwrap();
        let first = two["locations"][0].clone();
        two["locations"].as_array_mut().unwrap().push(first);
        let two: DesignHoleConstruction = json::from_value(two).unwrap();
        assert_eq!(entry_points(&two), None);
        // Another point-data rule never takes its position from the plane.
        let mut other = json::to_value(plane_located(
            B,
            [0.0, 0.0, 2.0],
            [1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
        ))
        .unwrap();
        other["locations"][0]["reference_type"] = cadmpeg_core::json!(12);
        let other: DesignHoleConstruction = json::from_value(other).unwrap();
        assert_eq!(entry_points(&other), None);
    }

    #[test]
    fn face_point_records_at_one_point_without_a_plane_place_the_hole_there() {
        assert_eq!(entry_points(&carrier(19, A, &[(17, B)])), Some(vec![B]));
        assert_eq!(
            entry_points(&carrier(19, ZERO, &[(17, B), (5, B)])),
            Some(vec![B])
        );
        assert_eq!(
            entry_points(&carrier(19, ZERO, &[(5, B), (17, B)])),
            Some(vec![B])
        );
        // Records at different points, or without a face point, select none.
        assert_eq!(entry_points(&carrier(19, ZERO, &[(17, A), (5, B)])), None);
        assert_eq!(entry_points(&carrier(19, A, &[(5, B)])), None);
        assert_eq!(entry_points(&carrier(19, A, &[(5, B), (6, B)])), None);
    }

    #[test]
    fn a_face_point_carrier_enters_on_the_axis_of_an_edge_behind_its_face() {
        // The carrier normal is +z and its plane is z = 2.
        const BEHIND: [f64; 3] = [1.0, 1.5, 1.9];
        for face in [A, B] {
            for points in [[(17, face), (5, BEHIND)], [(5, BEHIND), (17, face)]] {
                let hole = carrier(19, A, &points);
                assert_eq!(entry_points(&hole), Some(vec![A]));
                for location in &hole.locations {
                    let at_entry = location.reference_type == 17 && face == A;
                    assert_eq!(hole.enters_at(location), at_entry);
                }
            }
        }
        let centered = carrier(19, A, &[(17, A), (5, A)]);
        assert!(centered.locations.iter().all(|at| centered.enters_at(at)));
        for points in [
            // The edge center lies beside the carrier line.
            &[(17, B), (5, [1.0, 1.6, 1.9])][..],
            // The face point lies outside the carrier plane.
            &[(17, [3.0, 1.5, 2.1]), (5, BEHIND)],
            // A second edge center lies beside the line.
            &[(17, B), (5, BEHIND), (5, B)],
            // One of the two records is absent.
            &[(5, BEHIND)],
            &[(17, A), (17, B)],
            // Another rule places a point.
            &[(17, B), (5, BEHIND), (6, A)],
        ] {
            assert_eq!(entry_points(&carrier(19, A, points)), None, "{points:?}");
        }
        let mut on_plane = plane_located(B, [0.0, 0.0, 2.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
        on_plane
            .locations
            .extend(carrier(19, A, &[(5, BEHIND)]).locations);
        assert_eq!(entry_points(&on_plane), None);
    }

    #[test]
    fn an_edge_axis_is_compared_in_the_frame_of_the_hole() {
        // f3d.md: the located pose takes z of the other component to x of the
        // Hole, and `STORED` to `OWN`.
        const STORED: [f64; 3] = [0.3, 0.5, 0.7];
        const OWN: [f64; 3] = [5.7, -0.3, -0.5];
        let mut hole = carrier(19, STORED, &[(17, OWN), (5, [5.5, -0.3, -0.5])]);
        hole.frame = crate::test_support::direction_frame::located_direction();
        assert_places(&hole, OWN);
        hole.locations[1].position = crate::test_support::reals([5.7, -0.3, -0.7]);
        assert_eq!(entry_points(&hole), None);
    }

    #[test]
    fn a_face_point_record_that_names_a_plane_never_falls_back_to_its_own_point() {
        let mut value = json::to_value(plane_located(
            B,
            [0.0, 0.0, 5.0],
            [1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
        ))
        .unwrap();
        value["locations"][0]["position"] = cadmpeg_core::json!(B);
        let off_plane: DesignHoleConstruction = json::from_value(value).unwrap();
        assert_eq!(entry_points(&off_plane), None);
    }

    #[test]
    fn a_location_plane_round_trips() {
        let located = plane_located(B, [0.0, 0.0, 2.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
        let value = json::to_value(&located).unwrap();
        assert_eq!(
            value["locations"][0]["plane"]["origin"],
            cadmpeg_core::json!([0.0, 0.0, 2.0])
        );
        let decoded: DesignHoleConstruction = json::from_value(value).unwrap();
        assert_eq!(decoded, located);
    }

    #[test]
    fn plane_point_carrier_places_one_hole_at_its_point_record() {
        assert_eq!(entry_points(&carrier(14, ZERO, &[(12, A)])), Some(vec![A]));
        assert_eq!(entry_points(&carrier(14, ZERO, &[(12, B)])), Some(vec![B]));
        assert_eq!(entry_points(&carrier(14, A, &[(12, A)])), None);
        assert_eq!(entry_points(&carrier(14, ZERO, &[(10, A)])), None);
        assert_eq!(entry_points(&carrier(14, ZERO, &[(12, A), (12, B)])), None);
        assert_eq!(entry_points(&carrier(14, ZERO, &[])), None);
    }

    #[test]
    fn hole_without_point_records_or_with_another_form_has_no_entry_point() {
        assert_eq!(entry_points(&carrier(13, ZERO, &[])), None);
        assert_eq!(entry_points(&carrier(19, A, &[])), None);
        for other in [0, 1, 10, 12, 14, 18, 20] {
            assert_eq!(entry_points(&carrier(other, A, &[(other, A)])), None);
        }
    }

    #[test]
    fn direction_control_states_the_travel_from_the_carrier_normal() {
        let hole = carrier(19, A, &[(17, A)]);
        assert_eq!(hole.drilling_direction(0), Some([-0.0, -0.0, -1.0]));
        assert_eq!(hole.drilling_direction(1), Some([0.0, 0.0, 1.0]));
        assert_eq!(hole.drilling_direction(2), None);
    }

    #[test]
    fn hole_locations_round_trip_and_stay_absent_when_empty() {
        let located = carrier(19, A, &[(17, A)]);
        let value = json::to_value(&located).unwrap();
        assert_eq!(
            value["locations"],
            cadmpeg_core::json!([{
                "record_index": 0, "position": A, "position_offset": 0, "reference_type": 17
            }])
        );
        let decoded: DesignHoleConstruction = json::from_value(value).unwrap();
        assert_eq!(decoded, located);
        let bare = json::to_value(carrier(19, A, &[])).unwrap();
        assert!(bare.get("locations").is_none());
    }

    #[test]
    fn hole_construction_input_columns_stream_once_with_retained_limit() {
        #[derive(serde::Serialize)]
        struct Row<'a> {
            id: &'static str,
            construction: &'a DesignHoleConstruction,
        }

        let construction = cadmpeg_core::json!({
            "point_record_index": 1, "point_record_byte_offset": 2,
            "position": [0.0, 1.0, 2.0], "position_offset": 3,
            "direction": [0.0, 0.0, 1.0], "direction_offset": 4,
            "point_parameters": [0.0, 1.0], "point_parameter_offsets": [5, 6],
            "reference_type": 0, "reference_type_offset": 7,
            "input_record_indices": [8], "input_record_offsets": [9]
        });
        let admitted: DesignHoleConstruction =
            json::from_value(construction.clone()).expect("valid fixture");
        let row = Row {
            id: "f3d:design:hole#1",
            construction: &admitted,
        };
        assert_native_limit(
            &row,
            cadmpeg_core::json!({"id": row.id, "construction": construction}),
        );
    }

    #[test]
    fn a_plane_selection_is_admitted_only_as_the_one_input_of_a_plane_point_carrier() {
        let admit = |reference_type: u32, inputs: &[u32], selection: u32| {
            json::from_value::<DesignHoleConstruction>(cadmpeg_core::json!({
                "point_record_index": 1, "point_record_byte_offset": 2,
                "position": [0.0, 0.0, 0.0], "position_offset": 3,
                "direction": [0.0, 0.0, 1.0], "direction_offset": 4,
                "point_parameters": [0.0, 0.0], "point_parameter_offsets": [5, 6],
                "reference_type": reference_type, "reference_type_offset": 7,
                "input_record_indices": inputs,
                "input_record_offsets": inputs.iter().map(|_| 9).collect::<Vec<_>>(),
                "plane_selection": {
                    "record_index": selection, "byte_offset": 2, "class_tag": "451",
                    "asset_id": "11111111-1111-1111-1111-111111111111",
                    "asset_id_offset": 3,
                    "context_id": "22222222-2222-2222-2222-222222222222",
                    "context_id_offset": 4,
                    "identity_record_index": 5, "identity_record_offset": 6,
                    "primary_identity": 7, "primary_identity_offset": 8,
                    "next_record_index": 9, "next_byte_offset": 10
                }
            }))
            .is_ok()
        };
        assert!(admit(14, &[8], 8));
        assert!(!admit(19, &[8], 8));
        assert!(!admit(14, &[8], 9));
        assert!(!admit(14, &[8, 8], 8));
        assert!(!admit(14, &[], 8));
    }

    #[test]
    fn hole_face_selection_streams_once_with_retained_limit() {
        #[derive(serde::Serialize)]
        struct Row<'a> {
            id: &'static str,
            selection: &'a DesignHoleFaceSelection,
        }

        let selection = cadmpeg_core::json!({
            "record_index": 1, "byte_offset": 2, "class_tag": "451",
            "asset_id": "11111111-1111-1111-1111-111111111111",
            "asset_id_offset": 3,
            "context_id": "22222222-2222-2222-2222-222222222222",
            "context_id_offset": 4,
            "identity_record_index": 5, "identity_record_offset": 6,
            "primary_identity": 7, "primary_identity_offset": 8,
            "next_record_index": 9, "next_byte_offset": 10
        });
        let admitted: DesignHoleFaceSelection =
            json::from_value(selection.clone()).expect("valid fixture");
        let row = Row {
            id: "f3d:design:hole-selection#1",
            selection: &admitted,
        };
        assert_native_limit(
            &row,
            cadmpeg_core::json!({"id": row.id, "selection": selection}),
        );
    }
}
