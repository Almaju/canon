# Tests Are Equations

A test is an equation: a value, `=`, and what it must equal. Write it
under the declarations it exercises, and `canon test` checks every one
in the file, reporting each as written: `[ ok ] 21 -> Product(2) = 42`.

```text
Shout = String

String => Shout {
    `{String}!`
}

Shout("hi") = "hi!"
21 -> Product(2) = 42
```

Both sides must be the same type; the checker says so before anything
runs. `canon doc` shows each equation on the page of every type it
names, so the examples a reader sees are the ones the suite checks.

## Tests as Types

The test framework is one union type and a CLI verb — no attributes, no
macros, no runner config. Declare a newtype of `TestResult` named for
the behaviour it asserts, give it a constructor from the capabilities
it uses (`Unit` for none, `MonotonicClock` to read the clock), and
`canon test` finds it by shape. The name is the test's identity *and*
its failure label: `[ ok ] DoublingWorks`.

`TestResult = Result<Unit, String>`, so piping a `Bool` into it is the
assertion. When a diagnostic genuinely helps, construct `Err("why")`
in a dispatch arm instead — and a `?` lets any error out as the
failure message.

Because `TestResult` is an ordinary union, the program below is the
dispatch `canon test` synthesizes — one arm pair per discovered test.
Break the assertion and run it again.

```canon,run
DoublingWorks = TestResult

Unit => DoublingWorks {
    21
        -> Product(2)
        -> Eq(42)
        -> TestResult
}

Stdout => Run {
    DoublingWorks() -> (
        * Err<String> => Unit { "[FAIL] DoublingWorks" -> Print(Stdout) }
        * Ok<Unit> => Unit { "[ ok ] DoublingWorks" -> Print(Stdout) }
    )
    Ok()
}
```
