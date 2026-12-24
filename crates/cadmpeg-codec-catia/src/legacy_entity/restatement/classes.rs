// SPDX-License-Identifier: Apache-2.0
//! The names of the classes that a legacy record states by their identity
//! (`docs/formats/catia.md` §7.1).

use crate::wire::stored_identity::StoredIdentity;

/// The class whose stored identity is `link`. The definition of a class is an
/// entity of a document that comes with the application.
pub(super) fn named(link: &[u8]) -> Option<&'static str> {
    let identity = StoredIdentity::read(link)?;
    let number = identity.entity()?;
    let (_, classes) = DOCUMENTS
        .iter()
        .find(|(document, _)| *document == identity.document)?;
    let place = classes
        .binary_search_by_key(&number, |(number, _)| *number)
        .ok()?;
    Some(classes[place].1)
}

/// The classes of each document, by the entity that defines them.
type Document = ([u8; 16], &'static [(u32, &'static str)]);

const DOCUMENTS: [Document; 11] = [
    (
        [
            0xac, 0x96, 0x03, 0x67, 0x00, 0x00, 0x00, 0x5a, 0x37, 0xf3, 0x5c, 0x49, 0x00, 0x00,
            0x00, 0x01,
        ],
        &[
            (3, "UdfFeatureSet"),
            (4, "UdfFeature"),
            (6, "UdfFeatureOutput"),
        ],
    ),
    (
        [
            0x80, 0x86, 0xf0, 0x1c, 0x00, 0x00, 0x6e, 0xf1, 0x35, 0xda, 0xeb, 0xc0, 0x00, 0x0b,
            0x71, 0xb7,
        ],
        &[
            (35, "Formula"),
            (38, "RelationExpFct"),
            (42, "RelationSymetric"),
            (43, "RelationSet"),
            (173, "DesignTable"),
            (177, "ParameterSet"),
        ],
    ),
    (
        [
            0x09, 0xdc, 0x64, 0x11, 0x00, 0x00, 0x01, 0x1e, 0x35, 0xdc, 0x47, 0xa1, 0x00, 0x00,
            0x00, 0x01,
        ],
        &[
            (4, "MechanicalPart"),
            (10, "Solid"),
            (13, "MechanicalShapeFeature"),
            (16, "FeatureAXIS"),
            (18, "FeatureFSUR"),
            (19, "FeatureRSUR"),
            (20, "FeatureFEDGE"),
            (21, "FeatureREDGE"),
            (22, "FeatureFVERTEX"),
            (23, "FeatureBORDERREDGE"),
            (24, "FeatureWIREREDGE"),
            (25, "FeatureBORDERFVERTEX"),
            (26, "FeatureWIREFVERTEX"),
            (28, "ConstraintASM"),
            (30, "ConstraintDYS"),
            (61, "AsmBloc"),
            (62, "MechanicalTool"),
            (68, "DefaultValuesBag"),
            (69, "MechanicalPartProperties"),
            (77, "GSMTool"),
            (87, "MfInput"),
            (106, "HybridBody"),
        ],
    ),
    (
        [
            0x09, 0xdc, 0x64, 0x11, 0x00, 0x00, 0x00, 0xeb, 0x35, 0xdc, 0x48, 0x00, 0x00, 0x00,
            0x00, 0x01,
        ],
        &[
            (8, "2DAxis_HDirection"),
            (9, "2DAxis_VDirection"),
            (10, "SolveManager"),
            (11, "SketchSupport"),
            (12, "2DPoint"),
            (13, "2DLine"),
            (14, "2DCircle"),
            (15, "2DEllipse"),
            (18, "2DSplineCurve"),
            (19, "2DCstPoint"),
            (20, "2DCstPointTangent"),
            (28, "2DAxis_Origin"),
        ],
    ),
    (
        [
            0x80, 0x9b, 0xe8, 0x25, 0x00, 0x00, 0x58, 0x4b, 0x36, 0xfa, 0x40, 0xd8, 0x00, 0x08,
            0x11, 0x9e,
        ],
        &[
            (4, "GSMMonoDim"),
            (5, "GSMBiDim"),
            (10, "GSMPoint"),
            (17, "GSMLine"),
            (24, "GSMCircle"),
            (32, "GSMCurvePar"),
            (33, "GSMCurve"),
            (35, "GSMCorner"),
            (36, "GSMBoundary"),
            (38, "GSMDirection"),
            (40, "GSMPlane"),
            (52, "GSMOffset"),
            (53, "GSMSweep"),
            (57, "GSMFill"),
            (59, "GSMLoft"),
            (62, "GSMFillet"),
            (64, "GSMIntersect"),
            (65, "GSMProject"),
            (66, "GSMAssemble"),
            (68, "GSMSplit"),
            (71, "GSMNear"),
            (74, "GSMSymmetry"),
            (75, "GSMRotate"),
            (76, "GSMTranslate"),
            (77, "GSMAffinity"),
            (78, "GSMExtrude"),
            (79, "GSMRevol"),
            (80, "GSMExtract"),
            (87, "GSMExtremum"),
            (92, "GSMHelix"),
            (93, "GSMBlend"),
        ],
    ),
    (
        [
            0x09, 0xdc, 0x64, 0x11, 0x00, 0x00, 0x00, 0xe9, 0x35, 0xdc, 0x49, 0x78, 0x00, 0x00,
            0x00, 0x01,
        ],
        &[
            (3, "Direction"),
            (4, "Axis1"),
            (6, "SimpleLimit"),
            (9, "Limit"),
            (10, "ChamferRibbon"),
            (11, "Chamfer"),
            (12, "CircPattern"),
            (13, "PullDir"),
            (14, "Draft"),
            (18, "CstEdgeRibbon"),
            (22, "EdgeFillet"),
            (24, "HoleTaperedType"),
            (26, "HoleCounterBoredType"),
            (27, "HoleCounterDrilledType"),
            (28, "HoleLimit"),
            (29, "Hole"),
            (30, "Mirror"),
            (32, "Pad"),
            (33, "Pocket"),
            (34, "RectPattern"),
            (36, "Shaft"),
            (39, "Shell"),
            (40, "Split"),
            (43, "Rib"),
            (44, "Slot"),
            (45, "Thickness"),
            (47, "Add"),
            (48, "Remove"),
            (49, "Intersect"),
            (50, "Assemble"),
            (51, "Trim"),
            (53, "Profile"),
            (54, "CenterCurve"),
            (55, "UserPattern"),
            (58, "ThickSurface"),
            (60, "GenerativeTool"),
            (78, "PatternSpacing"),
        ],
    ),
    (
        [
            0x09, 0xdc, 0x64, 0x11, 0x00, 0x00, 0x01, 0x03, 0x35, 0xdc, 0x48, 0x53, 0x00, 0x00,
            0x00, 0x01,
        ],
        &[(2, "PRTSketch")],
    ),
    (
        [
            0x80, 0x89, 0x98, 0xc7, 0x00, 0x00, 0x4e, 0x46, 0x36, 0x4c, 0x06, 0x69, 0x00, 0x09,
            0x8f, 0x57,
        ],
        &[
            (2, "BrpBRedge"),
            (3, "BrpLocation"),
            (4, "BrpIRedge"),
            (5, "BrpRsur"),
            (6, "BrpVertex"),
            (7, "BrpWire"),
            (8, "ShortBrpLocation"),
        ],
    ),
    (
        [
            0x83, 0x01, 0x43, 0x2b, 0x00, 0x00, 0x01, 0xb1, 0x39, 0x18, 0x21, 0x32, 0x00, 0x00,
            0x00, 0x01,
        ],
        &[(2, "AxisSystem")],
    ),
    (
        [
            0x69, 0x0b, 0x9e, 0x16, 0x00, 0x00, 0x1c, 0x23, 0x35, 0xdd, 0x39, 0x05, 0x00, 0x04,
            0xc6, 0xf9,
        ],
        &[(5, "MaterialFeature")],
    ),
    (
        [
            0x80, 0x92, 0x6f, 0x31, 0x00, 0x00, 0x26, 0x3d, 0x38, 0xa3, 0xdb, 0x44, 0x00, 0x0a,
            0x08, 0x13,
        ],
        &[(7, "SAMIsotropicMaterial")],
    ),
];
