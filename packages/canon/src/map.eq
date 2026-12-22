Balanced<K, V> = Map<K, V>

Contains = Bool

Height = Int

Insert<K, V> = Key<K> * Value<V>

Key<K> = K

Keys<K> = List<Key<K>>

Left<K, V> = Map<K, V>

Length = Int

Lowest<K, V> = Key<K> * Value<V>

LowestRemoved<K, V> = Map<K, V>

Map<K, V> = Empty + Node<K, V>

Merged<K, V> = Map<K, V>

Node<K, V> = Height * Key<K> * Left<K, V> * Right<K, V> * Value<V>

Remove<K> = K

Right<K, V> = Map<K, V>

Rooted<K, V> = Map<K, V>

RotatedLeft<K, V> = Map<K, V>

RotatedRight<K, V> = Map<K, V>

Value<V> = V

Values<V> = List<Value<V>>

Map<K, V> {
    Empty = []
    Node = Left ++ [Key * Value] ++ Right
    Ascending = Key
    MaxGap = 1
}

<K, V>(Unit) => Map<K, V> {
    F = []
}

<K, V>(Key<K> * Left<K, V> * Right<K, V> * Value<V>) => Rooted<K, V> {
    F = Node(Key * Left * Right * Value)
}

<K, V>(Key<K> * Left<K, V> * Right<K, V> * Value<V>) => Balanced<K, V> {
    F = Left ++ [Key * Value] ++ Right
}

<K: Ord, V>(Map<K, V> * Key<K>) => Contains {
    F(Less ++ Greater) = False()
    F(Less ++ [Equal] ++ Greater) = True()
}

<K, V>(Map<K, V>) => Height {
    F(Empty) = 0
    F(Node) = F(Left) -> Maximum(F(Right)) -> Sum(1)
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
    F = Left ++ Right
}

<K: Ord, V>(Map<K, V> * Key<K>) => Option<Value<V>> {
    F(Less ++ Greater) = None()
    F(Less ++ [Equal] ++ Greater) = Some(Equal.Value)
}

<K, V>(Key<K> * Left<K, V> * Right<K, V> * Value<V>) => RotatedLeft<K, V> {
    F = Left ++ [Key * Value] ++ Right
}

<K, V>(Key<K> * Left<K, V> * Right<K, V> * Value<V>) => RotatedRight<K, V> {
    F = Left ++ [Key * Value] ++ Right
}

<K, V>(Map<K, V>) => Keys<K> {
    F(A ++ B) = F(A) ++ F(B)
    F([Key * Value]) = [Key]
}

<K, V>(Map<K, V>) => Length {
    F(A ++ B) = F(A) + F(B)
    F([Key * Value]) = 1
}

<K, V>(Map<K, V>) => Values<V> {
    F(A ++ B) = F(A) ++ F(B)
    F([Key * Value]) = [Value]
}
