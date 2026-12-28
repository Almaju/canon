# args-echo

Reading the argument vector. `Args(Environment)`, a list of texts, reads it
through `wasi:cli/environment`.

```canon
Run -> Nothing ! Environment & Output
  ! new Output = old Output then Length(Args(Environment)) then Json(Args(Environment))
```

Run it, forwarding arguments after the target:

```sh
canon run examples/args-echo one two three
# 3
# ["one","two","three"]
```

With no arguments the vector is empty (`0` and `[]`). `Run -> Nothing`
exits with 0; an exact exit code is `Exited(3)`, with `! Exit`.
