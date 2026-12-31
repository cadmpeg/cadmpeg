// SPDX-License-Identifier: Apache-2.0
//! The part's parameters (§5.12): each dimension of a feature-tree node is a
//! model parameter owned by its feature, and each global variable of the
//! equations folder is a user parameter.
//!
//! A dimension whose text is one literal holds a `Neutral` expression that
//! keeps the literal's authored unit. A parameter whose text is one
//! reference to a parameter of its kind holds that reference as a `Neutral`
//! link (§5.13). [`link_bare_references`] keeps as text, beside its unplaced
//! reference, a text that is one reference to a parameter whose kind differs
//! or is not read, and `equations::bare_references` states its unit-blind tree where that
//! tree is one reference or the document's values confirm it. Any other
//! text is a `Source` expression in the `SolidWorks` dialect, its references
//! to parameters as reference tokens. A value is the cache the file stores:
//! the value of the scalar record the dimension is bound to where it is the
//! literal's number, else the literal, the dimension's stored `Value`, or the
//! value the decoder read from a record that stores it in a stated unit.
//!
//! Keywords displays a dimension's number in the document's length unit or
//! in degrees, with no unit (`docs/formats/sldprt.md`). Where the root
//! definition states its length unit, a length dimension whose text is such
//! a display is a literal in that unit, and an angle dimension's a literal
//! in degrees (§5.12): the stored value where a record stores one, else the
//! displayed number, which Keywords rounds to the display precision and the
//! `design.parameter-display-rounded` note names. Where it states none, a
//! length display is no cache (§5.13). A parameter that a reference
//! dimension binds is `Driven` and keeps its value (§6.1). A dimension's kind is the quantity its stored record states: the
//! archive class of the `ResolvedFeatures` scalar it is bound to and the
//! parameter class that scalar's own record states (where the two differ,
//! the dimension is read as one no record types), the kind the decoder's
//! own parameter took from a record, a relation, or the feature, or the
//! quantity of the sketch or feature dimension that binds it. A bare display
//! that none of these types takes the class and stored value of the scalar
//! its feature holds under its name, where that value shows the display
//! (Rule H1): a length at the part's length precision, where its units table
//! states one, as Keywords rounds a length to that many places whether it
//! drops trailing zeros or keeps them. A bare display that rounds the length
//! the equation manager stores beside the dimension at that precision takes
//! that length where the line that drives the dimension, evaluated over the
//! values stored beside its names, gives it, unless the decoder bound it to a
//! PMI record. A bare display of a dimension whose kind one of these sources
//! gives as a length or an angle, that none of these values takes and that
//! is bound to no PMI record and confirmed by no manager line, takes the
//! real of a scalar its feature holds under its name whose record states
//! no class, read in metres or radians, where that real shows the display
//! and every scalar under the name that shows the display, of that class or
//! of no class, stores one number; an angle display without decimals shows
//! its number exactly. That real states the class where it shows the display
//! in one reading only: as metres in the part's length unit, as radians in
//! degrees, or as itself. The `design.parameter-class-unread` note names it
//! where no scalar that shows the display states that class and the real
//! shows the display in more than one reading. A
//! dimension whose kind no record states keeps the number its bound scalar
//! stores, as a `Native` kind holds it (§5.12). The
//! `design.parameter-value-unread` note names each dimension whose text is a
//! bare number and that still has no value.
//!
//! A dimension that the history does not name and that the decoder read from
//! another record (a `ResolvedFeatures` scalar, a PMI dimension, a Move Face
//! translation) is a parameter of its feature under the decoder's id, its
//! literal the stored value (§5.12). A feature-tree node outside the timeline
//! (the annotations node, a detail folder) holds a parameter for each dimension
//! its own record lists and for each dimension the decoder read from another
//! record, and no such parameter has an owner that §5.12 types: the design
//! states none of them and the `design.parameter-owner-outside-timeline` note
//! names each. Its other parameter keys are the fields of its own record
//! (`docs/formats/sldprt.md` §2), which state no parameter, and its native
//! record keeps their values.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use crate::history::literals::literal;
use crate::history::literals::without_own_name;
use std::collections::{BTreeMap, HashMap, HashSet};
use std::ops::Range;

use cadmpeg_core::text::{NamedCount, NonBlankString};
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::dimension::{ParameterRef, RefTarget};
use cadmpeg_ir::design::expr::{Expression, ExpressionDialect, Neutral, Node};
use cadmpeg_ir::design::ids::{FeatureId, ParameterId};
use cadmpeg_ir::design::parameter::{
    DesignParameter, DimensionDisplay, ParameterDefinition, ParameterOwner, ParameterValue,
};
use cadmpeg_ir::design::units::{Quantity, Unit, UnitSymbol, ValueKind};
use cadmpeg_ir::ids::ProductDefinitionId;
use cadmpeg_ir::native::native_record_id;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::FiniteReal;

use super::tree::Timeline;
use crate::design_read::parameters::Parameter;
use crate::equation::{self, Naming, ParameterNames};
use crate::history::literals::{
    conic_rho_number, dimension_display, DimensionText, DisplayNumber, EPS_STORED_DISPLAY,
};
use crate::history::parameters::eval::exact_integer_f64;
use crate::history::parameters::{native_parameter_is_length, parse_native_parameter_literal};
use crate::history::project::{
    neutral_feature_id, neutral_parameter_id, projected_parameter_names,
};
use crate::loss::SldprtLossCode;
use crate::records::{
    ArchiveParameterClass, Feature, FeatureContent, FeatureHistory, FeatureInputLane,
    FeatureInputScalarRole, HistoryFeatures,
};
use crate::resolved_features::assembly::ConfigurationMaps;
use crate::resolved_features::parameter_classes::{stated_parameters, StatedParameter, Statement};
use crate::resolved_features::relation_geometry::is_reference_relation_parameter;
use crate::resolved_features::scalars::stating;
use crate::resolved_features::stream_votes::StreamVotes;
use crate::sole::{sole, unanimous_by};
use crate::stored::NATIVE_TO_IR;

const UNREAD_KIND: &str = "sldprt:dimension";

/// How far a stored value can lie from the number of a text with a unit, relative to the number.
const EPS_SHOWN_VALUE: f64 = 1.0e-6;

/// Parameters one loss names, where every parameter is named.
const PARAMETERS_PER_NOTE: usize = 8;

pub(super) struct Decoded<'a> {
    pub(super) parameters: HashMap<&'a str, &'a Parameter>,
    pub(super) classes: HashMap<&'a str, Option<ArchiveParameterClass>>,
    pub(super) stated: HashMap<&'a str, Statement>,
    pub(super) named: HashMap<(&'a str, &'a str), Vec<NamedScalar>>,
    pub(super) numbered: HashSet<(&'a str, &'a str)>,
    pub(super) shown: HashSet<(&'a str, &'a str)>,
    pub(super) loose: HashSet<(&'a str, &'a str)>,
    /// Scalars of the name of a dimension that its feature does not hold.
    pub(super) by_name: HashMap<(&'a str, &'a str), Vec<NamedScalar>>,
    /// The streams that the scalars come from.
    pub(super) lanes: &'a [FeatureInputLane],
    /// Settles a stored value that the streams state differently.
    pub(super) votes: StreamVotes,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(super) struct NamedScalar {
    pub(super) stated: Option<Statement>,
    pub(super) role: FeatureInputScalarRole,
    /// The place of its stream among the lanes, where a stream holds it.
    pub(super) stream: Option<usize>,
    pub(super) value: Option<f64>,
    pub(super) class: Option<ArchiveParameterClass>,
}

impl<'a> Decoded<'a> {
    pub(super) fn new(
        parameters: &'a [Parameter],
        lanes: &'a [FeatureInputLane],
        configuration_maps: &ConfigurationMaps,
    ) -> Self {
        let mut classes = HashMap::new();
        for scalar in lanes.iter().flat_map(|lane| &lane.scalars) {
            let Some(class) = scalar.archive_class else {
                continue;
            };
            classes
                .entry(scalar.id.as_str())
                .and_modify(|existing: &mut Option<ArchiveParameterClass>| {
                    if *existing != Some(class) {
                        *existing = None;
                    }
                })
                .or_insert(Some(class));
        }
        let mut stated = HashMap::new();
        let mut named = HashMap::<_, Vec<_>>::new();
        for (stream, lane) in lanes.iter().enumerate() {
            let lane_stated = stated_parameters(lane, configuration_maps.get(&lane.id));
            let names = crate::resolved_features::scalars::name_values(lane);
            for scalar in &lane.scalars {
                let (Some(feature), Some(&name)) = (
                    scalar.feature_ref.as_deref(),
                    names.get(scalar.name.as_str()),
                ) else {
                    continue;
                };
                named.entry((feature, name)).or_default().push(NamedScalar {
                    stated: lane_stated.get(scalar.id.as_str()).copied(),
                    role: scalar.role,
                    stream: Some(stream),
                    value: scalar.value.map(FiniteReal::get),
                    class: scalar.archive_class,
                });
            }
            stated.extend(lane_stated);
        }
        Self {
            parameters: parameters
                .iter()
                .map(|parameter| (parameter.id.as_str(), parameter))
                .collect(),
            classes,
            stated,
            named,
            numbered: HashSet::new(),
            shown: HashSet::new(),
            loose: HashSet::new(),
            by_name: HashMap::new(),
            lanes,
            votes: StreamVotes::default(),
        }
    }

    /// Whether a scalar that the feature `feature` holds under `name` states the value `read` of the
    /// kind `kind`, which a text gives with its unit.
    fn confirms(&self, feature: &str, name: &str, kind: &ValueKind, read: &ParameterValue) -> bool {
        let scalars = self.named.get(&(feature, name)).into_iter().flatten();
        let stated = scalars.filter_map(|scalar| typed(scalar.stated?.parameter()?));
        let mut stated = stated.filter(|(own, _)| own == kind);
        stated.any(|(_, value)| match (&value, read) {
            (ParameterValue::Number(stored), ParameterValue::Number(read)) => {
                (stored.get() - read.get()).abs() <= EPS_SHOWN_VALUE * read.get().abs().max(1.0)
            }
            (stored, read) => stored == read,
        })
    }

    /// The dimensions that show the number of a scalar that their record holds under their name.
    /// A record can also hold a scalar of a hidden dimension under that name.
    pub(super) fn own_dimensions(
        &self,
        histories: &'a [FeatureHistory],
        unit: Option<UnitSymbol>,
        places: Option<u32>,
    ) -> HashSet<(&'a str, &'a str)> {
        let records = histories.iter().flat_map(|history| &history.features);
        let dimensions = records.flat_map(|record| {
            let dimensions = record.parameters.iter();
            dimensions.map(|(name, text)| ((record.id.as_str(), name.as_str()), text))
        });
        let own = dimensions.filter(|(dimension, text)| {
            let mut scalars = self.named.get(dimension).into_iter().flatten();
            let Some(display) = DisplayNumber::of(text) else {
                return match literal(text, false) {
                    Some((_, kind, value)) => {
                        self.confirms(dimension.0, dimension.1, &kind, &value)
                    }
                    None => scalars.next().is_some(),
                };
            };
            scalars.any(|scalar| {
                let shows = |stated| agrees(stated, display, unit, places) != Some(false);
                match (scalar.stated, scalar.value) {
                    (Some(stated), _) => stated.parameter().is_some_and(shows),
                    (None, Some(value)) => {
                        shows(StatedParameter::Length(value))
                            || shows(StatedParameter::Angle(value))
                            || shows(StatedParameter::Scaler(value))
                    }
                    (None, None) => false,
                }
            })
        });
        own.map(|(dimension, _)| dimension).collect()
    }

    fn dimension(
        &self,
        id: &ParameterId,
        name: &str,
        display: Option<DisplayNumber>,
        unit: Option<UnitSymbol>,
        places: Option<u32>,
    ) -> Result<Option<Typed>, Unvalued> {
        use crate::design_read::parameters::ParameterValue as Stored;
        let Some(parameter) = self.parameter(id, name) else {
            return Ok(None);
        };
        let scalar = parameter.native_ref.as_deref();
        let archive = scalar.and_then(|scalar| self.classes.get(scalar).copied().flatten());
        let (stated, assumed) = match scalar.and_then(|scalar| self.stated.get(scalar)) {
            Some(Statement::Contested) => return Err(Unvalued::ClassesDisagree),
            Some(Statement::Parameter(stated)) => (Some(*stated), false),
            Some(Statement::Assumed(stated)) => (Some(*stated), true),
            None => (None, false),
        };
        if archive
            .zip(stated)
            .is_some_and(|(archive, stated)| archive != stated.class())
        {
            return Err(Unvalued::ClassesDisagree);
        }
        let stated = stated.filter(|stated| {
            display.is_none_or(|display| agrees(*stated, display, unit, places) != Some(false))
        });
        let assumed = assumed && archive.is_none() && stated.is_some();
        let class = archive.or(stated.map(StatedParameter::class));
        let kind = match (class, &parameter.value) {
            (Some(ArchiveParameterClass::Length), _) | (None, Some(Stored::Length(_))) => {
                ValueKind::Quantity(Quantity::LENGTH)
            }
            (Some(ArchiveParameterClass::Angle), _) | (None, Some(Stored::Angle(_))) => {
                ValueKind::Quantity(Quantity::ANGLE)
            }
            (Some(ArchiveParameterClass::Integer), _) => ValueKind::Integer,
            (Some(ArchiveParameterClass::Scaler), _) => ValueKind::Quantity(Quantity::REAL),
            (None, _) => return Ok(None),
        };
        let value = parameter
            .value
            .clone()
            .filter(|_| stored(parameter, display.map(|display| display.number)))
            .and_then(|value| typed_cache(&kind, value))
            .or_else(|| {
                stated
                    .and_then(typed)
                    .filter(|(stated, _)| *stated == kind)
                    .map(|(_, value)| value)
            });
        Ok(Some(Typed {
            kind,
            value,
            assumed,
            by_scalar: false,
        }))
    }

    fn named_dimension(
        &self,
        feature: &str,
        name: &str,
        display: DisplayNumber,
        unit: Option<UnitSymbol>,
        places: Option<u32>,
    ) -> Result<Typed, Unvalued> {
        let scalars = self.named.get(&(feature, name)).ok_or(Unvalued::NoScalar)?;
        one_reading(scalars, display, unit, places)
    }

    /// The one value of the scalars that the feature `feature` holds under `name`, without a text
    /// that shows it.
    fn stored_dimension(&self, feature: &str, name: &str) -> Option<Typed> {
        // These lengths belong to a dimension only where its text shows them.
        let dimension = (feature, name);
        if self.shown.contains(&dimension) || self.loose.contains(&dimension) {
            return None;
        }
        let scalars = self.named.get(&(feature, name))?;
        let agreed = |scalars: &[&NamedScalar]| {
            let stated = scalars.iter().map(|scalar| scalar.stated?.parameter());
            let stated = stated.collect::<Option<Vec<_>>>()?;
            crate::sole::unanimous_by(stated, |own, other| same_parameter(*own, *other))
        };
        let active = |scalar: &&NamedScalar| {
            let lane = scalar.stream.and_then(|stream| self.lanes.get(stream));
            lane.is_some_and(|lane| self.votes.is_active(lane))
        };
        let mut scalars = scalars.iter().collect::<Vec<_>>();
        if scalars.iter().any(active) {
            scalars.retain(active);
        }
        let stated = agreed(&scalars).or_else(|| {
            if scalars.iter().any(active) {
                return None;
            }
            // The streams differ and none is the active one: the first one's value.
            let first = scalars.first()?.stream?;
            let differs = scalars.iter().any(|scalar| scalar.stream != Some(first));
            scalars.retain(|scalar| scalar.stream == Some(first));
            let stated = differs.then(|| agreed(&scalars)).flatten()?;
            self.votes.assume(format!("{feature} {name}"));
            Some(stated)
        })?;
        let (kind, value) = typed(stated)?;
        let from_lane = |scalar: &NamedScalar| matches!(scalar.stated, Some(Statement::Assumed(_)));
        Some(Typed {
            kind,
            value: Some(value),
            assumed: scalars.iter().all(|scalar| from_lane(scalar)),
            by_scalar: true,
        })
    }

    fn unclassed(
        &self,
        feature: &str,
        name: &str,
        kind: &ValueKind,
        display: DisplayNumber,
        unit: Option<UnitSymbol>,
        places: Option<u32>,
    ) -> Option<(ParameterValue, bool)> {
        let (class, reading): (_, fn(f64) -> StatedParameter) = match kind {
            ValueKind::Quantity(Quantity::LENGTH) => {
                (ArchiveParameterClass::Length, StatedParameter::Length)
            }
            ValueKind::Quantity(Quantity::ANGLE) => {
                (ArchiveParameterClass::Angle, StatedParameter::Angle)
            }
            _ => return None,
        };
        let display = if class == ArchiveParameterClass::Angle && display.rounding >= 0.5 {
            DisplayNumber {
                rounding: 0.0,
                ..display
            }
        } else {
            display
        };
        let mut shown = Vec::new();
        let mut unread = true;
        for scalar in self.named.get(&(feature, name))? {
            let mut sole = false;
            let (stated, classed) = match scalar.stated {
                Some(Statement::Contested) => return None,
                Some(Statement::Parameter(stated) | Statement::Assumed(stated)) => {
                    (stated, stated.class() == class)
                }
                None if scalar.class.is_none_or(|archive| archive == class) => {
                    let Some(value) = scalar.value else {
                        continue;
                    };
                    sole = sole_reading(value, display, unit, places);
                    (reading(value), scalar.class == Some(class))
                }
                None => continue,
            };
            if stated.class() != class || agrees(stated, display, unit, places) != Some(true) {
                continue;
            }
            unread &= !(classed || sole);
            shown.push(stated);
        }
        let first = unanimous_by(shown, |other, first| same_parameter(*other, *first))?;
        typed(first).map(|(_, value)| (value, unread))
    }

    fn named_real(&self, feature: &str, name: &str, real: f64) -> bool {
        let scalars = self.named.get(&(feature, name));
        scalars.is_some_and(|scalars| {
            !scalars.is_empty()
                && scalars.iter().all(|scalar| {
                    let stated = match scalar.stated {
                        Some(Statement::Contested) => false,
                        Some(Statement::Parameter(stated) | Statement::Assumed(stated)) => {
                            stated.class() == ArchiveParameterClass::Scaler
                        }
                        None => true,
                    };
                    stated
                        && scalar.class == Some(ArchiveParameterClass::Scaler)
                        && scalar.value.is_some_and(|value| same_stored(value, real))
                })
        })
    }

    /// The cache of a dimension whose kind no record states: the value of the
    /// decoder's parameter of the same id and name where a stored record gave
    /// it, in the variant a `Native` kind holds it in (§5.12): a real as
    /// `Number`, unscaled, an integer as `Integer`.
    fn native_cache(
        &self,
        id: &ParameterId,
        name: &str,
        display: Option<f64>,
    ) -> Option<ParameterValue> {
        use crate::design_read::parameters::ParameterValue as Stored;
        let parameter = self.parameter(id, name)?;
        match parameter
            .value
            .as_ref()
            .filter(|_| stored(parameter, display))?
        {
            Stored::Real(real) => FiniteReal::new(real.get()).map(ParameterValue::Number),
            Stored::Integer(integer) => Some(ParameterValue::Integer(*integer)),
            Stored::Boolean(flag) => Some(ParameterValue::Boolean(*flag)),
            Stored::String(text) => Some(ParameterValue::Text(text.clone())),
            Stored::Length(_) | Stored::Angle(_) => None,
        }
    }

    /// Whether the decoder's parameter of id `id` named `name` is bound to a
    /// PMI record, which never yields to the equation manager's value
    /// (`docs/formats/sldprt.md`).
    fn pmi_bound(&self, id: &ParameterId, name: &str) -> bool {
        self.parameter(id, name)
            .is_some_and(|parameter| parameter.pmi.is_some())
    }

    /// The cache the scalar record bound to the decoder's parameter of id
    /// `id` named `name` stores for a parameter of `kind`, where it is the
    /// number `literal` of the dimension's literal text: the stored value
    /// (§5.12).
    fn bound_cache(
        &self,
        id: &ParameterId,
        name: &str,
        kind: &ValueKind,
        literal: &ParameterValue,
    ) -> Option<ParameterValue> {
        let parameter = self
            .parameter(id, name)
            .filter(|parameter| parameter.native_ref.is_some())?;
        let cache = typed_cache(kind, parameter.value.clone()?)?;
        match (&cache, literal) {
            (ParameterValue::Number(stored), ParameterValue::Number(read))
                if same_stored(stored.get(), read.get()) =>
            {
                Some(cache)
            }
            (ParameterValue::Number(_), _) => None,
            (stored, read) => (stored == read).then_some(cache),
        }
    }

    fn parameter(&self, id: &ParameterId, name: &str) -> Option<&'a Parameter> {
        self.parameters
            .get(id.as_str())
            .copied()
            .filter(|parameter| parameter.name == name)
    }
}

struct Typed {
    kind: ValueKind,
    value: Option<ParameterValue>,
    assumed: bool,
    by_scalar: bool,
}

fn stored(parameter: &Parameter, display: Option<f64>) -> bool {
    parameter.native_ref.is_some()
        || display.is_some_and(|display| {
            parameter
                .value
                .as_ref()
                .is_some_and(|value| !reads_display(value, display))
        })
}

const UNSTATED_UNIT_MM: [f64; 3] = [1.0, 25.4, 1000.0];

/// The unit and number of the bare display `text` of a length whose
/// `Linear` or `Ordinate` record states `metres` (`docs/formats/sldprt.md`).
/// Where the document's `unit` is known, the record's value in that unit,
/// rounded to the places the text shows (and no coarser than the part's
/// `places`), is the number. Where it is unknown, exactly one of the
/// millimetre, inch and metre readings is. A zero shows a zero record where
/// the unit is known. `None` where the text is not a bare number without an
/// exponent, only one of the two is zero, or the readings do not decide one
/// unit.
pub(crate) fn displayed_length(
    text: &str,
    metres: f64,
    unit: Option<UnitSymbol>,
    places: Option<u32>,
) -> Option<DisplayedLength> {
    let text = text.trim();
    if text.contains(['e', 'E']) || DimensionText::of(text).number != text {
        return None;
    }
    let shown = DisplayNumber::of(text)?.at_places(places);
    if shown.number == 0.0 && metres == 0.0 {
        return match unit?.canonical() {
            (mm_per_unit, Quantity::LENGTH) => Some(DisplayedLength {
                number: 0.0,
                mm_per_unit,
            }),
            _ => None,
        };
    }
    if shown.number == 0.0 || metres == 0.0 {
        return None;
    }
    let millimetres = metres * NATIVE_TO_IR;
    let document_mm = match unit {
        Some(unit) => match unit.canonical() {
            (factor, Quantity::LENGTH) => Some(factor),
            _ => return None,
        },
        None => None,
    };
    let exact_units = match document_mm {
        Some(factor) => vec![NATIVE_TO_IR, factor],
        None => UNSTATED_UNIT_MM.to_vec(),
    };
    if let Some(mm_per_unit) = exact_units
        .into_iter()
        .find(|mm_per_unit| same_stored(shown.number * mm_per_unit, millimetres))
    {
        return Some(DisplayedLength {
            number: shown.number,
            mm_per_unit,
        });
    }
    let reads = |mm_per_unit: f64| shown.shows(millimetres / mm_per_unit);
    let mm_per_unit = match document_mm {
        Some(factor) => reads(factor).then_some(factor)?,
        None => sole(UNSTATED_UNIT_MM.into_iter().filter(|factor| reads(*factor)))?,
    };
    Some(DisplayedLength {
        number: shown.number,
        mm_per_unit,
    })
}
fn same_stored(a: f64, b: f64) -> bool {
    (a - b).abs() <= EPS_STORED_DISPLAY * a.abs().max(b.abs())
}

fn same_parameter(a: StatedParameter, b: StatedParameter) -> bool {
    match (a, b) {
        (StatedParameter::Length(a), StatedParameter::Length(b))
        | (StatedParameter::Angle(a), StatedParameter::Angle(b))
        | (StatedParameter::Scaler(a), StatedParameter::Scaler(b)) => same_stored(a, b),
        (StatedParameter::Count(a), StatedParameter::Count(b)) => a == b,
        _ => false,
    }
}

fn agrees(
    stated: StatedParameter,
    display: DisplayNumber,
    unit: Option<UnitSymbol>,
    places: Option<u32>,
) -> Option<bool> {
    let (shown, display) = match stated {
        StatedParameter::Length(metres) => (
            metres * NATIVE_TO_IR / unit?.canonical().0,
            display.at_places(places),
        ),
        StatedParameter::Angle(radians) => (radians.to_degrees(), display),
        StatedParameter::Count(count) => (f64::from(count), display),
        StatedParameter::Scaler(real) => (real, display),
    };
    Some(display.shows(shown))
}

fn sole_reading(
    value: f64,
    display: DisplayNumber,
    unit: Option<UnitSymbol>,
    places: Option<u32>,
) -> bool {
    [
        StatedParameter::Length(value),
        StatedParameter::Angle(value),
        StatedParameter::Scaler(value),
    ]
    .into_iter()
    .filter(|stated| agrees(*stated, display, unit, places) == Some(true))
    .count()
        == 1
}

fn typed(stated: StatedParameter) -> Option<(ValueKind, ParameterValue)> {
    let number = |quantity, value: f64| {
        Some((
            ValueKind::Quantity(quantity),
            ParameterValue::Number(FiniteReal::new(value)?),
        ))
    };
    match stated {
        StatedParameter::Length(metres) => number(Quantity::LENGTH, metres * NATIVE_TO_IR),
        StatedParameter::Angle(radians) => number(Quantity::ANGLE, radians),
        StatedParameter::Scaler(real) => number(Quantity::REAL, real),
        StatedParameter::Count(count) => Some((
            ValueKind::Integer,
            ParameterValue::Integer(i64::from(count)),
        )),
    }
}

fn reads_display(value: &crate::design_read::parameters::ParameterValue, display: f64) -> bool {
    use crate::design_read::parameters::ParameterValue as Stored;
    let number = match value {
        Stored::Length(length) => length.get(),
        Stored::Angle(angle) => angle.get(),
        Stored::Real(real) => real.get(),
        Stored::Integer(integer) => match exact_integer_f64(*integer) {
            Some(number) => number,
            None => return false,
        },
        Stored::Boolean(_) | Stored::String(_) => return false,
    };
    let close = |reading: f64| {
        (number - reading).abs() <= EPS_STORED_DISPLAY * number.abs().max(reading.abs()).max(1.0)
    };
    close(display) || close(display * NATIVE_TO_IR) || close(display.to_radians())
}

pub(crate) fn typed_cache(
    kind: &ValueKind,
    value: crate::design_read::parameters::ParameterValue,
) -> Option<ParameterValue> {
    use crate::design_read::parameters::ParameterValue as Stored;
    let number = |value: f64| FiniteReal::new(value).map(ParameterValue::Number);
    match (kind, value) {
        (ValueKind::Quantity(Quantity::LENGTH), Stored::Length(length)) => number(length.get()),
        (ValueKind::Quantity(Quantity::ANGLE), Stored::Angle(angle)) => number(angle.get()),
        (ValueKind::Quantity(Quantity::REAL), Stored::Real(real)) => number(real.get()),
        (ValueKind::Quantity(Quantity::REAL), Stored::Integer(integer)) => {
            number(exact_integer_f64(integer)?)
        }
        (ValueKind::Integer, Stored::Integer(integer)) => Some(ParameterValue::Integer(integer)),
        (ValueKind::Boolean, Stored::Boolean(flag)) => Some(ParameterValue::Boolean(flag)),
        (ValueKind::Text, Stored::String(text)) => Some(ParameterValue::Text(text)),
        (ValueKind::Native(_), Stored::Real(real)) => number(real.get()),
        _ => None,
    }
}

struct Entry<'a> {
    feature: &'a Feature,
    owner: Option<FeatureId>,
    name: NonBlankString,
    id: ParameterId,
    position: Option<u32>,
    text: &'a str,
    added: bool,
}

/// Whether two dimensions have one text. One of them can show it as a diameter.
fn one_text(own: &str, other: &str) -> bool {
    fn body(text: &str) -> &str {
        if dimension_display(text)
            == Some(crate::design_read::parameters::DimensionDisplay::Diameter)
        {
            DimensionText::of(text).number
        } else {
            text
        }
    }
    body(own) == body(other)
}

pub(super) struct Readings<'a> {
    pub(super) decoded: Decoded<'a>,
    pub(super) length_unit: Option<UnitSymbol>,
    pub(super) length_places: Option<u32>,
    pub(super) bound: HashMap<ParameterId, ValueKind>,
    pub(super) conic_ratio: HashSet<ParameterId>,
    /// The parameters a helix bound as its number of turns.
    pub(super) turns: HashSet<ParameterId>,
    pub(super) measured: HashMap<ParameterId, DimensionDisplay>,
    pub(super) driven: HashSet<ParameterId>,
    pub(super) manager: HashMap<ParameterId, f64>,
    pub(super) confirmed: HashSet<ParameterId>,
    pub(super) exact: HashMap<ParameterId, f64>,
}

impl<'a> Readings<'a> {
    pub(super) fn new(
        decoded: Decoded<'a>,
        length_unit: Option<UnitSymbol>,
        length_places: Option<u32>,
        manager: HashMap<ParameterId, f64>,
    ) -> Self {
        Self {
            decoded,
            length_unit,
            length_places,
            bound: HashMap::new(),
            conic_ratio: HashSet::new(),
            turns: HashSet::new(),
            measured: HashMap::new(),
            driven: HashSet::new(),
            manager,
            confirmed: HashSet::new(),
            exact: HashMap::new(),
        }
    }
}

#[derive(Default)]
pub(super) struct Entries<'a> {
    list: Vec<Entry<'a>>,
    outside: Vec<Outside>,
    /// The global variables that another record states first, by another text.
    apart: Vec<ParameterId>,
    by_owner: HashMap<(FeatureId, String), ParameterId>,
    ids: HashSet<ParameterId>,
    held: HashMap<ParameterId, (ValueKind, Option<f64>)>,
    pub(super) length_unit: Option<UnitSymbol>,
    configuration_only: HashSet<ParameterId>,
    pub(super) shown: repeats::Shown<'a>,
    /// The dimensions that show the number of a scalar of their own record.
    pub(super) own: HashSet<(&'a str, &'a str)>,
    /// The dimensions that take their value from one that their record shows again.
    repeated: HashSet<ParameterId>,
}

struct Outside {
    id: ParameterId,
    beneath: bool,
}

impl<'a> Entries<'a> {
    pub(super) fn new(
        histories: &'a [FeatureHistory],
        parameter_histories: &'a [FeatureHistory],
        timeline: &Timeline,
    ) -> Result<Self, CodecError> {
        let mut entries = entries(histories, parameter_histories, timeline)?;
        entries.by_owner = entries
            .list
            .iter()
            .filter_map(|entry| {
                Some((
                    (entry.owner.clone()?, entry.name.as_str().to_owned()),
                    entry.id.clone(),
                ))
            })
            .collect();
        entries.ids = entries.list.iter().map(|entry| entry.id.clone()).collect();
        Ok(entries)
    }

    pub(super) fn mark_configuration_only(
        &mut self,
        active: Option<&cadmpeg_ir::design::ids::ConfigurationId>,
        samples: &crate::design_read::configurations::ConfigurationSamples,
        decoded: &Decoded<'_>,
        lanes: &[FeatureInputLane],
    ) {
        let Some(active) = active else { return };
        let other = samples
            .iter()
            .filter(|(configuration, _)| *configuration != active)
            .flat_map(|(_, observed)| observed.iter())
            .collect::<HashSet<_>>();
        let global = lanes
            .iter()
            .filter(|lane| lane.configuration.is_none())
            .flat_map(|lane| {
                let names = crate::resolved_features::scalars::name_values(lane);
                lane.scalars.iter().filter_map(move |scalar| {
                    Some((
                        scalar.feature_ref.as_deref(),
                        *names.get(scalar.name.as_str())?,
                    ))
                })
            })
            .collect::<HashSet<_>>();
        for entry in &self.list {
            if !entry.added
                || samples
                    .get(active)
                    .is_some_and(|observed| observed.contains(&entry.id))
                || !other.contains(&entry.id)
                || decoded
                    .parameter(&entry.id, entry.name.as_str())
                    .is_some_and(|parameter| parameter.pmi.is_some())
            {
                continue;
            }
            if !global.contains(&(Some(entry.feature.id.as_str()), entry.name.as_str()))
                && !global.contains(&(None, entry.name.as_str()))
            {
                self.configuration_only.insert(entry.id.clone());
            }
        }
    }

    pub(super) fn hold(&mut self, readings: &Readings<'_>) {
        self.length_unit = readings.length_unit;
        let names = parameter_names(&self.list);
        let read = self
            .list
            .iter()
            .map(|entry| read(entry, &names, readings, None));
        let mut read = read.collect::<Vec<_>>();
        let held = self.list.iter().zip(&read).map(|(entry, reading)| {
            let value = (!self.configuration_only.contains(&entry.id))
                .then_some(reading.value.as_ref())
                .flatten()
                .and_then(|value| match value {
                    ParameterValue::Number(number) => Some(number.get()),
                    ParameterValue::Integer(integer) => exact_integer_f64(*integer),
                    _ => None,
                });
            (entry.id.clone(), (reading.kind.clone(), value))
        });
        let held = held.collect();
        let taken = self.repeat_readings(&mut read);
        let repeated = taken.keys().map(|place| &self.list[*place]);
        let repeated = repeated.filter(|entry| {
            let dimension = (entry.feature.id.as_str(), entry.name.as_str());
            !self.own.contains(&dimension)
        });
        self.repeated = repeated.map(|entry| entry.id.clone()).collect();
        self.held = held;
    }

    pub(super) fn held(&self, parameter: &ParameterId) -> Option<&(ValueKind, Option<f64>)> {
        self.held.get(parameter)
    }

    /// The notes naming the decoder's parameters, of `decoded`, that a
    /// feature-tree node outside the timeline owns, or a feature under such
    /// a node, which no design feature states: §5.12 gives such an owner no
    /// home.
    pub(super) fn outside(&self, decoded: &[Parameter]) -> Vec<LossNote> {
        let decoded = decoded
            .iter()
            .map(|parameter| &parameter.id)
            .collect::<HashSet<_>>();
        let mut nodes = Vec::new();
        let mut under = Vec::new();
        for outside in self
            .outside
            .iter()
            .filter(|outside| decoded.contains(&outside.id))
        {
            let named = if outside.beneath {
                &mut under
            } else {
                &mut nodes
            };
            named.push(outside.id.as_str());
        }
        let mut notes = Vec::new();
        for names in nodes.chunks(PARAMETERS_PER_NOTE) {
            notes.push(
                SldprtLossCode::DesignParameterOwnerOutsideTimeline.note(format!(
                    "{} model parameters whose owner is a feature-tree node outside the timeline \
                 state no design parameter: {}",
                    names.len(),
                    names.join(", ")
                )),
            );
        }
        for names in under.chunks(PARAMETERS_PER_NOTE) {
            notes.push(
                SldprtLossCode::DesignParameterOwnerOutsideTimeline.note(format!(
                    "{} model parameters whose owner is a feature under a feature-tree node \
                 outside the timeline state no design parameter: no design feature states \
                 their owner: {}",
                    names.len(),
                    names.join(", ")
                )),
            );
        }
        notes
    }

    pub(super) fn apart(&self) -> Option<LossNote> {
        (!self.apart.is_empty()).then(|| {
            SldprtLossCode::ParameterAmbiguousIdentity.note(format!(
                "{} global variables have the name of an earlier one and another text; the \
                 earlier one gives the value: {}",
                self.apart.len(),
                NamedCount::of(self.apart.iter())
            ))
        })
    }

    /// Drop the parameters whose owner `gone` names, a feature that leaves the timeline after
    /// these entries were read (a block instance restated as entities of its host sketch), and
    /// the note naming them: §5.12 gives a parameter whose owner no design feature states no home.
    pub(super) fn release(&mut self, gone: impl Fn(&FeatureId) -> bool) -> Option<LossNote> {
        let mut released = NamedCount::default();
        let mut kept = Vec::with_capacity(self.list.len());
        for entry in std::mem::take(&mut self.list) {
            if entry.owner.as_ref().is_some_and(&gone) {
                released.push(entry.id.as_str());
                self.ids.remove(&entry.id);
                self.held.remove(&entry.id);
            } else {
                kept.push(entry);
            }
        }
        self.list = kept;
        self.by_owner.retain(|(owner, _), _| !gone(owner));
        (!released.is_empty()).then(|| {
            SldprtLossCode::DesignParameterOwnerOutsideTimeline.note(format!(
                "{} model parameters whose owner is a block instance restated as entities of its \
                 host sketch state no design parameter: {released}",
                released.count()
            ))
        })
    }

    /// Whether the dimension `parameter` takes its value from one that its record shows again. It is
    /// then no operand of its feature.
    pub(super) fn repeats(&self, parameter: &ParameterId) -> bool {
        self.repeated.contains(parameter)
    }

    pub(super) fn owned(&self, owner: &FeatureId, name: &str) -> Option<&ParameterId> {
        self.by_owner.get(&(owner.clone(), name.to_owned()))
    }

    pub(super) fn names_of(&self, owner: &FeatureId) -> Vec<&str> {
        self.by_owner
            .keys()
            .filter(|(feature, _)| feature == owner)
            .map(|(_, name)| name.as_str())
            .collect()
    }

    pub(super) fn contains(&self, id: &ParameterId) -> bool {
        self.ids.contains(id)
    }

    pub(super) fn uncached_equations(
        &self,
        parameters: &[DesignParameter],
        readings: &Readings<'_>,
        values: &crate::design_read::ConfigurationValues,
    ) -> Vec<LossNote> {
        let names = parameter_names(&self.list);
        let mut uncached = NamedCount::default();
        let mut refused = NamedCount::default();
        let unvalued = parameters
            .iter()
            .filter(|parameter| parameter.value.is_none())
            .map(|parameter| &parameter.id)
            .collect::<HashSet<_>>();
        for entry in &self.list {
            let unvalued_user = entry.owner.is_none() && !entry.text.trim().is_empty();
            if !unvalued.contains(&entry.id)
                // A bare number has its own note.
                || (!unvalued_user
                    && named_parameters(entry, entry.text, &names).is_empty()
                    && (entry.text.trim().is_empty() || DisplayNumber::of(entry.text).is_some()))
            {
                continue;
            }
            let cached = readings.manager.contains_key(&entry.id)
                || readings
                    .decoded
                    .named
                    .get(&(entry.feature.id.as_str(), entry.name.as_str()))
                    .is_some_and(|scalars| !scalars.is_empty())
                || readings
                    .decoded
                    .parameters
                    .get(entry.id.as_str())
                    .is_some_and(|parameter| parameter.value.is_some() && stored(parameter, None))
                || values.values().any(|state| state.contains_key(&entry.id));
            if cached {
                refused.push(entry.id.as_str());
            } else {
                uncached.push(entry.id.as_str());
            }
        }
        let mut losses = Vec::new();
        if !uncached.is_empty() {
            losses.push(SldprtLossCode::DesignParameterValueUnread.note(format!(
                "{} parameters have no value: the value follows from an equation the source does not cache: {uncached}", uncached.count()
            )));
        }
        if !refused.is_empty() {
            losses.push(SldprtLossCode::DesignParameterValueUnread.note(format!(
                "{} equation parameters have a source value whose kind or cache could not be read: {refused}", refused.count()
            )));
        }
        losses
    }

    /// Gives a dimension without a stored value that of the dimension it repeats. The result has the place
    /// of each such dimension, and whether only its name and text tell that it repeats the other.
    fn repeat_readings(&self, read: &mut [Reading]) -> BTreeMap<usize, bool> {
        let places = self
            .list
            .iter()
            .enumerate()
            .map(|(place, entry)| ((entry.feature.id.as_str(), entry.name.as_str()), place))
            .collect::<HashMap<_, _>>();
        let shown_only = |read: &[Reading], place: usize| {
            let entry = &self.list[place];
            let own = (entry.feature.id.as_str(), entry.name.as_str());
            read[place].from_text && !read[place].refers() && !self.own.contains(&own)
        };
        let mut taken = BTreeMap::new();
        for (place, entry) in self.list.iter().enumerate() {
            // The number of the text is no stored value, so a stored one can take its place.
            let shown = shown_only(read, place);
            if entry.owner.is_none() || entry.added || !(read[place].repeats() || shown) {
                continue;
            }
            for (source, assumed) in self.shown.reached(&entry.feature.id) {
                let Some(&source) = places.get(&(source, entry.name.as_str())) else {
                    continue;
                };
                if shown && read[source].from_text {
                    continue;
                }
                let text = self.list[source].text;
                let Some(reading) = read[source]
                    .repeated()
                    .filter(|_| one_text(entry.text, text))
                else {
                    continue;
                };
                let own = &mut read[place];
                if assumed && !own.can_be(&reading.kind) {
                    continue;
                }
                let expression = match &reading.expression {
                    Expression::Neutral(_) => reading.expression.clone(),
                    Expression::Source { .. } => own.expression.clone(),
                };
                let display = if text == entry.text {
                    reading.display
                } else {
                    dimension_display(entry.text)
                        .filter(|_| reading.kind == ValueKind::Quantity(Quantity::LENGTH))
                        .map(neutral_display)
                };
                *own = Reading {
                    expression,
                    display,
                    ..reading
                };
                taken.insert(place, assumed);
                break;
            }
        }
        taken
    }

    pub(super) fn parameters(
        &self,
        scope: &ProductDefinitionId,
        readings: &Readings<'_>,
    ) -> (Vec<DesignParameter>, Vec<LossNote>, Vec<ParameterId>) {
        let names = parameter_names(&self.list);
        let mut read_entries = self
            .list
            .iter()
            .map(|entry| read(entry, &names, readings, None))
            .collect::<Vec<_>>();
        if let Some(places) = readings
            .length_places
            .filter(|_| !readings.confirmed.is_empty())
        {
            for (entry, reading) in self.list.iter().zip(&mut read_entries) {
                if readings.confirmed.contains(&entry.id) {
                    *reading = read(entry, &names, readings, Some(places));
                }
            }
        }
        let mut held = Vec::new();
        for (place, assumed) in self.repeat_readings(&mut read_entries) {
            if assumed {
                held.push(self.list[place].id.clone());
            }
        }
        let as_text = link_bare_references(&self.list, &mut read_entries, &readings.driven);
        let mut rounded = NamedCount::default();
        let mut class_unread = NamedCount::default();
        let mut assumed = Vec::new();
        let mut numbered = Vec::new();
        let mut shown = Vec::new();
        let mut loose = Vec::new();
        let mut by_name = Vec::new();
        let mut decided = NamedCount::default();
        let mut configuration_only = NamedCount::default();
        let mut unread_added = Vec::new();
        let mut untyped_values = Vec::new();
        let mut unvalued = Unvalued::ALL.map(|reason| (reason, Vec::new()));
        let parameters = self
            .list
            .iter()
            .zip(read_entries)
            .map(|(entry, reading)| {
                let active = !self.configuration_only.contains(&entry.id);
                match reading.origin {
                    Origin::Rounded if active => rounded.push(entry.id.as_str()),
                    Origin::ClassUnread if active => class_unread.push(entry.id.as_str()),
                    _ => {}
                }
                let key = (entry.feature.id.as_str(), entry.name.as_str());
                if reading.value.is_some() && readings.decoded.numbered.contains(&key) {
                    numbered.push(entry.id.clone());
                }
                if reading.scalar == Some(ScalarSource::Record)
                    && readings.decoded.loose.contains(&key)
                {
                    loose.push(entry.id.clone());
                }
                if reading.scalar == Some(ScalarSource::Record)
                    && readings.decoded.shown.contains(&key)
                {
                    shown.push(entry.id.clone());
                }
                if reading.scalar == Some(ScalarSource::Name) {
                    by_name.push(entry.id.clone());
                }
                if reading.assumed {
                    assumed.push(entry.id.clone());
                }
                if reading.decided {
                    decided.push(entry.id.as_str());
                }
                if is_unread(&reading.kind) && reading.value.is_some() {
                    untyped_values.push(entry.id.as_str());
                }
                if entry.added && reading.value.is_none() {
                    unread_added.push(entry.id.as_str());
                } else if let Some((_, named)) = unvalued
                    .iter_mut()
                    .find(|(reason, _)| Some(*reason) == reading.unvalued)
                {
                    named.push(entry.id.as_str());
                }
                let mut parameter = parameter(entry, reading, scope, readings);
                if !active {
                    configuration_only.push(entry.id.as_str());
                    parameter.definition = ParameterDefinition::Expression(Expression::unread(
                        ExpressionDialect::SolidWorks,
                    ));
                    parameter.value = None;
                    parameter.native_ref = None;
                }
                parameter
            })
            .collect();
        let mut losses = Vec::new();
        for names in unread_added.chunks(PARAMETERS_PER_NOTE) {
            losses.push(SldprtLossCode::DesignParameterValueUnread.note(format!(
                "{} parameters have no readable source value: {}",
                names.len(),
                names.join(", ")
            )));
        }
        for names in untyped_values.chunks(PARAMETERS_PER_NOTE) {
            losses.push(SldprtLossCode::DesignParameterValueUnread.note(format!(
                "{} parameters retain a source number whose dimension kind is unread: {}",
                names.len(),
                names.join(", ")
            )));
        }
        if !configuration_only.is_empty() {
            losses.push(SldprtLossCode::DesignParameterValueUnread.note(format!(
                "{} parameters are stated only by other configuration lanes; their active values and definitions are unread: {configuration_only}",
                configuration_only.count()
            )));
        }
        if !rounded.is_empty() {
            losses.push(SldprtLossCode::DesignParameterDisplayRounded.note(format!(
                "{} parameters hold their dimension's displayed number, rounded to the display \
                 precision, as their literal and value: {rounded}",
                rounded.count()
            )));
        }
        if !class_unread.is_empty() {
            losses.push(SldprtLossCode::DesignParameterClassUnread.note(format!(
                "{} parameters take as their value the real of the scalar under their \
                 dimension's name that shows their display, read in metres or radians: no \
                 record states a parameter class of that scalar that the decoder reads, and \
                 that real shows the display in more than one class reading: {class_unread}",
                class_unread.count()
            )));
        }
        losses.extend(SldprtLossCode::DesignParameterOwnerAssumed.notes_about(
            &numbered,
            "the dimension takes the value of a dimension object of the Config-N stream that no \
             record binds to a sketch. Its object number follows that of its sketch with no other \
             history record between, and its value shows the display",
        ));
        losses.extend(SldprtLossCode::DesignLooseParameterAssumed.notes_about(
            &loose,
            "no feature object states the dimension, which takes the parameter of its name in \
             Contents/Config-N, which names no feature",
        ));
        losses.extend(SldprtLossCode::DesignParameterOwnerAssumed.notes_about(
            &shown,
            "the dimension takes the length that a display object of its feature shows. The \
             feature holds no scalar under its name, and the display object states no name: its \
             length shows the number of the dimension",
        ));
        losses.extend(SldprtLossCode::DesignParameterOwnerAssumed.notes_about(
            &held,
            "no scalar of its feature gives the dimension a value, and it has the name and the \
             text of a dimension of a sketch in the object of the feature, or of the plane of the \
             sketch. It is read as that dimension",
        ));
        losses.extend(SldprtLossCode::DesignParameterOwnerAssumed.notes_about(
            &by_name,
            "the dimension has a name of its own under which its feature holds no scalar. It takes \
             the one value of the scalars of that name that shows its number",
        ));
        losses.extend(SldprtLossCode::DesignParameterClassAssumed.notes_about(
            &assumed,
            "the dimension takes its kind from the parameter class that a compound-file lane's own \
             declarations alone give the class token of its scalar. The stream does not state the \
             index at which the Config-N class map ends, so the decoder reads the token as the \
             lane's own",
        ));
        if !decided.is_empty() {
            losses.push(SldprtLossCode::DesignParameterClassesDisagree.note(format!(
                "{} dimensions whose scalars' parameter classes the decoder's class sources name \
                 differently take the length the equation manager stores beside them for the line \
                 that names them, where their display shows that length in the part's length unit: \
                 {decided}",
                decided.count()
            )));
        }
        let max_unvalued = unvalued
            .iter()
            .map(|(_, names)| names.len())
            .max()
            .unwrap_or(0);
        for start in (0..max_unvalued).step_by(PARAMETERS_PER_NOTE) {
            let groups = unvalued
                .iter()
                .filter_map(|(reason, names)| {
                    let end = start
                        .checked_add(PARAMETERS_PER_NOTE)
                        .map_or(names.len(), |end| names.len().min(end));
                    let chunk = names.get(start..end)?;
                    (!chunk.is_empty())
                        .then(|| format!("{} {} ({})", chunk.len(), reason.why(), chunk.join(", ")))
                })
                .collect::<Vec<_>>();
            losses.push(SldprtLossCode::DesignParameterValueUnread.note(format!(
                "Parameters whose dimension text is a bare number hold no value: {}",
                groups.join("; ")
            )));
        }
        (parameters, losses, as_text)
    }
}

fn entries<'a>(
    histories: &'a [FeatureHistory],
    parameter_histories: &'a [FeatureHistory],
    timeline: &Timeline,
) -> Result<Entries<'a>, CodecError> {
    let under = timeline
        .skipped
        .iter()
        .map(|(record, _)| record.as_str())
        .collect::<HashSet<_>>();
    let mut entries = Vec::new();
    let mut outside = Vec::new();
    let mut apart = Vec::new();
    let mut user_texts = HashMap::new();
    let raw = HistoryFeatures::new(histories);
    let enriched = HistoryFeatures::new(parameter_histories);
    for enriched in enriched.iter() {
        let feature = raw.get(&enriched.id);
        let owner = match timeline.features_by_record.get(&enriched.id) {
            Some(owner) => Some(owner.clone()),
            None if timeline.equation_records.contains(&enriched.id) => None,
            None => match neutral_feature_id(&enriched.id)
                .ok()
                .filter(|id| timeline.grouped.contains(id))
            {
                Some(grouped) => Some(grouped),
                None => {
                    let listed = feature
                        .unwrap_or(enriched)
                        .content
                        .iter()
                        .filter_map(|content| match content {
                            FeatureContent::Dimension(name) => Some(name.as_str()),
                            _ => None,
                        })
                        .collect::<HashSet<_>>();
                    for (ordinal, name) in
                        projected_parameter_names(enriched).into_iter().enumerate()
                    {
                        // A key the node's record does not list as a dimension is one of its own
                        // fields, which state no parameter (`docs/formats/sldprt.md` §2).
                        let dimension = listed.contains(name.as_str())
                            || feature.is_none_or(|feature| {
                                !feature.parameters.contains_key(name.as_str())
                            });
                        if dimension && enriched.parameters.contains_key(name.as_str()) {
                            outside.push(Outside {
                                id: neutral_parameter_id(enriched, ordinal)?,
                                beneath: under.contains(enriched.id.as_str()),
                            });
                        }
                    }
                    continue;
                }
            },
        };
        let listed_feature = feature.unwrap_or(enriched);
        let listed = listed_feature
            .content
            .iter()
            .filter_map(|content| match content {
                FeatureContent::Dimension(name) => listed_feature
                    .parameters
                    .contains_key(name.as_str())
                    .then_some(name.as_str()),
                _ => None,
            })
            .collect::<HashSet<_>>()
            .len();
        for (ordinal, name) in projected_parameter_names(enriched).into_iter().enumerate() {
            let (text, added) =
                match feature.and_then(|feature| feature.parameters.get(name.as_str())) {
                    Some(text) => (text, false),
                    None => match enriched.parameters.get(name.as_str()) {
                        Some(text) => (text, true),
                        None => continue,
                    },
                };
            if owner.is_none() {
                if let Some(held) = user_texts.get(&name) {
                    if *held != text {
                        apart.push(neutral_parameter_id(enriched, ordinal)?);
                    }
                    continue;
                }
                user_texts.insert(name.clone(), text);
            }
            let alias = listed_feature
                .dimension_properties
                .get(name.as_str())
                .and_then(|properties| properties.get("EquationId"))
                .map(String::as_str);
            let text = without_own_name(text, &[Some(name.as_str()), alias]);
            let Some(key) = NonBlankString::new(name) else {
                continue;
            };
            entries.push(Entry {
                feature: feature.unwrap_or(enriched),
                owner: owner.clone(),
                name: key,
                id: neutral_parameter_id(enriched, ordinal)?,
                position: (ordinal < listed)
                    .then(|| u32::try_from(ordinal).ok())
                    .flatten(),
                text,
                added,
            });
        }
    }
    let mut lists = HashMap::<Option<&FeatureId>, HashSet<&str>>::new();
    for entry in &entries {
        lists
            .entry(entry.owner.as_ref())
            .or_default()
            .insert(entry.feature.id.as_str());
    }
    let merged = lists
        .into_iter()
        .filter(|(_, features)| features.len() > 1)
        .map(|(owner, _)| owner.cloned())
        .collect::<HashSet<_>>();
    for entry in &mut entries {
        if merged.contains(&entry.owner) {
            entry.position = None;
        }
    }
    Ok(Entries {
        list: entries,
        outside,
        apart,
        ..Entries::default()
    })
}

fn parameter(
    entry: &Entry<'_>,
    reading: Reading,
    scope: &ProductDefinitionId,
    readings: &Readings<'_>,
) -> DesignParameter {
    DesignParameter {
        owner: entry.owner.clone().map(ParameterOwner::Feature),
        position: entry.position,
        name: Some(entry.name.clone()),
        kind: Some(reading.kind),
        value: reading.value,
        display: reading.display,
        native_ref: readings
            .decoded
            .parameter(&entry.id, entry.name.as_str())
            .and_then(|parameter| parameter.native_ref.clone())
            .and_then(native_record_id),
        ..DesignParameter::new(
            entry.id.clone(),
            scope.clone(),
            if readings.driven.contains(&entry.id) {
                ParameterDefinition::Driven
            } else {
                ParameterDefinition::Expression(reading.expression)
            },
        )
    }
}

/// The one value of `scalars` that shows the number `display`.
fn one_reading(
    scalars: &[NamedScalar],
    display: DisplayNumber,
    unit: Option<UnitSymbol>,
    places: Option<u32>,
) -> Result<Typed, Unvalued> {
    let mut counted = Vec::new();
    let mut reason = Unvalued::NoScalar;
    for scalar in scalars {
        let stated = match scalar.stated {
            Some(Statement::Parameter(stated) | Statement::Assumed(stated)) => stated,
            Some(Statement::Contested) => {
                reason = reason.max(Unvalued::ClassesDisagree);
                continue;
            }
            None => {
                reason = reason.max(Unvalued::ClassUnread);
                continue;
            }
        };
        match agrees(stated, display, unit, places) {
            Some(true) => counted.push(*scalar),
            None if scalar.role == FeatureInputScalarRole::Driving => counted.push(*scalar),
            None => reason = reason.max(Unvalued::LengthUnit),
            Some(false) => reason = reason.max(Unvalued::Disagrees),
        }
    }
    // A display scalar states a value only where no other one does.
    let preferred = stating(counted.clone(), |scalar| scalar.role);
    if !preferred.is_empty() {
        counted = preferred;
    }
    let Some(first) = counted.first() else {
        return Err(reason);
    };
    let parameter = |scalar: &NamedScalar| scalar.stated.and_then(Statement::parameter);
    if counted.iter().any(|scalar| {
        !parameter(scalar)
            .zip(parameter(first))
            .is_some_and(|(stated, first)| same_parameter(stated, first))
    }) {
        return Err(Unvalued::Disagrees);
    }
    let (kind, value) = parameter(first)
        .and_then(typed)
        .ok_or(Unvalued::Disagrees)?;
    Ok(Typed {
        kind,
        value: Some(value),
        assumed: counted
            .iter()
            .all(|scalar| matches!(scalar.stated, Some(Statement::Assumed(_)))),
        by_scalar: true,
    })
}

struct Reading {
    kind: ValueKind,
    expression: Expression,
    value: Option<ParameterValue>,
    display: Option<DimensionDisplay>,
    origin: Origin,
    assumed: bool,
    scalar: Option<ScalarSource>,
    decided: bool,
    /// Whether the value is only the number of the text, which no stored value confirms.
    from_text: bool,
    unvalued: Option<Unvalued>,
}

impl Reading {
    /// Whether the dimension can be of the kind `kind`: its own kind is unread or the same.
    fn can_be(&self, kind: &ValueKind) -> bool {
        is_unread(&self.kind) || self.kind == *kind
    }

    fn repeats(&self) -> bool {
        self.value.is_none() && !self.refers()
    }

    fn refers(&self) -> bool {
        match &self.expression {
            source @ Expression::Source { .. } => !source.references().is_empty(),
            Expression::Neutral(_) => false,
        }
    }

    fn repeated(&self) -> Option<Self> {
        self.value.as_ref()?;
        Some(Self {
            kind: self.kind.clone(),
            expression: self.expression.clone(),
            value: self.value.clone(),
            display: self.display,
            origin: self.origin,
            assumed: self.assumed,
            scalar: None,
            decided: self.decided,
            from_text: self.from_text,
            unvalued: None,
        })
    }
}

fn is_unread(kind: &ValueKind) -> bool {
    matches!(kind, ValueKind::Native(kind) if kind.as_str() == UNREAD_KIND)
}

fn neutral_display(display: crate::design_read::parameters::DimensionDisplay) -> DimensionDisplay {
    match display {
        crate::design_read::parameters::DimensionDisplay::Diameter => DimensionDisplay::Diameter,
        crate::design_read::parameters::DimensionDisplay::Radius => DimensionDisplay::Radius,
    }
}

/// The scalars that give the value of a dimension.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ScalarSource {
    /// Those that the record holds for the dimension.
    Record,
    /// Those of the name of the dimension anywhere.
    Name,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Origin {
    Records,
    Rounded,
    ClassUnread,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
enum Unvalued {
    Kind,
    NoScalar,
    ClassUnread,
    ClassesDisagree,
    LengthUnit,
    Disagrees,
    Coarse,
}

impl Unvalued {
    const ALL: [Self; 7] = [
        Self::Kind,
        Self::NoScalar,
        Self::ClassUnread,
        Self::ClassesDisagree,
        Self::LengthUnit,
        Self::Disagrees,
        Self::Coarse,
    ];

    fn why(self) -> &'static str {
        match self {
            Self::Kind => "whose dimension no record types or binds to a stored value of its kind",
            Self::NoScalar => "whose feature holds no scalar under the dimension's name",
            Self::ClassUnread => {
                "whose scalars' records state no parameter class the decoder reads"
            }
            Self::ClassesDisagree => {
                "whose scalars' parameter classes the decoder's class sources name differently"
            }
            Self::LengthUnit => "lengths in a part whose length unit is not read",
            Self::Disagrees => "whose stored values differ from the display or from each other",
            Self::Coarse => {
                "whose display rounds the length their equation gives at fewer decimal places than \
                 the document's length precision"
            }
        }
    }
}

fn conic_ratio(entry: &Entry<'_>, readings: &Readings<'_>) -> Option<Reading> {
    if !readings.conic_ratio.contains(&entry.id) {
        return None;
    }
    dimensionless(conic_rho_number(entry.text)?)
}

/// The number of turns of a helix, which its text shows as a bare number, where no
/// record gives the dimension a value.
fn turns(entry: &Entry<'_>, readings: &Readings<'_>) -> Option<Reading> {
    if !readings.turns.contains(&entry.id) {
        return None;
    }
    dimensionless(entry.text.trim().parse().ok()?)
}

/// The reading of a dimension that holds the bare real `number`.
fn dimensionless(number: f64) -> Option<Reading> {
    Some(Reading {
        kind: ValueKind::Quantity(Quantity::REAL),
        expression: Expression::Neutral(Neutral(Node::literal(number, Unit::default())?)),
        value: Some(ParameterValue::Number(FiniteReal::new(number)?)),
        display: None,
        origin: Origin::Records,
        assumed: false,
        scalar: None,
        decided: false,
        from_text: false,
        unvalued: None,
    })
}

/// `reading`, or the conic ratio or the turns of a helix when `entry` is one.
fn with_bare_number(entry: &Entry<'_>, readings: &Readings<'_>, reading: Reading) -> Reading {
    if let Some(ratio) = conic_ratio(entry, readings) {
        return ratio;
    }
    let turns = reading.value.is_none().then(|| turns(entry, readings));
    turns.flatten().unwrap_or(reading)
}

fn read(
    entry: &Entry<'_>,
    names: &ParameterNames,
    readings: &Readings<'_>,
    places: Option<u32>,
) -> Reading {
    let mut reading = read_text(entry, names, readings, places);
    if entry.text.is_empty() && entry.owner.is_some() && !entry.added {
        textless(entry, readings, &mut reading);
    }
    reading
}

/// Gives a dimension for which the history shows no text the value that its feature stores.
fn textless(entry: &Entry<'_>, readings: &Readings<'_>, reading: &mut Reading) {
    let stored = readings
        .decoded
        .stored_dimension(&entry.feature.id, entry.name.as_str());
    let literal = stored.as_ref().and_then(|typed| {
        let value = typed.value.as_ref()?;
        stored_literal(&typed.kind, value, readings.length_unit)
    });
    if let (Some(typed), Some(literal)) = (stored, literal) {
        reading.kind = typed.kind;
        reading.expression = Expression::Neutral(Neutral(literal));
        reading.value = typed.value;
        reading.origin = Origin::Records;
        reading.assumed = typed.assumed;
        reading.unvalued = None;
    }
}

/// The reading of `entry`. Keywords shows a length rounded to the document's
/// length precision `places`, the number of decimal places its units table
/// states (`docs/formats/sldprt.md`). A dimension in `readings.confirmed`
/// takes its stored length where its display is that length at `places`;
/// `None` leaves every dimension unrounded.
fn read_text(
    entry: &Entry<'_>,
    names: &ParameterNames,
    readings: &Readings<'_>,
    places: Option<u32>,
) -> Reading {
    if entry.added {
        return added(entry, readings);
    }
    let decoded = &readings.decoded;
    let user = entry.owner.is_none();
    let (feature, name, text) = (entry.feature, entry.name.as_str(), entry.text);
    if let Some((node, kind, value)) = literal(text, user) {
        let stored = decoded.bound_cache(&entry.id, name, &kind, &value);
        let from_text = stored.is_none() && !decoded.confirms(&feature.id, name, &kind, &value);
        let value = stored.unwrap_or(value);
        return Reading {
            kind,
            expression: Expression::Neutral(Neutral(node)),
            value: Some(value),
            display: None,
            origin: Origin::Records,
            assumed: false,
            scalar: None,
            decided: false,
            from_text,
            unvalued: None,
        };
    }
    let named = named_parameters(entry, text, names);
    let references = !named.is_empty();
    let shown = DisplayNumber::of(text);
    let bare = shown.map(|shown| shown.number);
    let parsed = bare
        .is_none()
        .then(|| parse_native_parameter_literal(feature, name, text))
        .flatten();
    let display = dimension_display(text);
    if parsed.is_none() && display.is_none() && !references && is_text(text) {
        return Reading {
            kind: ValueKind::Text,
            expression: Expression::Neutral(Neutral(Node::Text(text.to_owned()))),
            value: Some(ParameterValue::Text(text.to_owned())),
            display: None,
            origin: Origin::Records,
            assumed: false,
            scalar: None,
            decided: false,
            from_text: false,
            unvalued: None,
        };
    }
    let stored = feature
        .dimension_properties
        .get(name)
        .and_then(|properties| properties.get("Value"));
    let from_literal = parsed.is_some();
    let parsed = parsed.or_else(|| {
        stored
            .filter(|value| DisplayNumber::of(value).is_none())
            .and_then(|value| parse_native_parameter_literal(feature, name, value))
    });
    let parsed = parsed.filter(|value| {
        user || !matches!(
            value,
            crate::design_read::parameters::ParameterValue::Integer(_)
                | crate::design_read::parameters::ParameterValue::Real(_)
        )
    });
    let bound = readings.bound.get(&entry.id);
    let count = bare
        .filter(|_| bound == Some(&ValueKind::Integer))
        .and_then(cadmpeg_core::convert::truncate_f64_to_u32)
        .map(i64::from);
    let managed = readings
        .manager
        .get(&entry.id)
        .filter(|_| !decoded.pmi_bound(&entry.id, name));
    let mut unread = None;
    let mut assumed = false;
    let mut by_scalar = false;
    let mut decided = false;
    let mut from_text = false;
    let (kind, value) = match parsed.and_then(cache) {
        Some((kind, value)) => {
            let stored = decoded.bound_cache(&entry.id, name, &kind, &value);
            from_text = from_literal
                && stored.is_none()
                && !decoded.confirms(&feature.id, name, &kind, &value);
            (kind, Some(stored.unwrap_or(value)))
        }
        None if user => (ValueKind::Quantity(Quantity::REAL), None),
        None if count.is_some() => (ValueKind::Integer, count.map(ParameterValue::Integer)),
        None => {
            let (unit, length_places) = (readings.length_unit, readings.length_places);
            let by_name = || {
                shown.filter(|_| !references).map(|shown| {
                    decoded.named_dimension(&feature.id, name, shown, unit, length_places)
                })
            };
            let reading = match decoded.dimension(&entry.id, name, shown, unit, length_places) {
                Ok(Some(typed))
                    if typed.value.is_none()
                        && !decoded.pmi_bound(&entry.id, name)
                        && !readings.confirmed.contains(&entry.id) =>
                {
                    Some(Ok(match by_name() {
                        Some(Ok(named)) if named.kind == typed.kind => named,
                        _ => typed,
                    }))
                }
                dimension => dimension.transpose().or_else(by_name),
            };
            match reading {
                Some(Ok(reading)) => {
                    assumed = reading.assumed;
                    by_scalar = reading.by_scalar && reading.value.is_some();
                    (reading.kind, reading.value)
                }
                unvalued => {
                    unread = unvalued.and_then(Result::err);
                    let manager = shown
                        .filter(|_| {
                            !references
                                && bound.is_none_or(|kind| {
                                    *kind == ValueKind::Quantity(Quantity::LENGTH)
                                })
                        })
                        .zip(managed)
                        .and_then(|(shown, stored)| {
                            manager_length(shown.number, *stored, readings.length_unit)
                        });
                    if let Some(value) = manager {
                        decided = unread == Some(Unvalued::ClassesDisagree);
                        (ValueKind::Quantity(Quantity::LENGTH), Some(value))
                    } else if native_parameter_is_length(feature, name, Some(text)) {
                        (ValueKind::Quantity(Quantity::LENGTH), None)
                    } else if let Some(kind) = bound {
                        (kind.clone(), None)
                    } else {
                        (
                            ValueKind::Native(cadmpeg_core::nonblank_const!(UNREAD_KIND)),
                            decoded.native_cache(&entry.id, name, bare).or_else(|| {
                                feature
                                    .parameters
                                    .get(name)
                                    .filter(|raw| raw.trim() != text.trim())
                                    .map(|raw| ParameterValue::Text(raw.clone()))
                            }),
                        )
                    }
                }
            }
        }
    };
    let (kind, value) = match (kind, value) {
        (kind @ (ValueKind::Quantity(Quantity::LENGTH) | ValueKind::Native(_)), None)
            if !user && !references =>
        {
            let stated = shown
                .zip(readings.exact.get(&entry.id))
                .and_then(|(shown, stored)| {
                    manager_rounded(shown, *stored, readings.length_unit, readings.length_places)
                });
            match stated {
                Some(value) => {
                    // The rise of a helix is a length of the equation manager,
                    // and the lengths of a sheet-metal template are not.
                    let from_manager = readings.exact.get(&entry.id) == managed;
                    decided = from_manager && unread == Some(Unvalued::ClassesDisagree);
                    (ValueKind::Quantity(Quantity::LENGTH), Some(value))
                }
                None => (kind, None),
            }
        }
        (kind, value) => (kind, value),
    };
    let (kind, value) = match (kind, value, places) {
        (
            kind @ (ValueKind::Quantity(Quantity::LENGTH) | ValueKind::Native(_)),
            None,
            Some(places),
        ) if !user && !references && readings.confirmed.contains(&entry.id) => {
            let rounded = |places| {
                shown.zip(managed).and_then(|(shown, stored)| {
                    manager_rounded(shown, *stored, readings.length_unit, places)
                })
            };
            match rounded(Some(places)) {
                Some(value) => {
                    decided = unread == Some(Unvalued::ClassesDisagree);
                    (ValueKind::Quantity(Quantity::LENGTH), Some(value))
                }
                None => {
                    if rounded(None).is_some() {
                        unread = Some(Unvalued::Coarse);
                    }
                    (kind, None)
                }
            }
        }
        (kind, value, _) => (kind, value),
    };
    let unclassed = (value.is_none()
        && !decoded.pmi_bound(&entry.id, name)
        && !readings.confirmed.contains(&entry.id))
    .then_some(shown.filter(|_| !user && !references))
    .flatten()
    .and_then(|shown| {
        decoded.unclassed(
            &feature.id,
            name,
            &kind,
            shown,
            readings.length_unit,
            readings.length_places,
        )
    });
    let origin = match unclassed {
        Some((_, true)) => Origin::ClassUnread,
        _ => Origin::Records,
    };
    by_scalar |= unclassed.is_some();
    let value = value.or(unclassed.map(|(value, _)| value));
    let elsewhere = decoded
        .by_name
        .get(&(feature.id.as_str(), name))
        .filter(|_| value.is_none() && !user && !references)
        .zip(shown)
        .and_then(|(scalars, shown)| {
            one_reading(scalars, shown, readings.length_unit, readings.length_places).ok()
        })
        .filter(|typed| is_unread(&kind) || typed.kind == kind);
    let scalar = if elsewhere.is_some() {
        Some(ScalarSource::Name)
    } else {
        by_scalar.then_some(ScalarSource::Record)
    };
    let (kind, value) = match elsewhere {
        Some(typed) => {
            assumed = typed.assumed;
            (typed.kind, typed.value)
        }
        None => (kind, value),
    };
    let display = display
        .filter(|_| kind == ValueKind::Quantity(Quantity::LENGTH))
        .map(neutral_display)
        .filter(|display| readings.measured.get(&entry.id) != Some(display));
    let number = bare.filter(|_| !user && !references);
    if let Some(number) = number {
        if let Some((node, literal)) =
            displayed_literal(number, &kind, value.as_ref(), readings.length_unit)
        {
            return with_bare_number(
                entry,
                readings,
                Reading {
                    kind,
                    expression: Expression::Neutral(Neutral(node)),
                    origin: if value.is_none() {
                        Origin::Rounded
                    } else {
                        origin
                    },
                    value: Some(literal),
                    display,
                    assumed,
                    scalar,
                    decided,
                    from_text: from_text || value.is_none(),
                    unvalued: None,
                },
            );
        }
    }
    let unvalued = (number.is_some() && value.is_none()).then_some(
        if kind == ValueKind::Quantity(Quantity::LENGTH) && readings.length_unit.is_none() {
            Unvalued::LengthUnit
        } else {
            unread.unwrap_or(Unvalued::Kind)
        },
    );
    with_bare_number(
        entry,
        readings,
        Reading {
            kind,
            expression: Expression::source(ExpressionDialect::SolidWorks, text, named, []),
            value,
            display,
            origin,
            assumed,
            scalar,
            decided,
            from_text,
            unvalued,
        },
    )
}

/// The reading of a dimension that only the decoder's own readings hold:
/// the kind and value of the decoder's parameter of the same id and name, a
/// real typed by the archive class of the scalar it is bound to, as a
/// literal (§5.12). A value whose kind no record states keeps its number
/// under a `Native` kind, and a parameter with no value states none, each
/// with a `Source` expression from which nothing was read (§3.3).
fn added(entry: &Entry<'_>, readings: &Readings<'_>) -> Reading {
    use crate::design_read::parameters::ParameterValue as Stored;
    let name = entry.name.as_str();
    let decoded = readings.decoded.parameter(&entry.id, name);
    let mut assumed = false;
    let typed = decoded
        .and_then(|parameter| parameter.value.clone())
        .and_then(|value| match value {
            Stored::Real(real) => {
                match readings
                    .decoded
                    .dimension(&entry.id, name, None, readings.length_unit, None)
                {
                    Ok(Some(Typed {
                        kind,
                        value: Some(value),
                        assumed: from_lane,
                        ..
                    })) => {
                        assumed = from_lane;
                        Some((kind, value))
                    }
                    read => {
                        let plain = read.is_ok()
                            && readings
                                .decoded
                                .named_real(&entry.feature.id, name, real.get());
                        let kind = if plain {
                            ValueKind::Quantity(Quantity::REAL)
                        } else {
                            ValueKind::Native(cadmpeg_core::nonblank_const!(UNREAD_KIND))
                        };
                        Some((kind, ParameterValue::Number(FiniteReal::new(real.get())?)))
                    }
                }
            }
            Stored::Integer(integer) => {
                Some((ValueKind::Integer, ParameterValue::Integer(integer)))
            }
            value => cache(value),
        })
        .or_else(|| {
            let Typed {
                kind,
                value: Some(value),
                assumed: from_lane,
                ..
            } = readings
                .decoded
                .dimension(&entry.id, name, None, readings.length_unit, None)
                .ok()??
            else {
                return None;
            };
            assumed = from_lane;
            Some((kind, value))
        });
    let (kind, expression, value) = match typed {
        Some((kind, value)) => {
            let expression = stored_literal(&kind, &value, readings.length_unit).map_or_else(
                || Expression::unread(ExpressionDialect::SolidWorks),
                |node| Expression::Neutral(Neutral(node)),
            );
            (kind, expression, Some(value))
        }
        None => (
            ValueKind::Native(cadmpeg_core::nonblank_const!(UNREAD_KIND)),
            Expression::unread(ExpressionDialect::SolidWorks),
            None,
        ),
    };
    let display = decoded
        .and_then(|parameter| parameter.display)
        .filter(|_| kind == ValueKind::Quantity(Quantity::LENGTH))
        .map(neutral_display)
        .filter(|display| readings.measured.get(&entry.id) != Some(display));
    Reading {
        kind,
        expression,
        value,
        display,
        origin: Origin::Records,
        assumed,
        scalar: None,
        decided: false,
        from_text: false,
        unvalued: None,
    }
}

/// States in `stated`, for each reference-dimension parameter of `decoded`
/// that no parameter of `stated` states, a `Driven` parameter of its owner,
/// where that owner is a feature of `features` and the parameter's record
/// stores a length, an angle or a real: a model parameter that no dimension
/// binds is legal (§5.12). Its value is the stored value, with the radius or
/// diameter display its record states, and its name the record's where no
/// other parameter of the owner has it. Returns the note naming, with its
/// stored expression, each other one.
pub(super) fn references_unbound(
    decoded: &[Parameter],
    stated: &mut Vec<DesignParameter>,
    features: &HashSet<&FeatureId>,
    scope: &ProductDefinitionId,
) -> Option<LossNote> {
    use crate::design_read::parameters::DimensionDisplay as Stored;
    let ids = stated
        .iter()
        .map(|parameter| parameter.id.clone())
        .collect::<HashSet<_>>();
    let mut unbound = NamedCount::default();
    for parameter in decoded.iter().filter(|parameter| {
        is_reference_relation_parameter(&parameter.properties) && !ids.contains(&parameter.id)
    }) {
        let owner = parameter
            .owner
            .as_ref()
            .filter(|owner| features.contains(owner));
        let (Some(owner), Some(quantity)) = (owner, parameter.quantity()) else {
            unbound.push(format!("{} = {}", parameter.id, parameter.expression));
            continue;
        };
        let owned = ParameterOwner::Feature(owner.clone());
        let name = NonBlankString::new(parameter.name.clone()).filter(|name| {
            stated.iter().all(|other| {
                other.owner.as_ref() != Some(&owned) || other.name.as_ref() != Some(name)
            })
        });
        let mut driven =
            super::driven::parameter(&parameter.id, Some(parameter), quantity, scope, owner, name);
        driven.display = parameter
            .display
            .filter(|_| quantity == Quantity::LENGTH)
            .map(|display| match display {
                Stored::Diameter => DimensionDisplay::Diameter,
                Stored::Radius => DimensionDisplay::Radius,
            });
        stated.push(driven);
    }
    (!unbound.is_empty()).then(|| {
        SldprtLossCode::DesignParameterReferenceUnbound.note(format!(
            "{} reference-dimension parameters state no design parameter: no sketch dimension \
             of the design binds them, and their owner is no design feature or their record \
             stores no length, angle or real: {unbound}",
            unbound.count()
        ))
    })
}

pub(super) fn same_value(left: &ParameterValue, right: &ParameterValue) -> bool {
    match (left, right) {
        (ParameterValue::Number(left), ParameterValue::Number(right)) => {
            significant(left.get()) == significant(right.get())
        }
        _ => left == right,
    }
}

pub(super) fn literal_like(
    expression: &Expression,
    value: &ParameterValue,
) -> Option<Node<ParameterRef>> {
    let Expression::Neutral(Neutral(node)) = expression else {
        return None;
    };
    let (_, unit) = node.as_literal()?;
    match value {
        ParameterValue::Number(number) => Node::stored(number.get(), unit.clone()),
        ParameterValue::Integer(integer) if unit.0.is_empty() => {
            Node::literal(exact_integer_f64(*integer)?, Unit::default())
        }
        _ => None,
    }
}

/// The literal of the canonical `value` of a parameter of kind `kind` that
/// a record stores with no text: a length in the definition's length unit
/// `length_unit`, else in metres, the unit the records store it in; an angle
/// in degrees; a real or a count with no unit; a flag or a text as itself.
/// Its number is the shortest decimal of the value in that unit (§5.12).
pub(super) fn stored_literal(
    kind: &ValueKind,
    value: &ParameterValue,
    length_unit: Option<UnitSymbol>,
) -> Option<Node<ParameterRef>> {
    match (kind, value) {
        (ValueKind::Quantity(quantity), ParameterValue::Number(number)) => {
            let unit = match *quantity {
                Quantity::LENGTH => length_unit.unwrap_or(UnitSymbol::M).into(),
                Quantity::ANGLE => UnitSymbol::Deg.into(),
                Quantity::REAL => Unit::default(),
                _ => return None,
            };
            Node::stored(number.get(), unit)
        }
        (ValueKind::Integer, ParameterValue::Integer(integer)) => {
            Node::literal(exact_integer_f64(*integer)?, Unit::default())
        }
        (ValueKind::Boolean, ParameterValue::Boolean(flag)) => Some(Node::Boolean(*flag)),
        (ValueKind::Text, ParameterValue::Text(text)) => Some(Node::Text(text.clone())),
        _ => None,
    }
}

/// Rewrites each `Source` expression whose text is one reference as that
/// reference where the target has the parameter's kind and that kind is
/// neutral (§5.13), and returns the parameters whose reference is kept as
/// text. A parameter that `driven` holds states no expression.
///
/// Where the kinds differ or are `Native`, the expression stays the text with
/// its unplaced reference until `equations::bare_references` tests the text's
/// unit-blind tree (§5.13).
fn link_bare_references(
    entries: &[Entry<'_>],
    readings: &mut [Reading],
    driven: &HashSet<ParameterId>,
) -> Vec<ParameterId> {
    let kinds = entries
        .iter()
        .zip(readings.iter())
        .map(|(entry, reading)| (entry.id.clone(), reading.kind.clone()))
        .collect::<HashMap<_, _>>();
    let mut as_text = Vec::new();
    for (entry, reading) in entries.iter().zip(readings.iter_mut()) {
        if driven.contains(&entry.id) {
            continue;
        }
        let Some(reference) = bare_reference(&reading.expression).cloned() else {
            continue;
        };
        let linked = match &reference.target {
            RefTarget::Parameter(target) => kinds
                .get(target)
                .is_some_and(|kind| *kind == reading.kind && !matches!(kind, ValueKind::Native(_))),
            // §5.13: a whole-text external reference is the parameter's own
            // expression, of the parameter's kind.
            RefTarget::External { .. } => true,
        };
        if linked {
            reading.expression = Expression::Neutral(Neutral(Node::Reference(reference)));
        } else {
            as_text.push(entry.id.clone());
        }
    }
    as_text
}

fn bare_reference(expression: &Expression) -> Option<&ParameterRef> {
    let Expression::Source { unplaced, .. } = expression else {
        return None;
    };
    match unplaced.as_slice() {
        [reference] => Some(reference),
        _ => None,
    }
}

/// The length the equation manager's `stored` metres give a dimension whose
/// text is the bare display `number` and that no record types: the stored
/// value, where `number` in the part's length unit `unit` is that many
/// metres and is not the stored number itself, which a count, a ratio, or
/// radians store (`docs/formats/sldprt.md`).
fn manager_length(number: f64, stored: f64, unit: Option<UnitSymbol>) -> Option<ParameterValue> {
    let metres = number * unit?.canonical().0 / NATIVE_TO_IR;
    (number != 0.0 && same_stored(metres, stored) && !same_stored(number, stored))
        .then(|| FiniteReal::new(stored * NATIVE_TO_IR).map(ParameterValue::Number))
        .flatten()
}

/// The length the equation manager's `stored` metres give a dimension whose
/// bare display `shown` rounds them, where the line that drives the dimension
/// gives that value: the stored value, where `shown` is the stored value in
/// exactly one of millimetres and inches, the part's length unit `unit`,
/// within half a unit in its own last decimal place or in the last of
/// `places`, whichever is finer, and the text at its own places shows neither
/// the stored number itself nor the stored number in degrees
/// (`docs/formats/sldprt.md`).
fn manager_rounded(
    shown: DisplayNumber,
    stored: f64,
    unit: Option<UnitSymbol>,
    places: Option<u32>,
) -> Option<ParameterValue> {
    let allowed = shown.at_places(places);
    let shows = |symbol: UnitSymbol| allowed.shows(stored * NATIVE_TO_IR / symbol.canonical().0);
    let (millimetres, inches) = (shows(UnitSymbol::Mm), shows(UnitSymbol::In));
    let in_unit = match unit? {
        UnitSymbol::Mm => millimetres && !inches,
        UnitSymbol::In => inches && !millimetres,
        _ => false,
    };
    let other_reading = shown.shows(stored) || shown.shows(stored.to_degrees());
    (shown.number != 0.0 && in_unit && !other_reading)
        .then(|| FiniteReal::new(stored * NATIVE_TO_IR).map(ParameterValue::Number))
        .flatten()
}

/// The literal of a dimension whose text is the bare display `number`, and
/// its value: a length in the definition's length unit `length_unit`, an
/// angle in degrees. The literal's number is the stored value `cache` in that
/// unit where a record stores one, else the displayed number (§5.12).
fn displayed_literal(
    number: f64,
    kind: &ValueKind,
    cache: Option<&ParameterValue>,
    length_unit: Option<UnitSymbol>,
) -> Option<(Node<ParameterRef>, ParameterValue)> {
    let symbol = match kind {
        ValueKind::Quantity(Quantity::LENGTH) => length_unit?,
        ValueKind::Quantity(Quantity::ANGLE) => UnitSymbol::Deg,
        _ => return None,
    };
    let (node, value) = match cache {
        Some(ParameterValue::Number(value)) => (Node::stored(value.get(), symbol.into())?, *value),
        Some(_) => return None,
        None => (
            Node::literal(number, symbol.into())?,
            FiniteReal::new(number * symbol.canonical().0)?,
        ),
    };
    Some((node, ParameterValue::Number(value)))
}

/// Significant decimal digits of one stored value (§5.12).
const LITERAL_DIGITS: usize = 15;
const LITERAL_EXPONENT_DIGITS: usize = LITERAL_DIGITS - 1;

fn significant(value: f64) -> Option<f64> {
    format!("{value:.LITERAL_EXPONENT_DIGITS$e}")
        .parse::<f64>()
        .ok()
        .filter(|rounded| rounded.is_finite())
}

fn cache(
    value: crate::design_read::parameters::ParameterValue,
) -> Option<(ValueKind, ParameterValue)> {
    use crate::design_read::parameters::ParameterValue as Parsed;
    let number = |quantity, value: f64| {
        Some((
            ValueKind::Quantity(quantity),
            ParameterValue::Number(FiniteReal::new(value)?),
        ))
    };
    match value {
        Parsed::Length(length) => number(Quantity::LENGTH, length.get()),
        Parsed::Angle(angle) => number(Quantity::ANGLE, angle.get()),
        Parsed::Real(real) => number(Quantity::REAL, real.get()),
        Parsed::Integer(integer) => number(Quantity::REAL, exact_integer_f64(integer)?),
        Parsed::Boolean(flag) => Some((ValueKind::Boolean, ParameterValue::Boolean(flag))),
        Parsed::String(text) => Some((ValueKind::Text, ParameterValue::Text(text))),
    }
}

fn is_text(text: &str) -> bool {
    let text = text.trim();
    !text.is_empty()
        && !text.contains([
            '+', '-', '*', '/', '^', '=', '<', '>', '(', ')', ',', '"', '@',
        ])
        && text.parse::<f64>().is_err()
}

/// The other parameters that `text`, the text of `entry`, names.
fn named_parameters(
    entry: &Entry<'_>,
    text: &str,
    names: &ParameterNames,
) -> Vec<(Range<usize>, ParameterRef)> {
    let owner = entry.owner.as_ref();
    let reference = |name: &str| {
        names
            .resolve(name, owner)
            .filter(|parameter| **parameter != entry.id)
            .map(|parameter| ParameterRef::new(RefTarget::Parameter(parameter.clone())))
    };
    if is_text(text) {
        let name = text.trim();
        let Some(start) = text.len().checked_sub(text.trim_start().len()) else {
            return Vec::new();
        };
        let Some(end) = start.checked_add(name.len()) else {
            return Vec::new();
        };
        return Some(name)
            .filter(|name| !equation::is_constant(name))
            .and_then(reference)
            .map(|named| (start..end, named))
            .into_iter()
            .collect();
    }
    equation::names(text)
        .into_iter()
        .flatten()
        .filter_map(|name| Some((name.at, reference(&name.text)?)))
        .collect()
}

fn parameter_names(entries: &[Entry<'_>]) -> ParameterNames {
    let mut names = ParameterNames::default();
    for entry in entries {
        let properties = entry.feature.dimension_properties.get(entry.name.as_str());
        names.insert(
            &entry.id,
            &Naming {
                name: entry.name.as_str(),
                equation_id: properties
                    .and_then(|properties| properties.get("EquationId"))
                    .map(String::as_str),
                feature: entry.owner.as_ref(),
                feature_name: Some(entry.feature.name.as_str()).filter(|name| !name.is_empty()),
                global: entry.owner.is_none(),
            },
        );
    }
    names
}

pub(super) mod helix_pitch;
mod holders;
pub(super) mod repeats;
#[derive(Debug, Clone, Copy)]
pub(crate) struct DisplayedLength {
    pub(crate) number: f64,
    pub(crate) mm_per_unit: f64,
}

#[cfg(test)]
mod reading_tests {
    use crate::design_read::parameters::ParameterValue as Stored;
    use cadmpeg_ir::scalar::Length;

    #[test]
    fn a_stored_length_near_its_bare_number_reads_it() {
        let stored = Stored::Length(Length::new(25.4 * (1.0 + 5.0e-10)).unwrap());
        assert!(super::reads_display(&stored, 25.4));
        assert!(!super::reads_display(&stored, 25.5));
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod stored_tests {
    use super::{ConfigurationMaps, Decoded, NamedScalar, StatedParameter, Statement};
    use crate::records::FeatureInputScalarRole;
    use crate::resolved_features::stream_votes::StreamVotes;

    #[test]
    fn a_stored_dimension_is_the_one_of_the_active_configuration() {
        let lanes = [("a", "0"), ("b", "1")].map(|(id, slot)| crate::records::FeatureInputLane {
            configuration: Some(slot.to_owned()),
            ..crate::test_support::history::bare_lane(id)
        });
        let mut decoded = Decoded::new(&[], &lanes, &ConfigurationMaps::default());
        decoded.votes = StreamVotes::new(Some(1));
        let scalars = [2.0, 3.0]
            .into_iter()
            .enumerate()
            .map(|(stream, length)| NamedScalar {
                stated: Some(Statement::Parameter(StatedParameter::Length(length))),
                role: FeatureInputScalarRole::Native,
                stream: Some(stream),
                value: Some(length),
                class: None,
            });
        decoded.named.insert(("feature", "D1"), scalars.collect());
        let stored = decoded.stored_dimension("feature", "D1");
        let value = format!("{:?}", stored.and_then(|typed| typed.value));
        assert!(value.contains('3'), "{value}");
    }
}
