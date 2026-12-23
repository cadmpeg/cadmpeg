### Fixed

- Emit the faces of a Parasolid SHELL that names an attribute list. The decoder read such a SHELL as no body shape, so a SOLIDWORKS part of imported bodies came out as loose points. A stream that holds FACE records and emits no face now reports `topology.faces-not-emitted` at error level, with the number of FACE records and the reason.
