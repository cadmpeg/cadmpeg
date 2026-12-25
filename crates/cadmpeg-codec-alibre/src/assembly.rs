// SPDX-License-Identifier: Apache-2.0
//! The assembly records of the `STEP_DATA` stream of an `.AD_ASM` file.
//!
//! The stream is Part 21 text in the Alibre schema. The `DESIGNASSEMBLY` entity
//! lists the `DESIGNINCLUSION` entities, one per placed occurrence, and the
//! `DESIGNASSEMBLYCONFIGURATION` entities, whose lists of suppressed inclusions
//! and hidden members state the display state of each occurrence. An inclusion
//! names its component file by a path without extension, references the
//! `REPOSITORYVERSIONREFERENCE` that holds the document GUID, and places the
//! component with a `CARTESIAN_TRANSFORMATION_OPERATOR_3D`. Lengths are in
//! centimetres, the API unit of Alibre.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::CodecError;
use cadmpeg_ir::report::loss::LossNote;

use crate::history::{missing_references, read_parameter, Parameter};
use crate::part21::{Instance, Part21, Value};
use crate::references::{self, Reference};
use crate::units::{display_units, DisplayUnits};

pub(crate) const MM_PER_UNIT: f64 = 10.0;

pub(crate) const DEFAULT_CONFIGURATION: &str = "Config<1>";

pub(crate) const DEFAULT_UNITS: &str = "cm";
const DATUM_DEPTH: usize = 6;
const DATUM_VISITS: usize = 256;
const ORIGIN_TOLERANCE: f64 = 1e-9;

const ASSEMBLY_DATUMS: usize = 1;
const ASSEMBLY_PRODUCT: usize = 18;
const ASSEMBLY_INCLUSIONS: usize = 20;
const ASSEMBLY_CONSTRAINTS: usize = 21;
const ASSEMBLY_RELATION_LISTS: [usize; 2] = [22, 23];
const ASSEMBLY_CONFIGURATIONS: usize = 25;
const ASSEMBLY_ACTIVE: usize = 26;

const INCLUSION_ARITY: usize = 15;
/// The attribute of `DESIGNINCLUSION` that holds the GUID of the occurrence.
const INCLUSION_GUID: usize = 9;
const INCLUSION_FLEXIBLE: usize = 10;
const CONFIGURATION_FLEXIBLE: usize = 27;
const INCLUSION_UNMAPPED: [(usize, Usual); 7] = [
    (0, Usual::EmptyList),
    (4, Usual::Null),
    (6, Usual::Null),
    (8, Usual::Null),
    (11, Usual::EmptyProfile),
    (12, Usual::Zero),
    (13, Usual::Null),
];

#[derive(Debug, Clone, Copy)]
enum Usual {
    EmptyList,
    Null,
    Zero,
    /// A reference to a `PROFILE` that lists nothing, as every specimen
    /// inclusion states. A reference to another entity, or to a profile with
    /// content, is a value the occurrence does not carry.
    EmptyProfile,
}

impl Usual {
    fn holds(self, value: &Value, part: &Part21) -> bool {
        match self {
            Self::EmptyList => value.as_list().is_some_and(<[Value]>::is_empty),
            Self::Null => *value == Value::Null,
            Self::Zero => value.as_int() == Some(0),
            Self::EmptyProfile => value
                .as_ref()
                .and_then(|id| part.of(id, "PROFILE"))
                .and_then(|profile| profile.arg(0))
                .and_then(Value::as_list)
                .is_some_and(<[Value]>::is_empty),
        }
    }
}

const KNOWN_ENTITIES: &[&str] = &[
    "ANGLEMATEOPERATION",
    "ANGLEPARAMETER",
    "ANGLEUV",
    "APPLICATION_CONTEXT",
    "APPLICATION_PROTOCOL_DEFINITION",
    "APPROVAL",
    "APPROVAL_DATE_TIME",
    "APPROVAL_PERSON_ORGANIZATION",
    "APPROVAL_ROLE",
    "APPROVAL_STATUS",
    "AXIS1_PLACEMENT",
    "AXIS2_PLACEMENT_3D",
    "BOOLEANVALUEPAIR",
    "CALENDAR_DATE",
    "CARTESIAN_POINT",
    "CARTESIAN_TRANSFORMATION_OPERATOR_3D",
    "CC_DESIGN_APPROVAL",
    "CC_DESIGN_DATE_AND_TIME_ASSIGNMENT",
    "CC_DESIGN_PERSON_AND_ORGANIZATION_ASSIGNMENT",
    "CC_DESIGN_SECURITY_CLASSIFICATION",
    "COINCIDENTMATEOPERATION",
    "CONCENTRICMATEOPERATION",
    "COORDINATED_UNIVERSAL_TIME_OFFSET",
    "DATE_AND_TIME",
    "DATE_TIME_ROLE",
    "DESIGNASSEMBLY",
    "DESIGNASSEMBLYCONFIGURATION",
    "DESIGNASSEMBLYSTATECONTEXT",
    "DESIGNAXISOPERATION",
    "DESIGNINCLUSION",
    "DESIGNMATING",
    "DESIGNMEMBER",
    "DESIGNPLANEOPERATION",
    "DESIGNPOINTOPERATION",
    "DESIGNPRIMARYAXIS",
    "DESIGNPRIMARYPLANE",
    "DESIGNPRIMARYPOINT",
    "DESIGNSTATE",
    "DESIGNWORKSPACE",
    "DESIGN_CONTEXT",
    "DIRECTION",
    "DISTANCEMATEOPERATION",
    "DOUBLEPARAMETER",
    "FONTDESCRIPTION",
    "FONTDESCRIPTIONPAIR",
    "HATCHPATTERN",
    "HATCHPATTERNPAIR",
    "HATCHSEGMENT",
    "INTEGERVALUEPAIR",
    "LINEPATTERN",
    "LOCAL_TIME",
    "MEASUREMENTFORMAT",
    "MEASUREMENTFORMATPAIR",
    "MEASUREMENTSEGMENTFORMAT",
    "MECHANICAL_CONTEXT",
    "OPERATIONTARGETPROXY",
    "ORGANIZATION",
    "PARAMETERTABLE",
    "PERSON",
    "PERSON_AND_ORGANIZATION",
    "PERSON_AND_ORGANIZATION_ROLE",
    "PLANE",
    "PRODUCT",
    "PRODUCTVERSION",
    "PRODUCT_DEFINITION",
    "PRODUCT_DEFINITION_FORMATION_WITH_SPECIFIED_SOURCE",
    "PRODUCT_RELATED_PRODUCT_CATEGORY",
    "PROFILE",
    "REALVALUEPAIR",
    "REPOSITORYVERSIONREFERENCE",
    "SCHEMAVERSION",
    "SECURITY_CLASSIFICATION",
    "SECURITY_CLASSIFICATION_LEVEL",
    "STRINGVALUEPAIR",
    "TOPOLOGYSIGNATURE",
    "VECTOR",
];

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Placement {
    pub(crate) origin: [f64; 3],
    pub(crate) axes: [[f64; 3]; 3],
    pub(crate) scale: f64,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Member {
    pub(crate) id: u32,
    pub(crate) hidden: bool,
    /// The GUID of the member (attribute 5).
    pub(crate) guid: Option<String>,
    /// The GUID of the member of the subassembly that this member names
    /// (attribute 6), or `None` for a member of the inclusion itself.
    pub(crate) target: Option<String>,
}

impl Member {
    pub(crate) fn nested(&self) -> bool {
        self.target.is_some()
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Inclusion {
    pub(crate) id: u32,
    /// The GUID of the occurrence (attribute 9), which the occurrence carries
    /// as its native reference.
    pub(crate) guid: Option<String>,
    pub(crate) path: String,
    /// The GUID of the component document.
    pub(crate) document_id: Option<String>,
    pub(crate) reference: Option<Reference>,
    pub(crate) reference_unmapped: Vec<usize>,
    pub(crate) placement: Option<Placement>,
    pub(crate) anchored: bool,
    pub(crate) flexible: bool,
    pub(crate) configuration: Option<String>,
    pub(crate) members: Vec<Member>,
    pub(crate) unreadable_members: usize,
    pub(crate) unmapped: Vec<usize>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Configuration {
    pub(crate) id: u32,
    pub(crate) name: String,
    pub(crate) position: Option<u32>,
    pub(crate) suppressed: BTreeSet<u32>,
    pub(crate) hidden: BTreeSet<u32>,
    pub(crate) flexible: Option<BTreeSet<u32>>,
    pub(crate) unmapped: Vec<usize>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MateKind {
    /// `COINCIDENTMATEOPERATION`, the integer 1.
    Coincident,
    /// `DISTANCEMATEOPERATION`, the integer 2.
    Distance,
    /// `CONCENTRICMATEOPERATION`, the integer 4.
    Concentric,
    /// `ANGLEMATEOPERATION`, the integer 8.
    Angle,
}

impl MateKind {
    fn of(entity: &str) -> Option<(Self, i64)> {
        Some(match entity {
            "COINCIDENTMATEOPERATION" => (Self::Coincident, 1),
            "DISTANCEMATEOPERATION" => (Self::Distance, 2),
            "CONCENTRICMATEOPERATION" => (Self::Concentric, 4),
            "ANGLEMATEOPERATION" => (Self::Angle, 8),
            _ => return None,
        })
    }

    pub(crate) fn word(self) -> &'static str {
        match self {
            Self::Coincident => "coincident",
            Self::Distance => "distance",
            Self::Concentric => "concentric",
            Self::Angle => "angle",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Target {
    pub(crate) member: u32,
    /// The text of the `TOPOLOGYSIGNATURE` (attribute 1): the GUID of a datum
    /// of the component, or the face record of a face.
    pub(crate) signature: String,
    pub(crate) codes: Option<[i64; 4]>,
}

const OPERAND_CODES: [i64; 4] = [0, 0, 3, 0];

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Constraint {
    pub(crate) id: u32,
    pub(crate) name: String,
    pub(crate) kind: MateKind,
    pub(crate) first: Target,
    pub(crate) others: Vec<Target>,
    pub(crate) flags: [bool; 5],
    pub(crate) deviations: Vec<String>,
    pub(crate) odd_code: Option<i64>,
    pub(crate) value: Option<f64>,
    pub(crate) parameter: Option<u32>,
}

/// The kinds of datum that a component names by GUID.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DatumKind {
    Axis,
    Plane,
    Point,
}

impl DatumKind {
    pub(crate) fn word(self) -> &'static str {
        match self {
            Self::Axis => "axis",
            Self::Plane => "plane",
            Self::Point => "point",
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Datum {
    pub(crate) kind: DatumKind,
    pub(crate) origin: [f64; 3],
    pub(crate) direction: [f64; 3],
    pub(crate) reference: Option<[f64; 3]>,
    pub(crate) name: Option<cadmpeg_ir::design::names::TopoName>,
}

/// The datums of a component, by upper-case GUID.
pub(crate) type Datums = BTreeMap<String, Datum>;

#[derive(Debug, Default)]
pub(crate) struct Assembly {
    pub(crate) name: Option<String>,
    pub(crate) product_version: Option<String>,
    pub(crate) inclusions: Vec<Inclusion>,
    pub(crate) configurations: Vec<Configuration>,
    pub(crate) constraints: Vec<Constraint>,
    pub(crate) parameters: Vec<Parameter>,
    pub(crate) display_units: DisplayUnits,
    pub(crate) losses: Vec<LossNote>,
    pub(crate) active: Option<usize>,
    pub(crate) unread: BTreeMap<String, usize>,
    pub(crate) relation_references: usize,
    pub(crate) unreadable: Vec<String>,
    pub(crate) default_units: Option<String>,
    pub(crate) datum_problem: Option<String>,
}

impl Assembly {
    pub(crate) fn active_configuration(&self) -> Option<&Configuration> {
        self.configurations.get(self.active?)
    }
}

fn vector(part: &Part21, id: u32, entity: &str) -> Option<[f64; 3]> {
    let values = part
        .of(id, entity)?
        .arg(1)?
        .as_list()?
        .iter()
        .map(Value::as_real)
        .collect::<Option<Vec<f64>>>()?;
    match values.as_slice() {
        [x, y, z] => Some([*x, *y, *z]),
        _ => None,
    }
}

fn placement(part: &Part21, id: u32) -> Option<Placement> {
    let operator = part.of(id, "CARTESIAN_TRANSFORMATION_OPERATOR_3D")?;
    let axis = |index: usize| vector(part, operator.arg(index)?.as_ref()?, "DIRECTION");
    let origin = vector(part, operator.arg(5)?.as_ref()?, "CARTESIAN_POINT")?;
    let scale = operator.arg(6)?.as_real()?;
    let placement = Placement {
        origin: origin.map(|value| value * MM_PER_UNIT),
        axes: [axis(3)?, axis(4)?, axis(7)?],
        scale,
    };
    let finite = placement
        .origin
        .iter()
        .chain(placement.axes.iter().flatten())
        .chain(std::iter::once(&placement.scale))
        .all(|value| value.is_finite());
    finite.then_some(placement)
}

fn member(part: &Part21, id: u32) -> Option<Member> {
    let record = part.of(id, "DESIGNMEMBER")?;
    Some(Member {
        id,
        hidden: record.arg(3)?.as_logical()?,
        guid: record
            .arg(5)
            .and_then(Value::as_str)
            .filter(|guid| !guid.is_empty())
            .map(str::to_owned),
        target: match record.arg(6)? {
            Value::Null => None,
            value => Some(value.as_str().filter(|guid| !guid.is_empty())?.to_owned()),
        },
    })
}

fn inclusion(part: &Part21, record: &Instance) -> Option<Inclusion> {
    if record.args.len() < INCLUSION_ARITY {
        return None;
    }
    let reference = record
        .arg(3)
        .and_then(Value::as_ref)
        .and_then(|id| part.of(id, "REPOSITORYVERSIONREFERENCE"));
    let member_ids = record.arg(1)?.refs()?;
    let members = member_ids
        .iter()
        .filter_map(|id| member(part, *id))
        .collect::<Vec<_>>();
    let unreadable_members = member_ids.len() - members.len();
    let mut unmapped = INCLUSION_UNMAPPED
        .iter()
        .filter(|(index, default)| {
            record
                .arg(*index)
                .is_some_and(|value| !default.holds(value, part))
        })
        .map(|(index, _)| *index)
        .chain(INCLUSION_ARITY..record.args.len())
        .collect::<Vec<_>>();
    let flexible = match record.arg(INCLUSION_FLEXIBLE).map(Value::as_logical) {
        Some(Some(flag)) => flag,
        Some(None) => {
            unmapped.push(INCLUSION_FLEXIBLE);
            false
        }
        None => false,
    };
    let guid = record
        .arg(INCLUSION_GUID)
        .and_then(Value::as_str)
        .filter(|guid| !guid.is_empty())
        .map(str::to_owned);
    if guid.is_none() {
        unmapped.push(INCLUSION_GUID);
    }
    Some(Inclusion {
        id: record.id,
        guid,
        path: record.arg(2)?.as_str()?.to_owned(),
        document_id: reference
            .and_then(|reference| reference.arg(3))
            .and_then(Value::as_str)
            .filter(|guid| !guid.is_empty())
            .map(str::to_owned),
        reference: reference.and_then(references::stated),
        reference_unmapped: reference.map(references::unmapped).unwrap_or_default(),
        placement: record
            .arg(5)
            .and_then(Value::as_ref)
            .and_then(|id| placement(part, id)),
        anchored: record.arg(7)?.as_logical()?,
        flexible,
        configuration: record
            .arg(14)
            .and_then(Value::as_str)
            .filter(|name| !name.is_empty())
            .map(str::to_owned),
        members,
        unreadable_members,
        unmapped,
    })
}

fn configuration(part: &Part21, id: u32) -> Option<Configuration> {
    let record = part.of(id, "DESIGNASSEMBLYCONFIGURATION")?;
    let set = |index: usize| -> Option<BTreeSet<u32>> {
        Some(record.arg(index)?.refs()?.into_iter().collect())
    };
    Some(Configuration {
        id,
        name: record.arg(0)?.as_str()?.to_owned(),
        position: record
            .arg(1)
            .and_then(Value::as_int)
            .and_then(|position| u32::try_from(position).ok()),
        suppressed: set(8)?,
        hidden: set(9)?,
        flexible: set(CONFIGURATION_FLEXIBLE),
        unmapped: crate::configurations::unmapped(record),
    })
}

fn target(part: &Part21, id: u32) -> Option<Target> {
    let proxy = part.of(id, "OPERATIONTARGETPROXY")?;
    let member = proxy.arg(0)?.as_ref()?;
    part.of(member, "DESIGNMEMBER")?;
    let signature = part
        .of(proxy.arg(1)?.as_ref()?, "TOPOLOGYSIGNATURE")?
        .arg(0)?
        .as_str()?
        .to_owned();
    let codes = (2..6)
        .map(|index| proxy.arg(index).and_then(Value::as_int))
        .collect::<Option<Vec<_>>>()
        .and_then(|codes| <[i64; 4]>::try_from(codes).ok());
    Some(Target {
        member,
        signature,
        codes,
    })
}

fn constraint(part: &Part21, id: u32) -> Result<Constraint, String> {
    let unread = |what: &str| format!("#{id} is not a DESIGNMATING with {what}");
    let mating = part
        .of(id, "DESIGNMATING")
        .ok_or_else(|| format!("#{id} is not a DESIGNMATING"))?;
    let name = mating
        .arg(0)
        .and_then(Value::as_str)
        .ok_or_else(|| unread("a name"))?
        .to_owned();
    let operation = mating
        .arg(1)
        .and_then(Value::as_ref)
        .and_then(|operation| part.get(operation))
        .ok_or_else(|| unread("an operation"))?;
    let (kind, code) = MateKind::of(&operation.name).ok_or_else(|| {
        format!(
            "#{id} names the operation {}, which is no mate operation of the specimens",
            operation.name
        )
    })?;
    let first = operation
        .arg(1)
        .and_then(Value::as_ref)
        .and_then(|target_id| target(part, target_id))
        .ok_or_else(|| unread("a first operand"))?;
    let others = operation
        .arg(2)
        .and_then(Value::refs)
        .and_then(|ids| {
            ids.into_iter()
                .map(|target_id| target(part, target_id))
                .collect::<Option<Vec<_>>>()
        })
        .ok_or_else(|| unread("a list of operands"))?;
    let mut flags = [false; 5];
    for (flag, index) in flags.iter_mut().zip([3, 4, 5, 6, 8]) {
        *flag = operation
            .arg(index)
            .and_then(Value::as_logical)
            .ok_or_else(|| unread("the logicals of a mate operation"))?;
    }
    let stated = operation.arg(7).and_then(Value::as_int);
    let odd_code = match stated {
        Some(stated) if stated == code => None,
        Some(stated) => Some(stated),
        None => return Err(unread("an integer at attribute 7")),
    };
    let value = match kind {
        MateKind::Distance => Some(
            operation
                .arg(9)
                .and_then(Value::as_ref)
                .and_then(|parameter| part.of(parameter, "DOUBLEPARAMETER"))
                .and_then(|parameter| parameter.arg(11))
                .and_then(Value::as_real)
                .filter(|value| value.is_finite())
                .map(|value| value * MM_PER_UNIT)
                .ok_or_else(|| unread("a DOUBLEPARAMETER at attribute 9"))?,
        ),
        MateKind::Angle => Some(
            operation
                .arg(9)
                .and_then(Value::as_ref)
                .and_then(|parameter| part.of(parameter, "ANGLEPARAMETER"))
                .and_then(|parameter| parameter.arg(11))
                .and_then(Value::as_ref)
                .and_then(|angle| part.of(angle, "ANGLEUV"))
                .and_then(|angle| angle.arg(0))
                .and_then(Value::as_real)
                .filter(|value| value.is_finite())
                .ok_or_else(|| unread("an ANGLEPARAMETER at attribute 9"))?,
        ),
        MateKind::Coincident | MateKind::Concentric => None,
    };
    let parameter = value.and_then(|_| operation.arg(9)).and_then(Value::as_ref);
    let deviations = deviations(part, kind, operation, flags, &first, &others);
    Ok(Constraint {
        id,
        name,
        kind,
        first,
        others,
        flags,
        deviations,
        odd_code,
        value,
        parameter,
    })
}

fn deviations(
    part: &Part21,
    kind: MateKind,
    operation: &Instance,
    flags: [bool; 5],
    first: &Target,
    others: &[Target],
) -> Vec<String> {
    let mut out = Vec::new();
    let usual = match kind {
        MateKind::Concentric => [true, true, true, false, true],
        MateKind::Coincident | MateKind::Distance => [false, true, false, false, false],
        MateKind::Angle => [true, true, false, false, false],
    };
    for ((state, expected), index) in flags.iter().zip(usual).zip([3, 4, 5, 6, 8]) {
        if *state != expected {
            out.push(format!("attribute {index} is {}", logical(*state)));
        }
    }
    for (position, operand) in std::iter::once(first).chain(others).enumerate() {
        if operand.codes != Some(OPERAND_CODES) {
            out.push(format!(
                "operand {} states {:?} at attributes 2 to 5",
                position + 1,
                operand.codes
            ));
        }
    }
    let second_distance = |index: usize| {
        let parameter = operation
            .arg(index)
            .and_then(Value::as_ref)
            .and_then(|parameter| part.of(parameter, "DOUBLEPARAMETER"))?;
        let value = parameter.arg(11).and_then(Value::as_real)?;
        let equation = parameter
            .arg(1)
            .and_then(Value::as_str)
            .is_some_and(|text| !text.is_empty());
        Some((value, equation))
    };
    let x_vector = |index: usize| {
        let record = operation
            .arg(index)
            .and_then(Value::as_ref)
            .and_then(|id| part.of(id, "VECTOR"))?;
        let direction = record
            .arg(1)
            .and_then(Value::as_ref)
            .and_then(|id| vector(part, id, "DIRECTION"))?;
        let length = record.arg(2).and_then(Value::as_real)?;
        let unit_x = [1.0, 0.0, 0.0]
            .iter()
            .zip(direction)
            .all(|(want, have)| (want - have).abs() <= ORIGIN_TOLERANCE);
        Some(unit_x && (length - 1.0).abs() <= ORIGIN_TOLERANCE)
    };
    let shape = |ok: bool, index: usize, out: &mut Vec<String>| {
        if !ok {
            out.push(format!("attribute {index} is not the usual one"));
        }
    };
    match kind {
        MateKind::Distance => {
            shape(
                operation.arg(10).and_then(Value::as_logical) == Some(false),
                10,
                &mut out,
            );
            shape(
                operation.arg(11).and_then(Value::as_int) == Some(2),
                11,
                &mut out,
            );
            shape(
                second_distance(12)
                    .is_some_and(|(value, equation)| value.abs() <= ORIGIN_TOLERANCE && !equation),
                12,
                &mut out,
            );
        }
        MateKind::Angle => {
            shape(x_vector(10) == Some(true), 10, &mut out);
            shape(
                operation.arg(11).and_then(Value::as_int) == Some(2),
                11,
                &mut out,
            );
            shape(operation.arg(12) == Some(&Value::Null), 12, &mut out);
        }
        MateKind::Coincident | MateKind::Concentric => {
            if operation.args.len() > 9 {
                out.push("the operation states attributes past 8".to_owned());
            }
        }
    }
    out
}

fn logical(state: bool) -> char {
    if state {
        'T'
    } else {
        'F'
    }
}

pub(crate) fn datums(part: &Part21) -> Datums {
    let mut out = Datums::new();
    let Some(root) = part
        .instances
        .values()
        .find(|instance| instance.name == "DESIGNPART" || instance.name == "DESIGNASSEMBLY")
    else {
        return out;
    };
    let (Some(ids), Some(guids)) = (
        root.arg(ASSEMBLY_DATUMS).and_then(Value::refs),
        root.arg(2).and_then(Value::as_list),
    ) else {
        return out;
    };
    for (id, guid) in ids.into_iter().zip(guids) {
        let Some(guid) = guid.as_str().filter(|guid| !guid.is_empty()) else {
            continue;
        };
        let Some(datum) = datum(part, id) else {
            continue;
        };
        out.insert(guid.to_ascii_uppercase(), datum);
    }
    out
}

fn datum(part: &Part21, id: u32) -> Option<Datum> {
    let record = part.get(id)?;
    let point = |id: u32| {
        vector(part, id, "CARTESIAN_POINT").map(|point| point.map(|value| value * MM_PER_UNIT))
    };
    let direction = |id: u32| vector(part, id, "DIRECTION");
    match record.name.as_str() {
        "DESIGNPRIMARYAXIS" => {
            let axis = part.of(record.arg(2)?.as_ref()?, "AXIS1_PLACEMENT")?;
            Some(Datum {
                kind: DatumKind::Axis,
                origin: point(axis.arg(1)?.as_ref()?)?,
                direction: direction(axis.arg(2)?.as_ref()?)?,
                reference: None,
                name: None,
            })
        }
        "DESIGNPRIMARYPLANE" => {
            let plane = part.of(record.arg(2)?.as_ref()?, "PLANE")?;
            let frame = part.of(plane.arg(1)?.as_ref()?, "AXIS2_PLACEMENT_3D")?;
            Some(Datum {
                kind: DatumKind::Plane,
                origin: point(frame.arg(1)?.as_ref()?)?,
                direction: direction(frame.arg(2)?.as_ref()?)?,
                reference: frame.arg(3).and_then(Value::as_ref).and_then(direction),
                name: None,
            })
        }
        "DESIGNPRIMARYPOINT" => Some(Datum {
            kind: DatumKind::Point,
            origin: point(record.arg(2)?.as_ref()?)?,
            direction: [0.0; 3],
            reference: None,
            name: None,
        }),
        _ => None,
    }
}

fn default_units(part: &Part21) -> Option<String> {
    let workspace = part
        .instances
        .values()
        .find(|instance| instance.name == "DESIGNWORKSPACE")?;
    let profile = part.of(workspace.arg(0)?.as_ref()?, "PROFILE")?;
    profile
        .arg(0)?
        .refs()?
        .into_iter()
        .filter_map(|id| part.of(id, "STRINGVALUEPAIR"))
        .find(|pair| pair.arg(0).and_then(Value::as_str) == Some("Default Units"))
        .and_then(|pair| pair.arg(1)?.as_str().map(str::to_owned))
}

fn collect_refs(value: &Value, out: &mut Vec<u32>) {
    match value {
        Value::Ref(id) => out.push(*id),
        Value::List(items) | Value::Typed(_, items) => {
            for item in items {
                collect_refs(item, out);
            }
        }
        _ => {}
    }
}

fn datum_problem(part: &Part21, root: &Instance) -> Option<String> {
    let Some(datums) = root.arg(ASSEMBLY_DATUMS).and_then(Value::refs) else {
        return Some("the DESIGNASSEMBLY entity lists no datums".to_owned());
    };
    if datums.is_empty() {
        return Some("the DESIGNASSEMBLY entity lists no datums".to_owned());
    }
    let mut seen = BTreeSet::new();
    let mut points = 0_usize;
    let mut level: Vec<u32> = datums;
    for _ in 0..DATUM_DEPTH {
        let mut next = Vec::new();
        for id in level {
            if !seen.insert(id) || seen.len() > DATUM_VISITS {
                continue;
            }
            let Some(instance) = part.get(id) else {
                continue;
            };
            if instance.name == "CARTESIAN_POINT" {
                let coordinates = instance
                    .arg(1)
                    .and_then(Value::as_list)
                    .map(|list| list.iter().map(Value::as_real).collect::<Vec<_>>());
                if let Some(coordinates) = coordinates.filter(|list| list.len() == 3) {
                    points += 1;
                    let off = coordinates
                        .iter()
                        .any(|value| value.is_none_or(|value| value.abs() > ORIGIN_TOLERANCE));
                    if off {
                        return Some(format!("datum point #{id} is not at the origin"));
                    }
                }
                continue;
            }
            if instance.name == "DESIGNASSEMBLY" {
                continue;
            }
            for value in &instance.args {
                collect_refs(value, &mut next);
            }
        }
        level = next;
    }
    (points == 0).then(|| "no datum reaches a point".to_owned())
}

fn parameters(part: &Part21, assembly: &mut Assembly) {
    let mut records = Vec::new();
    for table in part
        .instances
        .values()
        .filter(|instance| instance.name == "PARAMETERTABLE")
    {
        match table.arg(0).and_then(Value::refs) {
            Some(listed) => records.extend(listed),
            None => assembly.unreadable.push(format!(
                "#{} is a PARAMETERTABLE with no list of references",
                table.id
            )),
        }
    }
    records.extend(
        assembly
            .constraints
            .iter()
            .filter_map(|constraint| constraint.parameter),
    );
    let mut seen = BTreeSet::new();
    for record in records {
        if !seen.insert(record) {
            continue;
        }
        match read_parameter(part, record, &mut assembly.losses) {
            Ok(parameter) => assembly.parameters.push(parameter),
            Err(reason) => assembly
                .unreadable
                .push(format!("#{record} is not read as a parameter: {reason}")),
        }
    }
}

pub(crate) fn read(part: &Part21) -> Result<Assembly, CodecError> {
    let mut assemblies = part
        .instances
        .values()
        .filter(|instance| instance.name == "DESIGNASSEMBLY");
    let (Some(root), None) = (assemblies.next(), assemblies.next()) else {
        return Err(CodecError::malformed(
            "STEP_DATA holds no single DESIGNASSEMBLY entity",
        ));
    };
    let list = |index: usize| -> Result<Vec<u32>, CodecError> {
        root.arg(index)
            .and_then(Value::refs)
            .ok_or_else(|| CodecError::malformed("a DESIGNASSEMBLY list holds a non-reference"))
    };
    let mut assembly = Assembly {
        name: root
            .arg(ASSEMBLY_PRODUCT)
            .and_then(Value::as_ref)
            .and_then(|id| part.of(id, "PRODUCT"))
            .and_then(|product| product.arg(1))
            .and_then(Value::as_str)
            .filter(|name| !name.is_empty())
            .map(str::to_owned),
        product_version: part
            .instances
            .values()
            .find(|instance| instance.name == "SCHEMAVERSION")
            .and_then(|version| version.arg(0))
            .and_then(Value::as_str)
            .map(str::to_owned),
        ..Assembly::default()
    };
    for id in list(ASSEMBLY_INCLUSIONS)? {
        match part
            .of(id, "DESIGNINCLUSION")
            .and_then(|record| inclusion(part, record))
        {
            Some(inclusion) => assembly.inclusions.push(inclusion),
            None => assembly.unreadable.push(format!(
                "#{id} is not a DESIGNINCLUSION of the Alibre schema; its occurrence is left out"
            )),
        }
    }
    let inclusions = assembly
        .inclusions
        .iter()
        .map(|inclusion| inclusion.id)
        .collect::<BTreeSet<_>>();
    let members = assembly
        .inclusions
        .iter()
        .flat_map(|inclusion| inclusion.members.iter().map(|member| member.id))
        .collect::<BTreeSet<_>>();
    let mut read_ids = Vec::new();
    match root.arg(ASSEMBLY_CONFIGURATIONS).and_then(Value::refs) {
        Some(ids) => {
            for id in ids {
                match configuration(part, id) {
                    Some(mut configuration) => {
                        let flexible = configuration.flexible.as_ref();
                        let strange = [
                            (8, !configuration.suppressed.is_subset(&inclusions)),
                            (9, !configuration.hidden.is_subset(&members)),
                            (
                                CONFIGURATION_FLEXIBLE,
                                flexible.is_some_and(|listed| !listed.is_subset(&inclusions)),
                            ),
                        ];
                        configuration.unmapped.extend(
                            strange
                                .into_iter()
                                .filter(|(_, strange)| *strange)
                                .map(|(index, _)| index),
                        );
                        read_ids.push(id);
                        assembly.configurations.push(configuration);
                    }
                    None => assembly.unreadable.push(format!(
                        "#{id} is not a DESIGNASSEMBLYCONFIGURATION of the Alibre schema"
                    )),
                }
            }
        }
        None => assembly
            .unreadable
            .push("the DESIGNASSEMBLY entity has no list of configurations".to_owned()),
    }
    assembly.active = root
        .arg(ASSEMBLY_ACTIVE)
        .and_then(Value::as_ref)
        .and_then(|active| read_ids.iter().position(|id| *id == active));
    if assembly.active.is_none() {
        assembly.unreadable.push(
            "the active configuration of the assembly is not one of its readable configurations; \
             the occurrences carry no suppressed state"
                .to_owned(),
        );
    }
    if let Some(active) = assembly.active_configuration() {
        if let Some(listed) = &active.flexible {
            let odd = assembly
                .inclusions
                .iter()
                .filter(|inclusion| inclusion.flexible != listed.contains(&inclusion.id))
                .map(|inclusion| format!("#{}", inclusion.id))
                .collect::<Vec<_>>();
            if !odd.is_empty() {
                assembly.unreadable.push(format!(
                    "the flexible flag (attribute 10) of inclusion(s) {} disagrees with the flexible list \
                     (attribute 27) of the active configuration; the occurrence states the flag",
                    odd.join(", ")
                ));
            }
        }
    }
    for inclusion in &assembly.inclusions {
        if inclusion.unreadable_members > 0 {
            assembly.unreadable.push(format!(
                "inclusion #{} lists {} member(s) that are not a DESIGNMEMBER of the Alibre schema",
                inclusion.id, inclusion.unreadable_members
            ));
        }
    }
    if let Some(list) = root
        .arg(ASSEMBLY_CONSTRAINTS)
        .filter(|value| value.as_list().is_some())
    {
        match list.refs() {
            Some(ids) => {
                for id in ids {
                    match constraint(part, id) {
                        Ok(constraint) => assembly.constraints.push(constraint),
                        Err(reason) => assembly
                            .unreadable
                            .push(format!("{reason}; it states no joint")),
                    }
                }
            }
            None => assembly.unreadable.push(
                "the constraint list of the DESIGNASSEMBLY entity holds a non-reference".to_owned(),
            ),
        }
    }
    assembly.losses.extend(missing_references(part));
    parameters(part, &mut assembly);
    assembly.display_units = display_units(part);
    assembly.default_units = default_units(part);
    assembly.datum_problem = datum_problem(part, root);
    for index in ASSEMBLY_RELATION_LISTS {
        assembly.relation_references += root
            .arg(index)
            .and_then(Value::as_list)
            .map_or(0, <[Value]>::len);
    }
    for instance in part.instances.values() {
        if KNOWN_ENTITIES
            .binary_search(&instance.name.as_str())
            .is_err()
        {
            *assembly.unread.entry(instance.name.clone()).or_default() += 1;
        }
    }
    Ok(assembly)
}

#[cfg(test)]
mod tests {
    use super::KNOWN_ENTITIES;

    #[test]
    fn the_known_entity_names_are_sorted_for_the_search() {
        assert!(KNOWN_ENTITIES.windows(2).all(|pair| pair[0] < pair[1]));
    }

    fn mate_fixture(entity: &str, operands: usize) -> super::Part21 {
        use super::{Instance, Value};
        let mut part = super::Part21::default();
        let records = [
            (
                1,
                "DESIGNMATING",
                vec![Value::Str("mate".into()), Value::Ref(2)],
            ),
            (
                2,
                entity,
                vec![
                    Value::List(vec![]),
                    Value::Ref(3),
                    Value::List(vec![Value::Ref(3); operands]),
                    Value::Enum("F".into()),
                    Value::Enum("T".into()),
                    Value::Enum("F".into()),
                    Value::Enum("F".into()),
                    Value::Int(1),
                    Value::Enum("F".into()),
                ],
            ),
            (
                3,
                "OPERATIONTARGETPROXY",
                vec![Value::Ref(4), Value::Ref(5)],
            ),
            (4, "DESIGNMEMBER", vec![]),
            (5, "TOPOLOGYSIGNATURE", vec![Value::Str("datum".into())]),
        ];
        for (id, name, args) in records {
            part.instances.insert(
                id,
                Instance {
                    id,
                    name: name.into(),
                    args,
                    parts: vec![],
                },
            );
        }
        part
    }

    #[test]
    fn known_mates_read_operand_lists_and_trailing_nulls() {
        for operands in [0, 1, 2] {
            for trailing in [0, 1, 2] {
                let mut part = mate_fixture("COINCIDENTMATEOPERATION", operands);
                part.instances
                    .get_mut(&2)
                    .unwrap()
                    .args
                    .extend(std::iter::repeat_n(super::Value::Null, trailing));
                let mate = super::constraint(&part, 1).unwrap();
                assert_eq!(mate.others.len(), operands);
                assert!(mate.odd_code.is_none());
            }
        }
    }

    #[test]
    fn unknown_mates_stay_unread_with_nulls_or_trailing_attributes() {
        for operands in [0, 1, 2] {
            for trailing in [0, 1, 2] {
                let mut part = mate_fixture("TANGENTMATEOPERATION", operands);
                part.instances
                    .get_mut(&2)
                    .unwrap()
                    .args
                    .extend(std::iter::repeat_n(super::Value::Null, trailing));
                let error = super::constraint(&part, 1).unwrap_err();
                assert!(error.contains("TANGENTMATEOPERATION"));
                assert!(KNOWN_ENTITIES
                    .binary_search(&"TANGENTMATEOPERATION")
                    .is_err());
            }
        }
    }

    #[test]
    fn known_mates_refuse_null_operands_and_non_reference_lists() {
        for value in [
            super::Value::Null,
            super::Value::List(vec![super::Value::Null]),
        ] {
            let mut part = mate_fixture("COINCIDENTMATEOPERATION", 1);
            part.instances.get_mut(&2).unwrap().args[2] = value;
            assert!(super::constraint(&part, 1)
                .unwrap_err()
                .contains("list of operands"));
        }
    }
}
