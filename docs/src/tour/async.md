# Waiting Without a Keyword

There is no `async` and no `await`. Whether a passage waits is a fact
the compiler can compute, so you never write it down.

`Fetched(Url)` performs a network request, and the only thing its header
says is what it touches, `Client`, and what may go wrong. A line that
uses an answer waits for it. A passage that starts to wait one day
changes none of its callers: there is **no function coloring**.

```canon
Run -> Nothing | Text ! Client & Output
  ! new Output = old Output then Fetched(Url("https://example.com"))
```
