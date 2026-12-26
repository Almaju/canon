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

A window opens: click a cell to play X, the computer
answers with O at once, **Play again** resets.

## What it demonstrates

- **A game is made of its messages.** The whole state is a `Board`, a list
  of nine `Mark`s (`Blank | Cross | Nought`); a click is the message
  `Play(5)`, one case of `Message = Play | Reset`, which the host delivers as
  JSON; `Board & Play -> Board` places the X with `ReplacedAt`, then the
  computer's O, and `Board -> Html` redraws. No mutation anywhere.
- **Packages in the browser.** `ui`, `lists` and `prng` are entries of `src/`
  written by `canon add`; the compiled bundle imports nothing.
- **Deterministic randomness.** The board, spelled out as `.`, `O` and
  `X`, seeds the draw of the k-th free cell — the same position gets the
  same reply, which also makes the game trivially testable.
- **Rules are types.** `Won`, `Over`, `Free` and `Filled` are what a board
  gives; `Free` is the list of open squares, and `Won` says the eight
  winning lines.
