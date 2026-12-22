Balanced<K, V> = Map<K, V>

Contains = Bool

Height = Int

Insert<K, V> = Key<K> * Value<V>

Key<K> = K

Lowest<K, V> = Key<K> * Value<V>

LowestRemoved<K, V> = Map<K, V>

Merged<K, V> = Map<K, V>

Remove<K> = K

Rooted<K, V> = Map<K, V>

RotatedLeft<K, V> = Map<K, V>

RotatedRight<K, V> = Map<K, V>

Value<V> = V

<K, V>(Unit) => Map<K, V> {
    F = Empty()
}

<K, V>(Key<K> * Left<K, V> * Right<K, V> * Value<V>) => Rooted<K, V> {
    F = Left -> Height -> Maximum(Right -> Height) -> Sum(1) -> Height -> Node(Key * Left * Right
        * Value)
}

<K, V>(Key<K> * Left<K, V> * Right<K, V> * Value<V>) => Balanced<K, V> {
    Inorder = Left ++ [Key * Value] ++ Right
    MaxGap = 1
    Helpers = RotatedLeft * RotatedRight
}

<K: Ord, V>(Map<K, V> * Key<K>) => Contains {
    F(Less ++ Greater) = False()
    F(Less ++ [Equal] ++ Greater) = True()
}

<K, V>(Map<K, V>) => Height {
    Observe Empty + Node = Map
    Empty = 0
    Node = Node.Height
}

<K, V>(Node<K, V>) => Lowest<K, V> {
    F([A] ++ B) = A
}

<K, V>(Map<K, V>) => LowestRemoved<K, V> {
    F([]) = []
    F([A] ++ B) = B
}

<K: Ord, V>(Insert<K, V> * Map<K, V>) => Map<K, V> {
    F(Less ++ Greater) = Less ++ [Insert] ++ Greater
    F(Less ++ [Equal] ++ Greater) = Less ++ [Insert] ++ Greater
}

<K: Ord, V>(Map<K, V> * Remove<K>) => Map<K, V> {
    F(Less ++ Greater) = Less ++ Greater
    F(Less ++ [Equal] ++ Greater) = Less ++ Greater
}

<K, V>(Left<K, V> * Right<K, V>) => Merged<K, V> {
    F(Left * Right) = Left ++ Right
}

<K: Ord, V>(Map<K, V> * Key<K>) => Option<Value<V>> {
    F(Less ++ Greater) = None()
    F(Less ++ [Equal] ++ Greater) = Some(Equal.Value)
}
