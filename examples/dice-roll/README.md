# dice-roll

Demonstrates `Random`, the host's cryptographically-secure random source
(`wasi:random/random#get-random-u64`).

```canon
Run -> Nothing ! Output & Random
  ! new Output = old Output then Remainder(Remainder(GetRandomU64(Random) & 6) + 6 & 6) + 1
```

`GetRandomU64(Random)` draws a fresh signed 64-bit value, positive or
negative, so a single `Remainder(… & 6)` would print a number in `-5..5`.
Adding `6` before taking the remainder again folds that into `0..5`, and the
last `+ 1` makes it a die roll, `1..6`.

Run it:

```sh
canon run examples/dice-roll
# 4
```

Each run prints a different value.
