# Hello, Canon

`Run` is the entry point: a command that starts. It answers `Nothing`:
there is nothing to hand back. `! Output` says what it touches, the screen.

The second line is a **law** about the screen, before and after. After,
it holds what it held before, then one more text. The `!` in front marks
a line that changes the world.

Nothing here says "print". The line says what is true once the program
has run, and the compiler does it.

There is no import line either: `Output` belongs to the standard
library, whose names are in scope everywhere.

Press **run**. The Canon compiler is a WebAssembly module inside this
tab, so your program is compiled to a component and executed here —
nothing is sent to a server. Then change the message and run it again.

```canon,run
Run -> Nothing ! Output
  ! new Output = old Output then "hello, world"
```
