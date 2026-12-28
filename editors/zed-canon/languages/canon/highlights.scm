; ─── Signs ────────────────────────────────────────────────────────────────────
(operator) @operator

; What touches the world stands out in the margin and in the header.
((operator) @keyword
  (#eq? @keyword "!"))

[
  "("
  ")"
  "["
  "]"
  "{"
  "}"
] @punctuation.bracket

[
  ","
  ":"
] @punctuation.delimiter

; ─── Words ────────────────────────────────────────────────────────────────────
(keyword) @keyword
(import_path "from" @keyword)
(module_path) @string.special

; ─── Names ────────────────────────────────────────────────────────────────────
; Every name is a type. One letter is any type, and the library's own stand
; apart.
(type) @type

((type) @type.parameter
  (#match? @type.parameter "^[A-Z]$"))

((type) @type.builtin
  (#any-of? @type.builtin
    "Bool" "Byte" "Client" "Clock" "Disk" "Environment" "Errors" "Exit"
    "Float" "Future" "Handle" "Html" "Input" "Int" "Json" "List" "Map"
    "MonotonicClock" "Network" "Nothing" "Output" "Random" "Request"
    "Response" "Run" "Set" "Stream" "Text"))

((type) @constant.builtin
  (#any-of? @constant.builtin "False" "True"))

; ─── Literals ─────────────────────────────────────────────────────────────────
(number) @number
(unit) @number
(text) @string
(quoted) @string
(escape) @string.escape

; The holes of a text are code.
(hole
  "{" @punctuation.special
  "}" @punctuation.special)

(json_pair key: (text) @property)
(json_constant) @constant.builtin

(html_tag) @tag
(html_attribute_name) @attribute
