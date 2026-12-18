### Fixed

- Keep a `DisplayLists` table on the one B-rep face whose surface carries every table position, so a cache that a rebuild left outside the moved boundary of its face states that face instead of losing its ownership. The bounded-face relation now separates coincident faces only.
