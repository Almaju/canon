/// <reference types="tree-sitter-cli/dsl" />

// Tree-sitter grammar for Canon.
//
// This is a highlighting grammar, not a reimplementation of the compiler's
// parser: a file is a run of names, signs, words and literals, and only what
// changes the meaning of the signs inside it is a node of its own (texts and
// their holes, JSON, HTML, imports, groups). It accepts more than Canon does,
// and the checker is the backstop.

module.exports = grammar({
  name: "canon",

  extras: ($) => [/\s/],

  word: ($) => $.module_path,

  rules: {
    source_file: ($) => repeat($._element),

    _element: ($) =>
      choice(
        $.group,
        $.html_element,
        $.import_path,
        $.json_array,
        $.json_object,
        $.keyword,
        $.number,
        $.operator,
        $.text,
        $.type,
        $.unit,
      ),

    // Order    T    user.Id
    type: ($) => /([a-z][a-z0-9-]*\.)*[A-Z][A-Za-z0-9]*/,

    keyword: ($) =>
      choice("new", "old", "then", "when", "where", "with", "without"),

    operator: ($) =>
      choice(
        "->",
        "!",
        "=",
        "&",
        "|",
        "+",
        "-",
        "*",
        "<",
        "<=",
        ">",
        ">=",
        "!=",
      ),

    // Id & Name from user
    import_path: ($) => seq("from", $.module_path),

    module_path: ($) => /[a-z][a-z0-9-]*(\.[a-z0-9-]+)*/,

    // (A & B)
    group: ($) => seq("(", repeat($._element), ")"),

    number: ($) => /[0-9]+(\.[0-9]+)?(e-?[0-9]+)?/,

    // 10 $    0.5 kg    3 €
    unit: ($) => choice("$", "%", /[^\x00-\x7F]+/, $.module_path),

    // ─── Texts ───────────────────────────────────────────────────────────

    // "{Name} is {Age + 1}", {{ }} for braces.
    text: ($) =>
      seq(
        '"',
        repeat(choice($.escape, $.hole, $.text_content)),
        token.immediate('"'),
      ),

    text_content: ($) => token.immediate(prec(1, /([^"\\{}]|\{\{|\}\})+/)),

    escape: ($) => token.immediate(/\\./),

    hole: ($) => seq("{", repeat($._element), "}"),

    // ─── JSON ────────────────────────────────────────────────────────────

    json_object: ($) => seq("{", optional(sep1($.json_pair, ",")), "}"),

    json_pair: ($) => seq(field("key", $.text), ":", $._json_value),

    json_array: ($) => seq("[", optional(sep1($._json_value, ",")), "]"),

    _json_value: ($) => repeat1(choice($._element, $.json_constant)),

    json_constant: ($) => choice("true", "false", "null"),

    // ─── HTML ────────────────────────────────────────────────────────────

    // <div class="box">hello {Name}</div>: the closing tag is not held
    // against the opening one.
    html_element: ($) =>
      choice(
        seq(
          alias($._html_open, $.html_tag),
          repeat($.html_attribute),
          choice(
            "/>",
            seq(
              ">",
              repeat(choice($.hole, $.html_element, $.html_text)),
              $.html_tag,
              ">",
            ),
          ),
        ),
        // Void elements have no closing tag: <br> <img src="…">
        seq(
          alias($._html_void, $.html_tag),
          repeat($.html_attribute),
          choice(">", "/>"),
        ),
      ),

    _html_open: ($) => token(prec(1, /<[a-z][a-z0-9-]*/)),

    _html_void: ($) =>
      token(
        prec(
          2,
          /<(area|base|br|col|embed|hr|img|input|link|meta|source|track|wbr)/,
        ),
      ),

    html_tag: ($) => /<\/[a-z][a-z0-9-]*/,

    html_attribute: ($) =>
      seq(
        field("name", $.html_attribute_name),
        optional(seq("=", field("value", choice($.text, $.quoted)))),
      ),

    // '…', for a value that holds double quotes
    quoted: ($) => /'[^']*'/,

    html_attribute_name: ($) => /[a-z][a-z0-9-]*/,

    html_text: ($) => token(/([^<{}\s]|\{\{|\}\})([^<{}]|\{\{|\}\})*/),
  },
});

function sep1(rule, separator) {
  return seq(rule, repeat(seq(separator, rule)));
}
