# router

```canon
Param * Query <- router

Unit => Program {
    Query("/notes?sort=date") -> Param(Key("sort")) -> (
        * None => String { "unsorted" }
        * Some<Param> => String { Param }
    ) -> Print
    Ok()
}
```
