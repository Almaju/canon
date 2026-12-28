# Tests Are Equations

A test is a line that starts with a value, `=`, and what it must equal.
Tests live in a file of their own beside the code, `shout_test.can` for
`shout.can`:

```text
Shout("") = "!"
Shout("hi") = "hi!"
```

`canon test` checks each one and reports it as written: `[ ok ]
Shout("hi") = "hi!"`. Both sides must be the same type; the checker says
so before anything runs. A comparison is a test too: `Length("hi") < 3`.

The program below asks the same questions by hand. Break one and run it
again.

```canon,run
Run -> Nothing ! Output
  ! new Output = old Output then Text(Shout("hi") = "hi!") then Text(21 * 2 = 42)

Shout = Text

Text -> Shout
  Shout = "{Text}!"
```

These equations speak of one value each. Put a type name in place of the
value and an equation speaks of all of them, which is the next step.

## Tests as Types

Some tests need more than two sides: something of the world, or a
failure message of their own. Those are names for a `TestResult`, called
after the behaviour they check:

```text
MarkMovesForward = TestResult

MonotonicClock -> MarkMovesForward
  ! MarkMovesForward = TestResult(Mark(MonotonicClock) > 0)
```

`canon test` finds them by shape. There are no attributes, no macros and
no runner config.
