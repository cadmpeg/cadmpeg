// SPDX-License-Identifier: Apache-2.0
//! The parameter each named scalar's own record states (`docs/formats/sldprt.md`
//! §2): the class of its parameter object, written immediately before its
//! name record as a class declaration or a class token, and its value read in
//! that class's cell; and the relation class a sketch dimension's relation
//! object names with a class token.

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::iter;

use cadmpeg_core::decode::View;

use super::{
    is_class_token, COMPACT_SCALAR_HEADER, NAME_MARKER, SCALAR_HEADER, VALUE_ONLY_SCALAR_HEADER,
};
use crate::archive::{compound_opening, resolved_count};
use crate::layout::feature_input_scalar_class_prefix as prefix;
use crate::records::{
    ArchiveParameterClass, FeatureInputClass, FeatureInputLane, FeatureInputScalar,
    FeatureInputScalarRole,
};

/// The bytes of a class declaration before its name: the `ff ff 01 00`
/// marker and the u16 name length.
pub(super) const DECLARATION_PREFIX: u64 = 6;

/// The bytes of a count's i32 cell.
const COUNT_LEN: usize = 4;

/// The offset of the scalar object identifier in a scalar's trailer, after
/// three zero bytes.
const TRAILER_OBJECT_ID: usize = 3;

/// The bound below which a count trailer's scalar object identifier lies.
const COUNT_OBJECT_ID_BOUND: u32 = 1 << 24;

/// A parameter a scalar's record states: its class, and its value in that
/// class's unit.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum StatedParameter {
    /// `moLengthParameter_c`: metres.
    Length(f64),
    /// `moAngleParameter_c`: radians.
    Angle(f64),
    /// `moIntegerParameter_c`: a count, from its four-byte cell.
    Count(i32),
    /// `moScalerParameter_c`: a plain real.
    Scaler(f64),
}

impl StatedParameter {
    /// The parameter's class.
    pub(crate) fn class(self) -> ArchiveParameterClass {
        match self {
            Self::Length(_) => ArchiveParameterClass::Length,
            Self::Angle(_) => ArchiveParameterClass::Angle,
            Self::Count(_) => ArchiveParameterClass::Integer,
            Self::Scaler(_) => ArchiveParameterClass::Scaler,
        }
    }
}

/// What a scalar's own record states of its parameter.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Statement {
    /// The parameter, in the class its record states.
    Parameter(StatedParameter),
    /// The parameter, in the class a compound-file lane's own declarations
    /// alone give its class token. The stream does not state the index at
    /// which `Config-N` ends (§2.2), so reading the token as the lane's own is
    /// an assumption (open item EV-05).
    Assumed(StatedParameter),
    /// A class token whose class the decoder's sources name differently
    /// (see [`token_classes`]), so the record states no class it reads.
    Contested,
}

impl Statement {
    /// The parameter the record states, in a class read or assumed.
    pub(crate) fn parameter(self) -> Option<StatedParameter> {
        match self {
            Self::Parameter(parameter) | Self::Assumed(parameter) => Some(parameter),
            Self::Contested => None,
        }
    }
}

/// The classes of the `Config-N` map a `ResolvedFeatures` lane that states
/// a map count continues (`docs/formats/sldprt.md` §2.2), read where a walk
/// of `Config-N` reconciles with that count. The lane's own declarations
/// take the indices from the count on, and a token below it names the class
/// `Config-N` holds at that index. The map holds the class at each index
/// below the count at which the walk places one: its parameter class, or
/// `None` for a class that is no parameter class.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ConfigurationMap {
    classes: BTreeMap<u16, Option<ArchiveParameterClass>>,
    /// The map count at which `Config-N` ends.
    end: u32,
}

impl ConfigurationMap {
    /// The classes below the count `end` of `classes`, the map of a walk of
    /// `Config-N` that reconciles with `end`.
    pub(crate) fn reconciled(end: u32, classes: &BTreeMap<u32, String>) -> Self {
        Self {
            classes: classes
                .range(..end)
                .filter_map(|(&index, name)| {
                    Some((
                        u16::try_from(index).ok()?,
                        ArchiveParameterClass::from_class_name(name),
                    ))
                })
                .collect(),
            end,
        }
    }
}

/// The class a class token names, from the sources that name it.
#[derive(Debug, Clone, Copy, PartialEq)]
enum TokenClass {
    Parameter(ArchiveParameterClass),
    /// A class only a compound-file lane's own declarations give the token.
    Assumed(ArchiveParameterClass),
    Contested,
}

/// What a scalar's parameter-class slot holds.
#[derive(Debug, Clone, Copy)]
enum Slot<'a> {
    Declared(&'a str),
    Token(u16),
}

/// What each scalar of `lane` states of its parameter, by scalar id. A
/// scalar whose slot holds a class token states the class its sources give
/// that token (see [`token_classes`]): `configuration`, the classes of the
/// `Config-N` map the lane continues; the lane's declarations; and the
/// relation class declared beside the token. It is contested where they
/// name different classes, and assumed where only the declarations of a
/// compound-file lane name it. An unresolved token can also state a nonzero
/// count when its own cell framing establishes the four-byte value.
pub(crate) fn stated_parameters<'l>(
    lane: &'l FeatureInputLane,
    configuration: Option<&ConfigurationMap>,
) -> HashMap<&'l str, Statement> {
    let payload = lane.native_payload.as_slice();
    let names = lane
        .names
        .iter()
        .map(|name| (name.id.as_str(), name))
        .collect::<HashMap<_, _>>();
    // A fully framed real witnesses the compact header unless another
    // scalar establishes a different width.
    let compact_header = 'header: {
        let mut compact = false;
        for scalar in &lane.scalars {
            let Some(name) = names.get(scalar.name.as_str()) else {
                continue;
            };
            let Some(header) = usize::try_from(name.offset)
                .ok()
                .and_then(|offset| offset.checked_add(NAME_MARKER.len() + 1))
                .and_then(|offset| {
                    offset.checked_add(name.value.encode_utf16().count().checked_mul(2)?)
                })
            else {
                continue;
            };
            let Some(primary_end) = header.checked_add(SCALAR_HEADER.len()) else {
                continue;
            };
            if payload.get(header..primary_end) == Some(SCALAR_HEADER) {
                break 'header false;
            }
            let Some(short) = header.checked_add(VALUE_ONLY_SCALAR_HEADER.len()) else {
                continue;
            };
            let Some(padded) = short.checked_add(8) else {
                continue;
            };
            let scalar_offset = usize::try_from(scalar.offset).ok();
            if scalar.value.is_some()
                && (scalar_offset == Some(short)
                    || (scalar_offset == Some(padded)
                        && payload.get(short..padded) == Some(&[0; 8])))
            {
                break 'header false;
            }
            let Some(value) = header.checked_add(COMPACT_SCALAR_HEADER.len()) else {
                continue;
            };
            let Some(trailer) = value.checked_add(size_of::<f64>()) else {
                continue;
            };
            if payload.get(header..value) == Some(COMPACT_SCALAR_HEADER)
                && scalar_offset == Some(value)
                && scalar.value.is_some()
                && scalar.role != FeatureInputScalarRole::Native
                && (super::relation_records::compact_scalar_layout(payload, trailer)
                    || super::relation_records::shifted_value_only_scalar_trailer(payload, trailer))
            {
                compact = true;
            }
        }
        compact
    };
    let declarations = lane
        .classes
        .iter()
        .filter_map(|class| {
            let length = u64::try_from(class.name.len()).ok()?;
            Some((
                class
                    .offset
                    .checked_add(DECLARATION_PREFIX)?
                    .checked_add(length)?,
                class.name.as_str(),
            ))
        })
        .collect::<HashMap<_, _>>();
    let slots = lane
        .scalars
        .iter()
        .filter_map(|scalar| {
            let name = names.get(scalar.name.as_str())?.offset;
            Some((scalar, name, slot(payload, &declarations, name)?))
        })
        .collect::<Vec<_>>();
    let related = slots
        .iter()
        .filter_map(|&(_, name, slot)| match slot {
            Slot::Token(index) => Some((
                index,
                relation_parameter_class(payload, &declarations, name)?,
            )),
            Slot::Declared(_) => None,
        })
        .collect::<Vec<_>>();
    let tokens = token_classes(
        payload,
        configuration,
        resolved_count(payload).or(configuration.map(|map| map.end)),
        compound_opening(payload) && configuration.is_none(),
        &lane.classes,
        &slots,
        &related,
    );
    slots
        .into_iter()
        .filter_map(|(scalar, _, slot)| {
            let (class, assumed) = match slot {
                Slot::Declared(name) => (ArchiveParameterClass::from_class_name(name)?, false),
                Slot::Token(index) => match tokens.get(&index).copied() {
                    Some(TokenClass::Parameter(class)) => (class, false),
                    Some(TokenClass::Assumed(ArchiveParameterClass::Integer))
                        if scalar.value.is_none() =>
                    {
                        return framed_count(payload, scalar, compact_header)
                            .map(|count| (scalar.id.as_str(), Statement::Parameter(count)));
                    }
                    Some(TokenClass::Assumed(class)) => (class, true),
                    Some(TokenClass::Contested) => {
                        return Some((scalar.id.as_str(), Statement::Contested))
                    }
                    None => {
                        return framed_count(payload, scalar, compact_header)
                            .map(|count| (scalar.id.as_str(), Statement::Parameter(count)))
                    }
                },
            };
            if assumed && scalar.value.is_none() {
                return None;
            }
            let stated = stated(payload, scalar, class)?;
            Some((
                scalar.id.as_str(),
                if assumed {
                    Statement::Assumed(stated)
                } else {
                    Statement::Parameter(stated)
                },
            ))
        })
        .collect()
}

/// A count with a directly framed cell, or a compact-header cell
/// where another scalar establishes that header. A zero prefix alone can
/// also be the low half of a real cell, so a zero count needs the class that
/// the walk of the lane gives its object.
fn framed_count(
    payload: &[u8],
    scalar: &FeatureInputScalar,
    compact_header: bool,
) -> Option<StatedParameter> {
    let offset = usize::try_from(scalar.offset).ok()?;
    let cell = count_cell(payload, offset)?;
    if scalar.value.is_some()
        || scalar.object_id.is_none()
        || scalar
            .archive_class
            .is_some_and(|class| class != ArchiveParameterClass::Integer)
        || (cell != offset && !(compact_header && cell == offset.checked_add(COUNT_LEN)?))
        || ambiguous_count_cell(payload, offset)
    {
        return None;
    }
    let count = View::i32_le_at(payload, cell)?;
    let classed = scalar.archive_class == Some(ArchiveParameterClass::Integer);
    (count != 0 || classed).then_some(StatedParameter::Count(count))
}

/// Recover real cells only when their class is proved by this lane alone.
/// A counted lane can depend on the separate configuration map, which a
/// retained native lane cannot replay on its own.
pub(crate) fn recover_lane_real_cells(lane: &mut FeatureInputLane) {
    if crate::archive::resolved_count(&lane.native_payload).is_some()
        || lane.scalars.iter().all(|scalar| scalar.value.is_some())
    {
        return;
    }
    let values = stated_parameters(lane, None)
        .into_iter()
        .filter_map(|(id, statement)| match statement {
            Statement::Parameter(
                StatedParameter::Length(value)
                | StatedParameter::Angle(value)
                | StatedParameter::Scaler(value),
            ) => Some((id.to_owned(), value)),
            _ => None,
        })
        .collect::<HashMap<_, _>>();
    for scalar in &mut lane.scalars {
        if scalar.value.is_none() && scalar.object_id.is_some() {
            scalar.value = values
                .get(&scalar.id)
                .and_then(|value| cadmpeg_ir::scalar::FiniteReal::new(*value));
        }
    }
}

/// The parameter class of the relation class declared in place before the
/// parameter-class token of the name record at `name` (§2): its declaration
/// ends where the token form's relation token ends, at prefix +2, and the
/// zero u32 follows it. `None` where no relation class of a stated kind is
/// declared there.
fn relation_parameter_class(
    payload: &[u8],
    declarations: &HashMap<u64, &str>,
    name: u64,
) -> Option<ArchiveParameterClass> {
    let start = usize::try_from(name).ok()?.checked_sub(prefix::LEN)?;
    let relation_end = start.checked_add(prefix::ZERO)?;
    let zero = payload.get(relation_end..start.checked_add(prefix::PARAMETER_CLASS_TOKEN)?)?;
    if zero.iter().any(|&byte| byte != 0) {
        return None;
    }
    relation_kind(declarations.get(&u64::try_from(relation_end).ok()?)?)
}

/// The parameter class of a sketch dimension whose relation class is `name`
/// (§2).
pub(super) fn relation_kind(name: &str) -> Option<ArchiveParameterClass> {
    Some(match name {
        "sgPntPntDist"
        | "sgLLDist"
        | "sgPntLineDist"
        | "sgPntPntHorDist"
        | "sgPntPntVertDist"
        | "sgPntLineHorDist"
        | "sgPntLineVertDist"
        | "sgOffsetDim"
        | "sgSkOffsetDim"
        | "sgPoint3DPlaneDist"
        | "sgLine3DPlaneDist"
        | "sg3DPlane3DPlaneDist"
        | "sgCircleDim" => ArchiveParameterClass::Length,
        "sgAnglDim" | "sgValG3Dim" => ArchiveParameterClass::Angle,
        "sgCircularPattCntDim" | "sgLinearPattCntDim" => ArchiveParameterClass::Integer,
        _ => return None,
    })
}

/// Whether `name` is a class of the relation slot of a sketch dimension's
/// relation object (§2).
fn takes_relation_slot(name: &str) -> bool {
    relation_kind(name).is_some() || matches!(name, "sgArcLenDist" | "sgBsOrdHDim" | "sgBsOrdVDim")
}

/// The relation class that the relation-class token of each display or
/// driving scalar of a feature in `features` names (§2), by scalar id. The
/// lane's own class tokens of those relation slots and of the parameter
/// slots of its display and driving scalars, ascending, map onto the lane's
/// declarations of the classes that take those slots, in stream order, with
/// each token first used after its declaration and given a class of its own
/// slot. A token to which every such mapping gives one declaration names
/// that declaration's class. A compound-file lane does not state which
/// tokens are its own (open item EV-05); every token of it is read as its
/// own, and a relation class named there holds only where the sketch points
/// of its dimension measure the dimension's value.
pub(super) fn token_relation_classes<'l>(
    lane: &'l FeatureInputLane,
    features: &HashSet<&str>,
) -> HashMap<&'l str, &'l FeatureInputClass> {
    let payload = lane.native_payload.as_slice();
    let held = resolved_count(payload);
    let name_offsets = lane
        .names
        .iter()
        .map(|name| (name.id.as_str(), name.offset))
        .collect::<HashMap<_, _>>();
    let parameter_declarations = lane
        .classes
        .iter()
        .filter(|class| ArchiveParameterClass::from_class_name(&class.name).is_some())
        .filter_map(|class| {
            let length = u64::try_from(class.name.len()).ok()?;
            Some((
                class
                    .offset
                    .checked_add(DECLARATION_PREFIX)?
                    .checked_add(length)?,
                class.offset,
            ))
        })
        .collect::<HashMap<_, _>>();
    let tokens = lane
        .scalars
        .iter()
        .filter(|scalar| {
            matches!(
                scalar.role,
                FeatureInputScalarRole::Driving | FeatureInputScalarRole::Display
            ) && scalar
                .feature_ref
                .as_deref()
                .is_some_and(|feature| features.contains(feature))
        })
        .filter_map(|scalar| {
            let name = *name_offsets.get(scalar.name.as_str())?;
            let token = relation_token(payload, &parameter_declarations, name)?;
            held.is_none_or(|count| u32::from(token) >= count)
                .then_some((scalar.id.as_str(), name, token))
        })
        .collect::<Vec<_>>();
    let mut first_use = BTreeMap::<u16, (u64, ClassSlot)>::new();
    for &(_, name, token) in &tokens {
        first_use
            .entry(token)
            .and_modify(|(first, _)| *first = (*first).min(name))
            .or_insert((name, ClassSlot::Relation));
    }
    let ends = lane
        .classes
        .iter()
        .filter_map(|class| Some((declaration_end(class)?, class.name.as_str())))
        .collect::<HashMap<_, _>>();
    let mut parameter_use = BTreeMap::<u16, u64>::new();
    let mut framed = BTreeSet::new();
    for scalar in &lane.scalars {
        let Some(&name) = name_offsets.get(scalar.name.as_str()) else {
            continue;
        };
        let Some(Slot::Token(token)) = slot(payload, &ends, name) else {
            continue;
        };
        if held.is_some_and(|count| u32::from(token) < count) {
            continue;
        }
        parameter_use
            .entry(token)
            .and_modify(|first| *first = (*first).min(name))
            .or_insert(name);
        if matches!(
            scalar.role,
            FeatureInputScalarRole::Driving | FeatureInputScalarRole::Display
        ) {
            framed.insert(token);
        }
    }
    for (token, name) in parameter_use {
        if !framed.contains(&token) {
            continue;
        }
        if first_use
            .insert(token, (name, ClassSlot::Parameter))
            .is_some()
        {
            return HashMap::new();
        }
    }
    let mut declared = lane
        .classes
        .iter()
        .filter_map(|class| {
            if takes_relation_slot(&class.name) {
                Some((class, ClassSlot::Relation))
            } else {
                ArchiveParameterClass::from_class_name(&class.name)
                    .map(|_| (class, ClassSlot::Parameter))
            }
        })
        .collect::<Vec<_>>();
    declared.sort_by_key(|(class, _)| class.offset);
    let redeclared = declared.iter().enumerate().any(|(index, (class, _))| {
        declared[..index]
            .iter()
            .any(|(earlier, _)| earlier.name == class.name)
    });
    if redeclared {
        return HashMap::new();
    }
    let ordered = first_use
        .into_iter()
        .map(|(token, (first, slot))| (token, first, slot))
        .collect::<Vec<_>>();
    let named = ordered
        .iter()
        .zip(only_assignments(
            ordered.len(),
            declared.len(),
            |token, declaration| {
                let (_, first_use, slot) = ordered[token];
                let (class, taken) = declared[declaration];
                taken == slot && class.offset < first_use
            },
        ))
        .filter_map(|(&(token, _, slot), declaration)| {
            (slot == ClassSlot::Relation).then_some((token, declared[declaration?].0))
        })
        .collect::<HashMap<_, _>>();
    tokens
        .into_iter()
        .filter_map(|(scalar, _, token)| Some((scalar, *named.get(&token)?)))
        .collect()
}

/// The relation-class token of the relation object before the name record
/// at `name` (§2): at prefix +0, followed by the zero u32, where the
/// parameter class at prefix +6 is a token or a declaration that ends at the
/// name record. `parameter_declarations` holds the offset of each
/// parameter-class declaration by its end.
fn relation_token(
    payload: &[u8],
    parameter_declarations: &HashMap<u64, u64>,
    name: u64,
) -> Option<u16> {
    let parameter = match parameter_declarations.get(&name) {
        Some(&declaration) => declaration,
        None => {
            name.checked_sub(u64::try_from(prefix::LEN - prefix::PARAMETER_CLASS_TOKEN).ok()?)?
        }
    };
    let start = usize::try_from(parameter)
        .ok()?
        .checked_sub(prefix::PARAMETER_CLASS_TOKEN)?;
    let token = View::u16_le_at(payload, start.checked_add(prefix::RELATION_CLASS_TOKEN)?)?;
    let zero = View::u32_le_at(payload, start.checked_add(prefix::ZERO)?)?;
    (is_class_token(token) && zero == 0).then_some(token & 0x7fff)
}

/// The slot of a sketch dimension's relation object that a class takes (§2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ClassSlot {
    Relation,
    Parameter,
}

/// The offset at which the class declaration `class` ends.
pub(super) fn declaration_end(class: &FeatureInputClass) -> Option<u64> {
    class
        .offset
        .checked_add(DECLARATION_PREFIX)?
        .checked_add(u64::try_from(class.name.len()).ok()?)
}

/// Whether an order-preserving assignment admits every token.
pub(super) fn has_assignment(
    tokens: usize,
    declarations: usize,
    fits: impl Fn(usize, usize) -> bool,
) -> bool {
    let mut next = 0;
    for token in 0..tokens {
        let Some(declaration) = (next..declarations).find(|&declaration| fits(token, declaration))
        else {
            return false;
        };
        next = declaration + 1;
    }
    true
}

/// For each of `tokens` class tokens, ascending by index, the one of
/// `declarations` declarations, in stream order, that every order-preserving
/// assignment gives it, where `fits` admits each token and its declaration;
/// `None` where the assignments differ or none exists.
pub(super) fn only_assignments(
    tokens: usize,
    declarations: usize,
    fits: impl Fn(usize, usize) -> bool,
) -> Vec<Option<usize>> {
    // `forward[t][d]`: the tokens up to `t` have an assignment that gives
    // `t` the declaration `d`; `backward[t][d]`: the tokens from `t` on.
    let mut forward = Vec::<Vec<bool>>::new();
    for token in 0..tokens {
        let previous = forward.last();
        let mut earlier = previous.is_none();
        let row = (0..declarations)
            .map(|declaration| fits(token, declaration))
            .zip(
                previous
                    .into_iter()
                    .flatten()
                    .copied()
                    .chain(iter::repeat(false)),
            )
            .map(|(fit, reached)| {
                let here = earlier && fit;
                earlier |= reached;
                here
            })
            .collect();
        forward.push(row);
    }
    let mut backward = Vec::<Vec<bool>>::new();
    for token in (0..tokens).rev() {
        let next = backward.last();
        let mut later = next.is_none();
        let mut row = (0..declarations)
            .map(|declaration| fits(token, declaration))
            .rev()
            .zip(
                next.into_iter()
                    .flat_map(|row| row.iter().rev())
                    .copied()
                    .chain(iter::repeat(false)),
            )
            .map(|(fit, reached)| {
                let here = later && fit;
                later |= reached;
                here
            })
            .collect::<Vec<_>>();
        row.reverse();
        backward.push(row);
    }
    backward.reverse();
    forward
        .iter()
        .zip(&backward)
        .map(|(forward, backward)| {
            let mut both = forward
                .iter()
                .zip(backward)
                .enumerate()
                .filter(|&(_, (&forward, &backward))| forward && backward)
                .map(|(declaration, _)| declaration);
            match (both.next(), both.next()) {
                (Some(declaration), None) => Some(declaration),
                _ => None,
            }
        })
        .collect()
}

/// The parameter-class slot before the name record at `name`: a declaration
/// that ends there, else the class token in the slot.
fn slot<'a>(payload: &[u8], declarations: &HashMap<u64, &'a str>, name: u64) -> Option<Slot<'a>> {
    if let Some(declared) = declarations.get(&name) {
        return Some(Slot::Declared(declared));
    }
    let start = usize::try_from(name)
        .ok()?
        .checked_sub(prefix::LEN - prefix::PARAMETER_CLASS_TOKEN)?;
    let token = View::u16_le_at(payload, start)?;
    is_class_token(token).then_some(Slot::Token(token & 0x7fff))
}

/// Whether the parameter-class token before the name record at `name` follows
/// the head of a feature dimension's display object (§2): that object's class
/// token at prefix +0 and the u32 `1` or `2` at prefix +2.
fn follows_feature_display(payload: &[u8], name: u64) -> bool {
    let start = usize::try_from(name)
        .ok()
        .and_then(|name| name.checked_sub(prefix::LEN));
    let field = |offset: usize| start.and_then(|start| start.checked_add(offset));
    field(prefix::RELATION_CLASS_TOKEN)
        .and_then(|at| View::u16_le_at(payload, at))
        .is_some_and(is_class_token)
        && field(prefix::ZERO)
            .and_then(|at| View::u32_le_at(payload, at))
            .is_some_and(|word| matches!(word, 1 | 2))
}

/// The value of `scalar` in the cell of `class`.
fn stated(
    payload: &[u8],
    scalar: &FeatureInputScalar,
    class: ArchiveParameterClass,
) -> Option<StatedParameter> {
    let real = || {
        scalar
            .value
            .map(cadmpeg_ir::scalar::FiniteReal::get)
            .or_else(|| {
                let offset = usize::try_from(scalar.offset).ok()?;
                let trailer = offset.checked_add(size_of::<f64>())?;
                if !count_trailer(payload, trailer)
                    && !super::scalars::class_reference_trailer(payload, trailer)
                {
                    return None;
                }
                View::f64_le_at(payload, offset).filter(|value| value.is_finite())
            })
    };
    Some(match class {
        ArchiveParameterClass::Length => StatedParameter::Length(real()?),
        ArchiveParameterClass::Angle => StatedParameter::Angle(real()?),
        ArchiveParameterClass::Scaler => StatedParameter::Scaler(real()?),
        ArchiveParameterClass::Integer => {
            let offset = usize::try_from(scalar.offset).ok()?;
            if ambiguous_count_cell(payload, offset) {
                return None;
            }
            StatedParameter::Count(View::i32_le_at(payload, count_cell(payload, offset)?)?)
        }
    })
}

/// The offset of the i32 count of an `moIntegerParameter_c` scalar framed at
/// `value`, the end of a 14-byte value-only header. Behind the 18-byte
/// compact header, whose last four bytes are zero, the count follows those
/// four bytes; each count's trailer begins after the count. `None` unless a
/// trailer begins at the cell's +4 and none at its +8 (`docs/formats/sldprt.md`
/// §2): a padded value-only scalar frames an eight-byte f64 cell there, whose
/// low half is no count.
pub(super) fn count_cell(payload: &[u8], value: usize) -> Option<usize> {
    let header = value.checked_sub(VALUE_ONLY_SCALAR_HEADER.len())?;
    let compact = header.checked_add(COMPACT_SCALAR_HEADER.len())?;
    let behind_compact_header = payload.get(header..compact) == Some(COMPACT_SCALAR_HEADER)
        && !count_trailer(payload, value.checked_add(COUNT_LEN)?)
        && count_trailer(payload, compact.checked_add(COUNT_LEN)?);
    let cell = if behind_compact_header {
        compact
    } else {
        value
    };
    (count_trailer(payload, cell.checked_add(COUNT_LEN)?)
        && !count_trailer(payload, cell.checked_add(size_of::<f64>())?))
    .then_some(cell)
}

/// A zero prefix can frame a short count and also a later count and trailer.
/// Neither candidate owns the scalar without further evidence.
pub(super) fn ambiguous_count_cell(payload: &[u8], value: usize) -> bool {
    let Some(later) = value.checked_add(8) else {
        return false;
    };
    payload.get(value..later) == Some(&[0; 8])
        && View::i32_le_at(payload, later).is_some_and(|count| count != 0)
        && later
            .checked_add(COUNT_LEN)
            .is_some_and(|trailer| count_trailer(payload, trailer))
        && count_cell(payload, value).is_some()
}

/// Whether a count's trailer begins at `at`: three zero bytes, then the
/// nonzero scalar object identifier, below 2^24.
pub(super) fn count_trailer(payload: &[u8], at: usize) -> bool {
    let Some(id_at) = at.checked_add(TRAILER_OBJECT_ID) else {
        return false;
    };
    payload.get(at..id_at) == Some(&[0, 0, 0])
        && View::u32_le_at(payload, id_at).is_some_and(|id| id != 0 && id < COUNT_OBJECT_ID_BOUND)
}

/// The class each class-token index of the lane's parameter slots names,
/// from three sources, none of which outranks another:
///
/// - for a token below the stream's opening map count `stated`, a class
///   `Config-N` holds, the class the reconciled walk of `Config-N` places at
///   that index, where `configuration` holds one (see [`ConfigurationMap`]);
/// - for the lane's other tokens, its declarations (see
///   [`declared_token_classes`]);
/// - for any token, the relation class declared beside it, `related`.
///
/// A token that every source naming it gives one parameter class has that
/// class. A token at which the walk places a class that is no parameter
/// class, and that no other source names, names none. A token the sources
/// give different classes is contested. A `compound` lane, a compound-file
/// lane, continues the `Config-N` map without stating its count, so every
/// token joins the order rule over its declarations as the lane's own; a
/// token only that rule names has its class by that assumption.
fn token_classes(
    payload: &[u8],
    configuration: Option<&ConfigurationMap>,
    stated: Option<u32>,
    compound: bool,
    classes: &[FeatureInputClass],
    slots: &[(&FeatureInputScalar, u64, Slot<'_>)],
    related: &[(u16, ArchiveParameterClass)],
) -> HashMap<u16, TokenClass> {
    let held = |index: u16| stated.is_some_and(|count| u32::from(index) < count);
    let own = slots
        .iter()
        .copied()
        .filter(|&(_, _, slot)| matches!(slot, Slot::Token(index) if !held(index)))
        .collect::<Vec<_>>();
    let used = slots
        .iter()
        .filter_map(|&(_, _, slot)| match slot {
            Slot::Token(index) => Some(index),
            Slot::Declared(_) => None,
        })
        .collect::<BTreeSet<_>>();
    let walked = configuration
        .into_iter()
        .flat_map(|configuration| &configuration.classes)
        .filter(|&(&index, _)| used.contains(&index))
        .map(|(&index, &class)| (index, class, false));
    let ordered = declared_token_classes(payload, classes, &own)
        .into_iter()
        .map(|(index, class)| (index, Some(class), compound));
    let related = related
        .iter()
        .map(|&(index, class)| (index, Some(class), false));
    let mut claims = HashMap::<u16, Vec<(Option<ArchiveParameterClass>, bool)>>::new();
    for (index, claim, assumed) in walked.chain(ordered).chain(related) {
        claims.entry(index).or_default().push((claim, assumed));
    }
    claims
        .into_iter()
        .filter_map(|(index, claims)| {
            let (&(first, _), rest) = claims.split_first()?;
            if rest.iter().any(|&(claim, _)| claim != first) {
                return Some((index, TokenClass::Contested));
            }
            let class = first?;
            Some((
                index,
                if claims.iter().all(|&(_, assumed)| assumed) {
                    TokenClass::Assumed(class)
                } else {
                    TokenClass::Parameter(class)
                },
            ))
        })
        .collect()
}

/// The parameter class the lane's declarations give each class-token index
/// of `slots`. Declarations take ascending indices in stream order, and a
/// token follows its class's declaration. The tokens of driving and display
/// scalars and of the scalars of feature dimensions (see
/// [`follows_feature_display`]), ascending, are given the lane's
/// parameter-class declarations, in stream order, such that both orders agree
/// and each token is first used after its declaration. A token to which every
/// such assignment gives one class has that class; a token the assignments
/// disagree on, or that no assignment exists for, is not named.
fn declared_token_classes(
    payload: &[u8],
    classes: &[FeatureInputClass],
    slots: &[(&FeatureInputScalar, u64, Slot<'_>)],
) -> HashMap<u16, ArchiveParameterClass> {
    let mut first_use = BTreeMap::<u16, u64>::new();
    let mut framed = BTreeSet::new();
    for &(scalar, name, slot) in slots {
        let Slot::Token(index) = slot else {
            continue;
        };
        first_use
            .entry(index)
            .and_modify(|first| *first = (*first).min(name))
            .or_insert(name);
        if matches!(
            scalar.role,
            FeatureInputScalarRole::Driving | FeatureInputScalarRole::Display
        ) || (scalar.object_id.is_some() && follows_feature_display(payload, name))
        {
            framed.insert(index);
        }
    }
    let tokens = framed
        .into_iter()
        .filter_map(|index| Some((index, *first_use.get(&index)?)))
        .collect::<Vec<_>>();
    if tokens.is_empty() {
        return HashMap::new();
    }
    let mut declared = classes
        .iter()
        .filter_map(|class| {
            Some((
                class.offset,
                ArchiveParameterClass::from_class_name(&class.name)?,
            ))
        })
        .collect::<Vec<_>>();
    declared.sort_by_key(|&(offset, _)| offset);
    let redeclared = declared.iter().enumerate().any(|(index, &(_, class))| {
        declared[..index]
            .iter()
            .any(|&(_, earlier)| earlier == class)
    });
    if redeclared {
        return HashMap::new();
    }
    let mut found = Vec::new();
    assignments(&tokens, &declared, 0, &mut Vec::new(), &mut found);
    let Some((first, others)) = found.split_first() else {
        return HashMap::new();
    };
    tokens
        .iter()
        .enumerate()
        .filter(|&(position, _)| {
            others
                .iter()
                .all(|other| other[position] == first[position])
        })
        .map(|(position, &(index, _))| (index, declared[first[position]].1))
        .collect()
}

/// Add to `found` the order-preserving assignments of tokens to declarations
/// that extend `chosen`, the declarations of the first `chosen.len()` tokens,
/// with declarations from `from` on. The declarations name distinct
/// parameter classes, so there are at most four, and at most six assignments.
fn assignments(
    tokens: &[(u16, u64)],
    declared: &[(u64, ArchiveParameterClass)],
    from: usize,
    chosen: &mut Vec<usize>,
    found: &mut Vec<Vec<usize>>,
) {
    let Some(&(_, first_use)) = tokens.get(chosen.len()) else {
        found.push(chosen.clone());
        return;
    };
    for (index, &(offset, _)) in declared.iter().enumerate().skip(from) {
        if offset < first_use {
            chosen.push(index);
            assignments(tokens, declared, index + 1, chosen, found);
            chosen.pop();
        }
    }
}

#[cfg(test)]
mod tests;
