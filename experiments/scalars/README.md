# Scalaires déclarés en Canon : prototype jetable

Branche d'expérience, jamais destinée à `main` : la graine `canonc.wasm`
n'y est pas rafraîchie, et la CI y échouerait.

- `std.can` : l'arithmétique, les comparaisons et la logique, chacune un
  constructeur dont le corps nomme une instruction (`Int^2 => Sum<Int> { "i64.add" }`).
  `canonc` (`canonc/src/instruction.can`) n'a plus de table par type.
- `unsigned.can` : un entier non signé et une racine carrée, sans toucher
  au compilateur.
- `int-as-bits.can` : `Bit^64` par moitiés et son addition, en Canon.
- `bdd.py` : la preuve que cette addition est `i64.add`, et le mur de la
  multiplication.
- `f64.mjs` : un flottant gardé en `i64` contre un `f64`.

`dump_src.rs` (à copier dans `examples/`) imprime la source que l'hôte donne à
`canonc` ; `merge.py` lui ajoute `std.can` ; `run.mjs` et `stage.mjs`
exécutent le module produit.
