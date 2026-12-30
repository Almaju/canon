Usage: canon add <package> [target]

  package      `<ns>/<name>` of a package bundled with this toolchain,
               or `<git-url>@<tag>` of a repository holding one,
               or `<git-url>//<folder>@<tag>` of a folder in one,
               pinned by the repository's tag `<folder>@<tag>`.
  target       A directory inside the project. Defaults to the
               current directory.

Writes `src/<name>@<version>` at the project root — the entry is the
whole declaration, and its name is the version pin: a copy of a
bundled package at the toolchain's version, or a pin (a file holding
the repository's URL) fetched at the tag on first use. An entry at
another version is replaced.