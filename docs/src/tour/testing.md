# Tests Are Equations

A test is an equation: a value, `=`, and what it must equal. Tests live
in a file of their own beside the code, `shout_test.can` for
`shout.can`:

```text
Shout("") = "!"
Shout("hi") = "hi!"
```

`canon test` checks each one and reports it as written: `[ ok ]
Shout("hi") = "hi!"`. Both sides must be the same type; the checker says
so before anything runs. `canon doc` shows each equation on the page of
every type it names, so the examples a reader sees are the ones the
suite checks.

What an equation asks is whether `eq` answers `True`. The program below
asks it by hand. Break one and run it again.

```canon,run
Shout = String

String => Shout {
    `{String}!`
}

Stdout => Run {
    Shout("hi")
        -> eq("hi!")
        -> print(Stdout)
    21
        -> product(2)
        -> eq(42)
        -> print(Stdout)
    Ok()
}
```

These equations speak of one value each. Put a type name in place of the
value and an equation speaks of all of them, which is the next step.

## Tests as Types

Some tests need more than two sides: a capability, a `?`, or a failure
message of their own. Those are newtypes of `TestResult`, named for the
behaviour they assert, with a constructor from the capabilities they use
(`Unit` for none):

```text
DoublingWorks = TestResult

Unit => DoublingWorks {
    21
        -> product(2)
        -> eq(42)
        -> TestResult
}
```

`canon test` finds them by shape. There are no attributes, no macros and
no runner config. `TestResult = Result<Unit, String>`, so piping a
`Bool` into it is the assertion, and a `?` lets any error out as the
failure message.
