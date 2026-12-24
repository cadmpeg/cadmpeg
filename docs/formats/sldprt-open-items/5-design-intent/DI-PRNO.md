### DI-PRNO. Method of a surface extension

**Question.** Where does a surface extension store whether it continues the same surface or runs on linearly?

**Known.** `sldprt.md` §2.3 "A surface extension (" states the edges and the end. The words of the `moExtendRefSurfaceData_c` hold the count of the displayed distances and the end type, and no word that differs otherwise. The object of some extensions holds `moExtensionSurfIdRep_c` hops, the identities of faces that the feature adds beside its edges. A surface that continues needs no such face, and one that runs on linearly does. The decoder states the method on that ground and charges `design.extension-method-assumed`.

**Need.** Two saves of one part whose surface extension differs in its extension type alone.
