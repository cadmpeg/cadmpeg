// SPDX-License-Identifier: Apache-2.0
//! The selections of the part's features (§5.8).

use std::collections::BTreeMap;

use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::construction::{
    Construction, ConstructionInput, ConstructionKind, InputReference,
};
use cadmpeg_ir::design::ids::ContainerId;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::names::{CodecName, NativeName, NativeNameValue};
use cadmpeg_ir::design::options::{NativeOption, NativeOptions, ProfileRef};
use cadmpeg_ir::design::refs::Member;
use cadmpeg_ir::design::selection::{
    Anchor, MemberOrder, Members, PickTarget, Picked, Picks, Selection,
};

use crate::operation::Record;
use crate::sketch::record::SketchRecord;

/// Where a feature sits in the part.
#[derive(Clone, Copy)]
pub(super) enum Place<'a> {
    /// A member of a body, after the members `before` in stored order.
    Body {
        container: &'a ContainerId,
        before: &'a [Member],
        /// The feature is the first to build material in the body.
        first: bool,
    },
    /// A member of an unordered container.
    Unordered,
}

impl Place<'_> {
    /// Whether the place orders `feature` before the one that sits here.
    fn orders_before(self, feature: &FeatureId) -> bool {
        match self {
            Self::Unordered => true,
            Self::Body { before, .. } => before
                .iter()
                .any(|member| matches!(member, Member::Feature(id) if id == feature)),
        }
    }

    /// The anchor of the feature's selections.
    pub(super) const fn anchor(self) -> Anchor {
        match self {
            Self::Body { .. } => Anchor::Input,
            Self::Unordered => Anchor::Current,
        }
    }
}

/// A selection whose members are stored and not read.
pub(super) const fn unread<O: MemberOrder>(at: Anchor) -> Selection<O> {
    Selection {
        at,
        picks: Picks::Unread,
        native: None,
    }
}

pub(super) fn named<O: MemberOrder>(
    at: Anchor,
    picks: Vec<Picked>,
) -> Result<Selection<O>, CodecError> {
    Ok(Selection {
        at,
        picks: Picks::Named(Members::new(picks).map_err(CodecError::malformed)?),
        native: None,
    })
}

pub(super) const fn picked(target: PickTarget) -> Picked {
    Picked {
        target,
        context: None,
        native: None,
        domain: None,
        witness: None,
        resolved: None,
        resolution: None,
    }
}

/// A pick that carries the source record's name.
pub(super) fn picked_record(target: PickTarget, record: &str) -> Result<Picked, CodecError> {
    let value = NonBlankString::new(record)
        .ok_or_else(|| CodecError::malformed("CATIA record name is blank"))?;
    Ok(Picked {
        native: Some(NativeName {
            codec: cadmpeg_ir::codec_id!("catia"),
            value: NativeNameValue::Text(value),
        }),
        ..picked(target)
    })
}

/// The whole of `sketch` as a profile. A pick names the sketch where the
/// place orders its feature before the holder, and its design object
/// elsewhere.
pub(super) fn sketch_profile(
    sketch: &SketchRecord,
    place: Place<'_>,
) -> Result<ProfileRef, CodecError> {
    let pick = if place.orders_before(&sketch.feature) {
        picked(PickTarget::Sketch(sketch.id.clone()))
    } else {
        picked_record(PickTarget::Native { within: None }, &sketch.native_ref)?
    };
    named(place.anchor(), vec![pick])
}

/// The body that lists the feature, or bodies the decoder does not read.
pub(super) fn own_body<O: MemberOrder>(place: Place<'_>) -> Result<Selection<O>, CodecError> {
    match place {
        Place::Body { container, .. } => named(
            Anchor::Input,
            vec![picked(PickTarget::ContainerResult(container.clone()))],
        ),
        Place::Unordered => Ok(unread(Anchor::Current)),
    }
}

pub(super) fn construction<K: ConstructionKind>(input: ConstructionInput) -> Construction<K> {
    Construction {
        inputs: vec![input],
        after: Vec::new(),
        solution: None,
        mode: None,
        resolved: None,
        resolved_in: BTreeMap::new(),
    }
}

/// A construction whose inputs are stored and not read.
pub(super) fn unread_construction<K: ConstructionKind>(at: Anchor) -> Construction<K> {
    construction(ConstructionInput {
        role: None,
        reference: Some(InputReference::Picks(unread(at))),
        value: None,
        reversed: None,
    })
}

/// The features that `record`'s payload relations select, as an option. A
/// pick names a feature where the place orders it before the record's, and
/// that feature's design object elsewhere.
pub(super) fn parents<'a>(
    record: &Record,
    place: Place<'_>,
    lookup: impl Fn(&FeatureId) -> Option<&'a Record>,
) -> Result<NativeOptions, CodecError> {
    let pick = |feature: &FeatureId| {
        if place.orders_before(feature) {
            return Ok(Some(picked(PickTarget::Feature(feature.clone()))));
        }
        lookup(feature)
            .map(|record| picked_record(PickTarget::Native { within: None }, &record.native_ref))
            .transpose()
    };
    let mut options = NativeOptions::new();
    let picks = record
        .parents
        .iter()
        .filter_map(|feature| pick(feature).transpose())
        .collect::<Result<Vec<_>, CodecError>>()?;
    if !picks.is_empty() {
        let key = CodecName::new(&cadmpeg_ir::codec_id!("catia"), "parents")
            .ok_or_else(|| CodecError::malformed("CATIA option key is blank"))?;
        options.insert(
            key,
            NativeOption::OrderedSelection(named(place.anchor(), picks)?),
        );
    }
    Ok(options)
}
