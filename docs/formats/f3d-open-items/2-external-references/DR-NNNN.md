### DR-NNNN. Order of the occurrences in a hidden-occurrence path

**Question.** In which order does a hidden-occurrence record name the occurrences of a path with more than one local occurrence, and which stored field states that order?

**Known.** `f3d.md` §1.4 "A hidden-occurrence record has type GUID" gives the record. The decoder takes the occurrence of the path that is inside all the others as the hidden one. When the path names that occurrence last, no assumption is necessary. When it does not, the decoder reports `assembly.occurrence-visibility-order-assumed`.

**Need.** Fusion saves of a component inside a component inside the root, with the inner occurrence hidden in the browser: one save with the occurrence created in place, and one with it inserted from another place in the tree.

**Conflict.** None.
