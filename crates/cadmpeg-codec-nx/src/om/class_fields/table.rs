// SPDX-License-Identifier: Apache-2.0
//! The own fields of the classes whose field list is known.

/// A class without its `UGS::`, and its own fields in their order.
///
/// `type*3` is three such fields. `[]` is a list, `[3]` is an array, and `?`
/// is an optional field. `name:type` names an optional field as the section
/// declares it, without `m_`. A row counts only where the hash of its types is
/// the signature that a section states ([`signature`](super::signature)).
pub(super) const ROWS: &[(&str, &str)] = &[
    ("CM_object", "link*2"),
    ("CM_reference", "held number link? held[]?"),
    ("CONSTR_DIM_PARMS", "id"),
    ("CONSTR_DIST_PARMS", "truth"),
    ("CONSTR_PARMS", "id[] short"),
    ("CSYSTEM", "real held truth number?"),
    ("CSYSTEM_xform_parms", "id"),
    ("DATUM_CSYS_PARMS", "held id*2 id[3]*2 number*2 truth*6"),
    ("DATUM_PARMS", "held[] number short byte truth*4"),
    ("DATUM_PLANE_PARMS", "held link"),
    ("DIRR", "real[3]*2 held"),
    ("DIRR_line_parms", "id truth"),
    ("DPLANE_CONSTR_PARMS", "id truth"),
    (
        "EDGE_REFERENCE",
        "link[2] number[2] id topology usedby_fref_list:link? snapshot:held?",
    ),
    ("EREF_curve_snapshot", "id truth"),
    (
        "FACE_REFERENCE",
        "link number id topology usedby_fref_list:link? held?",
    ),
    ("FEATURE_PARMS", "held[] held number truth held?*3"),
    ("NAMREC", "string number"),
    ("OM::OptAttValue", "held link"),
    ("OM::OptIntValue", "number"),
    ("OM::OptPointerValue", "link"),
    ("OM::TaggedObject", "id"),
    ("OM::VersionedObject", "short*2"),
    ("POINT", "real[3] held truth*2 short?"),
    (
        "POINT_on_curve_parms",
        "real real[3] real id*2 number*2 id truth*2 id?",
    ),
    ("POINT_parms", "number"),
    ("POINT_three_scalars_parms", "id*3"),
    ("RM_displayable_entity", "number short*2"),
    ("RM_double_record_area", "real[]"),
    (
        "RM_entity",
        "link held short*4 first_record_area:held? userAttributeList:held? number? truth? \
         string?",
    ),
    ("RM_int_record_area", "number[]"),
    ("RM_link_record_area", "link[]"),
    ("RM_one_complex_record_area", "held"),
    ("RM_one_int_record_area", "number"),
    ("RM_one_link_record_area", "link"),
    ("RM_record_area", "held number"),
    ("SCALAR", "real link number"),
    ("SCALAR_exp_parms", "id number held?"),
    ("SCALAR_generic", "held string"),
    ("SCALAR_generic_parms", "id[]*2 held[] number*5 truth"),
    ("SO", "held number link[]? number?"),
    ("SO_parms", "id[] link held*2 number*2 short*2 held?"),
    ("XFORM", "real[3]*3 real held truth"),
    ("XFORM_parms", "truth*3"),
    ("XFORM_point_two_dirs_parms", "id*4"),
    ("XformPlaneAxisPointParms", "id*4"),
    // The operands of an extrude.
    ("DIRR_plane_parms", "id truth"),
    ("EXTRUDE", "held[]*5 number*2 truth"),
    ("LABEL_tag_labels", "number[] id"),
    ("LABEL_tags_label", "id[] number[] held number?"),
    ("LIMITS_NON_SYMMETRIC", "held[2]"),
    ("LIMITS_SYMMETRIC", "held"),
    ("SNAP_TO", "number*2 byte truth"),
    ("SNAP_TO_distance", "link number"),
    ("SNAP_TO_selected", "held link id"),
    ("SNAP_TO_thru", "link id"),
    ("TAPER", "number"),
    ("THICKEN", "held[]*2 number"),
];
