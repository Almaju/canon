Contains = Bool

Entries<K, V> = List<Entry<K, V>>

Entry<K, V> = Key<K> * Value<V>

Height = Int

Insert<K, V> = Key<K> * Value<V>

Key<K> = K

Keys<K> = List<Key<K>>

Left<K, V> = Map<K, V>

Length = Int

Map<K, V> = Empty + Node<K, V>

Node<K, V> = Height * Key<K> * Left<K, V> * Right<K, V> * Value<V>

Remove<K> = K

Right<K, V> = Map<K, V>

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

<K: Ord, V>(Map<K, V> * Key<K>) => Contains {
    F(Less ++ Greater) = False()
    F(Less ++ [Equal] ++ Greater) = True()
}

<K, V>(Map<K, V>) => Entries<K, V> {
    F(A ++ B) = F(A) ++ F(B)
    F([Key * Value]) = [Key * Value]
}

<K, V>(Map<K, V>) => Height {
    F(Empty) = 0
    F(Node) = F(Left) -> Maximum(F(Right)) -> Sum(1)
}

<K: Ord, V>(Insert<K, V> * Map<K, V>) => Map<K, V> {
    F(Less ++ Greater) = Less ++ [Insert] ++ Greater
    F(Less ++ [Equal] ++ Greater) = Less ++ [Insert] ++ Greater
}

<K: Ord, V>(Map<K, V> * Remove<K>) => Map<K, V> {
    F(Less ++ Greater) = Less ++ Greater
    F(Less ++ [Equal] ++ Greater) = Less ++ Greater
}

<K: Ord, V>(Map<K, V> * Key<K>) => Option<Value<V>> {
    F(Less ++ Greater) = None()
    F(Less ++ [Equal] ++ Greater) = Some(Equal.Value)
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
