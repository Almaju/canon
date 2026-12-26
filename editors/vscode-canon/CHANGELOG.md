# Changelog

## 0.3.1

- Highlight a number with its unit: `10 $`, `0.5 kg`, `90 %`, `2 s`

## 0.3.0

- Highlight the new syntax: `A -> B | C ! Output`, laws with `when`, `new`
  and `old`, texts with holes, JSON and HTML. Files in the old syntax are no
  longer highlighted as code
- A line typed under a header is indented

## 0.2.0

- The `use` keyword was removed from Canon (imports are automatic:
  referencing `Foo` loads `foo.can`); the grammar no longer highlights
  it as a keyword
- Highlight the `bindings` and `package` file-level directives

## 0.1.0

- Initial release
- Syntax highlighting for `.can` files
- Language server integration (`canon lsp`): diagnostics, hover,
  go-to-definition, formatting
- Automatic download of prebuilt `canon` binaries from GitHub releases
