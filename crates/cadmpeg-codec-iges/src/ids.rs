// SPDX-License-Identifier: Apache-2.0
//! The one route from decoded numbers to IR identities.
//!
//! An identity key must be non-empty and carry no `#` and no whitespace. A
//! [`Stem`] is built only from decoded numbers and the fixed [`Word`]s spelled
//! in this crate's source, so every key this module builds satisfies that
//! grammar and the minters below are total. No stem can be built from
//! file-derived text, so no decoded label can reach a minting failure.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::fmt;

use cadmpeg_ir::ids::{
    AppearanceBindingId, AppearanceId, BodyId, CoedgeId, CurveId, EdgeId, FaceId, IdentityKey,
    LoopId, OccurrenceId, PcurveId, PmiId, PointId, ProceduralCurveId, ProceduralSurfaceId,
    ProductDefinitionId, RegionId, ShellId, SurfaceId, VertexId,
};

pub(crate) fn directory_lookup_key<'a>(
    prefix: &str,
    sequence: u32,
    storage: &'a mut [u8],
) -> Option<&'a str> {
    const DIGITS: &[u8; 10] = b"0123456789";
    let mut digits = [0_u8; 10];
    let mut value = sequence;
    let mut start = digits.len();
    loop {
        start = start.checked_sub(1)?;
        digits[start] = *DIGITS.get(usize::try_from(value % 10).ok()?)?;
        value = value.checked_div(10)?;
        if value == 0 {
            break;
        }
    }
    let length = prefix.len().checked_add(digits.len().checked_sub(start)?)?;
    let result = cadmpeg_core::bytes::slot_mut(storage, 0, length).ok()?;
    cadmpeg_core::bytes::overwrite(result, 0, prefix.as_bytes()).ok()?;
    cadmpeg_core::bytes::overwrite(result, prefix.len(), &digits[start..]).ok()?;
    std::str::from_utf8(result).ok()
}

pub(crate) trait Ordinal: Copy {
    /// The number retained without allocating its decimal spelling.
    fn piece(self) -> Piece;

    /// This number read as a Directory sequence, if it is one.
    fn sequence(self) -> Option<u32>;
}

impl Ordinal for u32 {
    fn piece(self) -> Piece {
        Piece::Unsigned(u64::from(self))
    }

    fn sequence(self) -> Option<u32> {
        Some(self)
    }
}

impl Ordinal for usize {
    fn piece(self) -> Piece {
        Piece::Index(self)
    }

    fn sequence(self) -> Option<u32> {
        u32::try_from(self).ok()
    }
}

impl Ordinal for i64 {
    fn piece(self) -> Piece {
        Piece::Signed(self)
    }

    fn sequence(self) -> Option<u32> {
        u32::try_from(self).ok()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Word {
    Body,
    BoundedPlane,
    End,
    Face,
    FreeGeometry,
    ImplicitOuter,
    LegacySingleParent,
    PlacedDirectrix,
    PlacedFirstRail,
    PlacedGeneratrix,
    PlacedSecondRail,
    PlacedSource,
    ReversedRail,
    Start,
}

impl Word {
    pub(crate) const fn text(self) -> &'static str {
        match self {
            Self::Body => "body",
            Self::BoundedPlane => "bounded-plane",
            Self::End => "end",
            Self::Face => "face",
            Self::FreeGeometry => "free-geometry",
            Self::ImplicitOuter => "implicit-outer",
            Self::LegacySingleParent => "legacy-single-parent",
            Self::PlacedDirectrix => "placed-directrix",
            Self::PlacedFirstRail => "placed-first-rail",
            Self::PlacedGeneratrix => "placed-generatrix",
            Self::PlacedSecondRail => "placed-second-rail",
            Self::PlacedSource => "placed-source",
            Self::ReversedRail => "reversed-rail",
            Self::Start => "start",
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Piece {
    Text(&'static str),
    Unsigned(u64),
    Index(usize),
    Signed(i64),
}

impl fmt::Display for Piece {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Text(text) => formatter.write_str(text),
            Self::Unsigned(value) => value.fmt(formatter),
            Self::Index(value) => value.fmt(formatter),
            Self::Signed(value) => value.fmt(formatter),
        }
    }
}

const INLINE_PIECES: usize = 8;

#[derive(Debug, Clone, PartialEq, Eq)]
enum StemPieces {
    Inline {
        items: [Piece; INLINE_PIECES],
        len: usize,
    },
    Overflow(Vec<Piece>),
}

impl StemPieces {
    fn new(first: Piece) -> Self {
        let mut items = [Piece::Text(""); INLINE_PIECES];
        items[0] = first;
        Self::Inline { items, len: 1 }
    }

    fn push(&mut self, piece: Piece) {
        match self {
            Self::Inline { items, len } if *len < INLINE_PIECES => {
                if let Some(next) = len.checked_add(1) {
                    items[*len] = piece;
                    *len = next;
                } else {
                    let mut overflow = Vec::from(&items[..*len]);
                    overflow.push(piece);
                    *self = Self::Overflow(overflow);
                }
            }
            Self::Inline { items, len } => {
                let mut overflow = Vec::from(&items[..*len]);
                overflow.push(piece);
                *self = Self::Overflow(overflow);
            }
            Self::Overflow(items) => items.push(piece),
        }
    }

    fn iter(&self) -> impl Iterator<Item = &Piece> {
        let slice: &[Piece] = match self {
            Self::Inline { items, len } => &items[..*len],
            Self::Overflow(items) => items,
        };
        slice.iter()
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Stem {
    pieces: StemPieces,
    origin: Option<u32>,
}

impl Stem {
    pub(crate) fn directory(sequence: impl Ordinal) -> Self {
        let mut stem = Self {
            pieces: StemPieces::new(Piece::Text("D")),
            origin: sequence.sequence(),
        };
        stem.pieces.push(sequence.piece());
        stem
    }

    pub(crate) fn word(word: Word) -> Self {
        Self {
            pieces: StemPieces::new(Piece::Text(word.text())),
            origin: None,
        }
    }

    pub(crate) fn word_directory(word: Word, sequence: impl Ordinal) -> Self {
        let mut stem = Self::word(word);
        stem.pieces.push(Piece::Text("-D"));
        stem.pieces.push(sequence.piece());
        stem
    }

    pub(crate) fn number(value: impl Ordinal) -> Self {
        Self {
            pieces: StemPieces::new(value.piece()),
            origin: None,
        }
    }

    pub(crate) const fn origin(&self) -> Option<u32> {
        self.origin
    }

    fn key(&self) -> IdentityKey {
        IdentityKey::encode_key_text(&self.to_string())
    }

    pub(crate) fn child(&self, sequence: impl Ordinal) -> Self {
        self.derive(Piece::Text(":D"), sequence.piece())
    }

    pub(crate) fn slot(&self, index: impl Ordinal) -> Self {
        self.derive(Piece::Text(":"), index.piece())
    }

    pub(crate) fn part(&self, word: Word) -> Self {
        self.derive(Piece::Text(":"), Piece::Text(word.text()))
    }

    pub(crate) fn tail(&self, word: Word) -> Self {
        self.derive(Piece::Text("-"), Piece::Text(word.text()))
    }

    pub(crate) fn tail_index(&self, index: impl Ordinal) -> Self {
        self.derive(Piece::Text("-"), index.piece())
    }

    fn derive(&self, separator: Piece, value: Piece) -> Self {
        let mut result = self.clone();
        result.pieces.push(separator);
        result.pieces.push(value);
        result
    }
}

impl fmt::Display for Stem {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        for piece in self.pieces.iter() {
            piece.fmt(formatter)?;
        }
        Ok(())
    }
}

/// One part of a key that a [`Stem`] spells.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum KeyPart<'a> {
    Directory(u32),
    Number(usize),
    Text(&'a str),
}

impl<'a> KeyPart<'a> {
    pub(crate) fn all(key: &'a str) -> impl Iterator<Item = Self> {
        key.split([':', '-']).map(|text| {
            if let Some(sequence) = text.strip_prefix('D').and_then(|text| text.parse().ok()) {
                Self::Directory(sequence)
            } else if let Ok(number) = text.parse() {
                Self::Number(number)
            } else {
                Self::Text(text)
            }
        })
    }
}

/// The id of a record of `kind` that the writer derives from the record
/// `source`. A `part` that starts with `@` tells one copy from another.
pub(crate) fn writer_id(kind: &str, source: &str, part: impl fmt::Display) -> String {
    format!("iges:writer:{kind}#{}{part}", source.replace('#', "/"))
}

/// The decoded record of which `id` is a copy, through the copies that
/// [`writer_id`] names, or `id` itself.
pub(crate) fn decoded_source(id: &str) -> Option<String> {
    let mut id = id.to_owned();
    loop {
        if id.starts_with("iges:model:") {
            return Some(id);
        }
        let (kind, copied) = id.strip_prefix("iges:writer:")?.split_once('#')?;
        let copied = copied.rsplit_once('@').map_or(copied, |(copied, _)| copied);
        let source = copied.replacen('/', "#", 1);
        if source.split(':').nth(2)?.split_once('#')?.0 != kind {
            return None;
        }
        id = source;
    }
}

/// Declare one minter over a const-admitted `iges:{scope}:{kind}` namespace.
macro_rules! minter {
    ($(#[$meta:meta])* $name:ident, $ty:ty, $scope:literal, $kind:literal) => {
        $(#[$meta])*
        pub(crate) fn $name(stem: &Stem) -> $ty {
            <$ty>::compose(
                &cadmpeg_ir::identity_namespace!("iges", $scope, $kind),
                stem.key(),
            )
        }
    };
}

minter!(
    /// The body named by this key.
    body,
    BodyId,
    "model",
    "body"
);
minter!(
    /// The coedge named by this key.
    coedge,
    CoedgeId,
    "model",
    "coedge"
);
minter!(
    /// The curve named by this key.
    curve,
    CurveId,
    "model",
    "curve"
);
minter!(
    /// The drawing record named by this key.
    drawing,
    cadmpeg_ir::ids::DrawingId,
    "model",
    "drawing"
);
minter!(
    /// The edge named by this key.
    edge,
    EdgeId,
    "model",
    "edge"
);
minter!(
    /// The face named by this key.
    face,
    FaceId,
    "model",
    "face"
);
minter!(
    /// The loop named by this key.
    r#loop,
    LoopId,
    "model",
    "loop"
);
minter!(
    /// The occurrence named by this key.
    occurrence,
    OccurrenceId,
    "model",
    "occurrence"
);
minter!(
    /// The pcurve named by this key.
    pcurve,
    PcurveId,
    "model",
    "pcurve"
);
minter!(
    /// The point named by this key.
    point,
    PointId,
    "model",
    "point"
);
minter!(
    /// The procedural curve named by this key.
    procedural_curve,
    ProceduralCurveId,
    "model",
    "procedural-curve"
);
minter!(
    /// The procedural surface named by this key.
    procedural_surface,
    ProceduralSurfaceId,
    "model",
    "procedural-surface"
);
minter!(
    /// The product definition named by this key.
    product_definition,
    ProductDefinitionId,
    "model",
    "product-definition"
);
minter!(
    /// The region named by this key.
    region,
    RegionId,
    "model",
    "region"
);
minter!(
    /// The shell named by this key.
    shell,
    ShellId,
    "model",
    "shell"
);
minter!(
    /// The surface named by this key.
    surface,
    SurfaceId,
    "model",
    "surface"
);
minter!(
    /// The vertex named by this key.
    vertex,
    VertexId,
    "model",
    "vertex"
);
minter!(
    /// The PMI annotation named by this key.
    pmi,
    PmiId,
    "model",
    "pmi"
);
minter!(
    /// The appearance named by this Directory colour definition key.
    appearance_color,
    AppearanceId,
    "appearance",
    "color"
);
minter!(
    /// The appearance named by this standard colour number.
    appearance_standard,
    AppearanceId,
    "appearance",
    "standard"
);
minter!(
    /// The appearance binding named by this key.
    appearance_binding,
    AppearanceBindingId,
    "model",
    "appearance-binding"
);

/// The id of the native record of the Directory Entry at this sequence.
#[derive(Clone, Copy)]
pub(crate) struct DirectoryId(pub(crate) u32);

impl DirectoryId {
    const NAMESPACE: &str = "iges:entity:directory#";

    /// The sequence that `id` names, where it is such an id.
    pub(crate) fn sequence(id: &str) -> Option<u32> {
        id.strip_prefix(Self::NAMESPACE)?.parse().ok()
    }
}

impl fmt::Display for DirectoryId {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(formatter, "{}{}", Self::NAMESPACE, self.0)
    }
}

impl serde::Serialize for DirectoryId {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_str(self)
    }
}

pub(crate) fn directory_entity(sequence: u32) -> String {
    DirectoryId(sequence).to_string()
}

#[cfg(test)]
mod tests {
    use super::{curve, decoded_source, directory_lookup_key, writer_id, KeyPart, Stem, Word};

    #[test]
    fn directory_lookup_key_uses_stack_storage_for_full_u32_range() {
        let mut storage = [0_u8; 64];
        assert_eq!(
            directory_lookup_key("iges:model:surface#D", 0, &mut storage),
            Some("iges:model:surface#D0")
        );
        assert_eq!(
            directory_lookup_key("iges:model:edge#D", u32::MAX, &mut storage),
            Some("iges:model:edge#D4294967295")
        );
        let mut short = [0_u8; 3];
        assert_eq!(
            directory_lookup_key("iges:model:edge#D", 1, &mut short),
            None
        );
    }

    #[test]
    fn the_parts_of_a_key_are_those_of_its_stem() {
        let parts = |stem: Stem| {
            let key = stem.to_string();
            KeyPart::all(&key)
                .map(|part| match part {
                    KeyPart::Directory(sequence) => format!("directory {sequence}"),
                    KeyPart::Number(number) => format!("number {number}"),
                    KeyPart::Text(text) => format!("text {text}"),
                })
                .collect::<Vec<_>>()
        };
        assert_eq!(
            parts(
                Stem::directory(1_u32)
                    .child(3_u32)
                    .slot(2_usize)
                    .tail(Word::End)
            ),
            ["directory 1", "directory 3", "number 2", "text end"]
        );
        assert_eq!(
            parts(Stem::word_directory(Word::BoundedPlane, 5_u32).tail_index(1_usize)),
            ["text bounded", "text plane", "directory 5", "number 1"]
        );
    }

    #[test]
    fn a_copy_of_a_copy_has_the_source_of_the_first() {
        let source = curve(&Stem::directory(7_u32));
        let copy = writer_id("curve", source.as_str(), "@use0");
        let again = writer_id("curve", &copy, "@use1");
        assert_eq!(decoded_source(&again).as_deref(), Some(source.as_str()));
        assert_eq!(
            decoded_source(&writer_id("pcurve", source.as_str(), "")),
            None
        );
    }
}
