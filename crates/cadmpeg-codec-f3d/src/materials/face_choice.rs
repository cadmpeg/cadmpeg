// SPDX-License-Identifier: Apache-2.0
//! The entry that gives the appearance of a face
//! ([spec §3.2](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/f3d.md#32-materials)).

use cadmpeg_ir::appearance::Appearance;
use cadmpeg_ir::ids::BodyId;
use cadmpeg_ir::topology::Color;

use super::{EntryOwner, FaceAppearanceAssignment};
use crate::records::references::DesignVisualToken;

/// The entries that a [`FaceChoice`] rests on.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ChoiceOrigin {
    /// Every entry with the GUID of the face.
    Stated,
    /// The entries in the record of the body of the face, beside others.
    OwnBody,
    /// Entries of other records, or some of several that differ in the record of
    /// the body of the face. Other entries also hold when the own one states no
    /// colour and its visual token selects no decoded appearance.
    Assumed,
}

/// What a face shows, of the entries with its GUID.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct FaceChoice<'a> {
    /// `None` when the entries name different appearances.
    pub(crate) visual_guid: Option<&'a DesignVisualToken>,
    pub(crate) color: Option<Color>,
    /// The entries store different colours, and none is stated.
    pub(crate) colors_differ: bool,
    pub(crate) origin: ChoiceOrigin,
}

/// Whether two visual tokens are equal without regard to letter case and
/// `shown` gives one asset for both.
fn agree<'a>(
    left: &DesignVisualToken,
    right: &DesignVisualToken,
    shown: &impl Fn(&DesignVisualToken) -> Option<&'a Appearance>,
) -> bool {
    let asset = |token| shown(token).map(|appearance| &appearance.id);
    left.matches(right) && asset(left) == asset(right)
}

impl<'a> FaceChoice<'a> {
    /// What all of `entries` state together.
    fn of(
        entries: &[&'a FaceAppearanceAssignment],
        origin: ChoiceOrigin,
        shown: &impl Fn(&DesignVisualToken) -> Option<&'a Appearance>,
    ) -> Self {
        let first = entries.first().map(|entry| &entry.visual_guid);
        let mut colors = entries.iter().filter_map(|entry| entry.color);
        let color = colors.next();
        let colors_differ = colors.any(|other| Some(other) != color);
        Self {
            visual_guid: first.filter(|first| {
                entries
                    .iter()
                    .all(|entry| agree(&entry.visual_guid, first, shown))
            }),
            color: color.filter(|_| !colors_differ),
            colors_differ,
            origin,
        }
    }

    /// Choose for a face of `body` from the `entries` with its GUID.
    ///
    /// Entries that differ yield to those in the record of `body`, which give
    /// both the appearance and the colour. When these name no appearance,
    /// or one without an asset and no colour, the entries of the common form
    /// hold, and without one all entries. `shown`
    /// gives the asset of a visual token.
    pub(crate) fn for_face(
        entries: &[&'a FaceAppearanceAssignment],
        body: Option<&BodyId>,
        shown: impl Fn(&DesignVisualToken) -> Option<&'a Appearance>,
    ) -> Self {
        let own = entries
            .iter()
            .copied()
            .filter(|entry| {
                matches!((&entry.owner, body), (EntryOwner::Body(owner), Some(body)) if owner == body)
            })
            .collect::<Vec<_>>();
        let all = Self::of(entries, ChoiceOrigin::Stated, &shown);
        let one_color = entries
            .windows(2)
            .all(|pair| pair[0].color == pair[1].color);
        if all.visual_guid.is_some() && one_color {
            let others = own.is_empty()
                && entries
                    .iter()
                    .all(|entry| matches!(entry.owner, EntryOwner::Body(_)));
            let origin = if others {
                ChoiceOrigin::Assumed
            } else {
                ChoiceOrigin::Stated
            };
            return Self { origin, ..all };
        }

        let common = entries
            .iter()
            .copied()
            .filter(|entry| entry.common_form)
            .collect::<Vec<_>>();
        let rest = Self::of(
            if common.is_empty() { entries } else { &common },
            ChoiceOrigin::Assumed,
            &shown,
        );
        let origin = if own.len() == entries.len() {
            ChoiceOrigin::Stated
        } else {
            ChoiceOrigin::OwnBody
        };
        let own = Self::of(&own, origin, &shown);
        let Some(token) = own.visual_guid else {
            return rest;
        };
        let asset = shown(token);
        if own.color.is_some() {
            return own;
        }
        if asset.is_none() && (rest.color.is_some() || rest.visual_guid.and_then(&shown).is_some())
        {
            return rest;
        }
        // The appearance can have no colour that the entry defers to.
        let needs_color =
            own.colors_differ || asset.is_none_or(|appearance| appearance.base_color.is_none());
        let color = rest.color.filter(|_| {
            needs_color
                && rest
                    .visual_guid
                    .is_some_and(|other| agree(other, token, &shown))
        });
        let origin = if own.colors_differ && color.is_some() {
            ChoiceOrigin::Assumed
        } else {
            origin
        };
        Self {
            color,
            colors_differ: own.colors_differ && color.is_none(),
            origin,
            ..own
        }
    }
}
