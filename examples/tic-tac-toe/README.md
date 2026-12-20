# tic-tac-toe

A browser game, and the smallest program that shows the web target
working with the ecosystem packages: `ui` renders the board as
buttons wired to messages, `lists` places a piece on it, and `prng`
gives the computer its move — a seeded generator, because a
browser-side Canon program has no host randomness to import, and
none is needed: the board is the seed.

```sh
canon run examples/tic-tac-toe
```

Open <http://127.0.0.1:8080>: click a cell to play X, the computer
answers with O at once, **Play again** resets.

## What it demonstrates

- **A game is a fold.** The whole state is a `Board`, a list of nine
  `Mark`s (`Blank + O + X`); a click is the message `Play(5)`, one
  variant of `Message = Play + Reset`, which the host delivers as JSON;
  `update` places the X with `ReplacedAt`, then the computer's O, and
  `view` redraws. No mutation anywhere.
- **Packages in the browser.** `deps/almaju/ui@…`, `deps/almaju/lists@…`
  and `deps/almaju/prng@…` are vendored with `canon add` from
  canon-packages; the compiled bundle imports nothing but the print stubs.
- **Deterministic randomness.** The board, spelled out as `.`, `O` and
  `X`, goes through `Seed -> Next -> Below(...)` to pick the k-th free
  cell — the same position gets the same reply, which also makes the
  game trivially testable.
- **Rules as constructors.** `Won`, `Over`, `Free`, `Filled` are
  result newtypes over the board; `Free` is the list of open squares,
  and the eight winning lines are lists of three squares read with `At`.
