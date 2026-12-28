# Texts With Holes

There is one kind of text. Each `{…}` in it holds an expression, and its
value is put there. A real brace is written `{{` or `}}`.

A page of HTML and a JSON message are written as they are, with the same
holes: `<li>{Title}</li>`, `{"title":Title}`. A hole in HTML escapes what
it receives, so a name can never inject a tag.

```canon,run
Name = Text

Run -> Nothing ! Output
  ! new Output
    = old Output then "two plus three is {2 + 3}" then "{Uppercased(Name)} says {{hello}}"
  Name = "ada"
```

Numbers use the signs everyone knows: `+`, `-` and `*`. They never put
types together, `&` and `|` do that.
