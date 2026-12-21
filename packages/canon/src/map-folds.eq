Keys<K> = List<Key<K>>

Left<K, V> = Map<K, V>

Length = Int

Map<K, V> = Empty + Node<K, V>

Node<K, V> = Height * Key<K> * Left<K, V> * Right<K, V> * Value<V>

Right<K, V> = Map<K, V>

Values<V> = List<Value<V>>

<K, V>(Map<K, V>) => Keys<K> {
    F(Node) = F(Left ++ [Node] ++ Right)
    F(A ++ B) = F(A) ++ F(B)
    F([Node]) = [Node.Key]
}

<K, V>(Map<K, V>) => Length {
    F(Node) = F(Left ++ [Node] ++ Right)
    F(A ++ B) = F(A) + F(B)
    F([Node]) = 1
}

<K, V>(Map<K, V>) => Values<V> {
    F(Node) = F(Left ++ [Node] ++ Right)
    F(A ++ B) = F(A) ++ F(B)
    F([Node]) = [Node.Value]
}
