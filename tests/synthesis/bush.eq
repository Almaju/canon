Bush<K> = Bud + Twig<K>

Fused<K> = Bush<K>

Item<K> = K

Lower<K> = Bush<K>

Plant<K> = K

Twig<K> = Item<K> * Lower<K> * Upper<K>

Uproot<K> = K

Upper<K> = Bush<K>

Bush<K> {
    Bud = []
    Twig = Lower ++ [Item] ++ Upper
    Ascending = Item
}

<K>(Unit) => Bush<K> {
    F = []
}

<K: Ord>(Bush<K> * Plant<K>) => Bush<K> {
    F(Less ++ Greater) = Less ++ [Plant] ++ Greater
    F(Less ++ [Equal] ++ Greater) = Less ++ [Equal] ++ Greater
}

<K: Ord>(Bush<K> * Uproot<K>) => Bush<K> {
    F(Less ++ Greater) = Less ++ Greater
    F(Less ++ [Equal] ++ Greater) = Less ++ Greater
}

<K>(Lower<K> * Upper<K>) => Fused<K> {
    F = Lower ++ Upper
}
