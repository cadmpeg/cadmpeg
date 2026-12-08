// SPDX-License-Identifier: Apache-2.0
//! Rewrite the identities owned by these fields.

use super::{
    AngularGeneral, ExternalDocument, GeneralTolerance, GeneratedFrom, InstanceBodies,
    LinearGeneral, LinearGeneralClass, ListedContent, MemberAction, MemberRule, NestedOverride,
    Occurrence, ProductDefinition, ProductDefinitionKind, Representation, RepresentationContent,
    RepresentationDetail, RepresentationMember, RepresentationRef, Storage,
};

rewrite_scalar!(ExternalDocument);
rewrite_record!(Occurrence, []; {id, prototype, transform, suppressed, visible, excluded_from_bom, representation, overrides, name, native_ref});
rewrite_record!(NestedOverride, []; {path, transform, suppressed, visible, representation});
rewrite_record!(GeneratedFrom, []; {definition, configuration});
rewrite_record!(Representation, []; {name, content});
rewrite_enum!(RepresentationContent, []; {
    Listed(field0),
    Members(field0),
    Document(field0),
});
rewrite_record!(ListedContent, []; {bodies, features, occurrences});
rewrite_enum!(RepresentationRef, []; {
    Full,
    Named(field0),
});
rewrite_record!(MemberRule, []; {unlisted, members});
rewrite_record!(RepresentationMember, []; {path, action});
rewrite_enum!(MemberAction, []; {
    Include,
    Exclude,
    Substitute(field0),
    ReplaceBy(field0),
    Detail(field0),
    Native(field0),
});
rewrite_enum!(RepresentationDetail, []; {Geometry, Graphics, LightGraphics, Symbol, BoundingBox, Envelope});
rewrite_record!(InstanceBodies, []; {occurrence, bodies});
rewrite_record!(ProductDefinition, []; {id, kind, source_name, label, description, part_number, title, bom_properties, generated_from, storage, bodies, occurrences, instance_bodies, representations, default_representation, units, general_tolerance, unstated, active, native_ref});
rewrite_enum!(ProductDefinitionKind, []; {Part, Assembly, Group, LinkGroup, Object});
rewrite_scalar!(GeneralTolerance);
rewrite_scalar!(LinearGeneral);
rewrite_scalar!(AngularGeneral);
rewrite_enum!(LinearGeneralClass, []; {Fine, Medium, Coarse, VeryCoarse});
rewrite_enum!(Storage, []; {
    Embedded,
    File {document, source},
    External(field0),
});

one_zero_record!(GeneralTolerance; {linear, angular});
one_zero_enum!(LinearGeneral; {Iso2768(value), ByDecimals(value), Uniform(value)});
one_zero_enum!(AngularGeneral; {ByDecimals(value), Uniform(value)});

one_zero_record!(ExternalDocument; {path, document_id, version, stamp, object});
