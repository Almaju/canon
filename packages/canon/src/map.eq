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

<K, V>(Lowest<K, V> * Left<K, V> * Right<K, V>) => Merged<K, V> {
    F = @Balanced -> Merged
    @Balanced = Left -> Balanced(Lowest.Key * Lowest.Value * Right -> LowestRemoved -> Right)
}

<K, V>(Key<K> * Left<K, V> * Right<K, V> * Value<V>) => Rooted<K, V> {
    F = Left -> Height -> Maximum(Right -> Height) -> Sum(1) -> Height -> Node(Key * Left * Right
        * Value)
}

<K, V>(Key<K> * Left<K, V> * Right<K, V> * Value<V>) => Balanced<K, V> {
    Observe False + True = Left -> Height -> Gt(Right -> Height -> Sum(1))
    Observe False + True = Right -> Height -> Gt(Left -> Height -> Sum(1))
    False False = Key -> Rooted(Left * Right * Value)
    False True = Key -> RotatedLeft(Left * Right * Value)
    True _ = Key -> RotatedRight(Left * Right * Value)
}

<K: Ord, V>(Map<K, V> * Key<K>) => Contains {
    Observe None + Some<Value> = Map -> Value(Key)
    None = False()
    Some<Value> = True()
}

<K, V>(Map<K, V>) => Height {
    Observe Empty + Node = Map
    Empty = 0
    Node = Node.Height
}

<K, V>(Node<K, V>) => Lowest<K, V> {
    Observe Empty + Node = Node.Left
    Empty = Node.Key -> Lowest(Node.Value)
    Node = Node -> Lowest
}

<K, V>(Map<K, V>) => LowestRemoved<K, V> {
    Observe Empty + Node = Map
    Observe False + True = Node.Left -> Height -> Eq(0)
    Empty _ = Empty()
    Node False = Node.Key -> Balanced(Node.Left -> LowestRemoved -> Left * Node.Right * Node.Value)
    Node True = Node.Right
}

<K: Ord, V>(Insert<K, V> * Map<K, V>) => Map<K, V> {
    Observe Empty + Node = Map
    Observe Equal + Greater + Less = Insert.Key -> Ord(Node.Key)
    Empty _ = Empty() -> Left -> Rooted(Empty() -> Right * Insert.Key * Insert.Value)
    Node Equal = Insert.Key -> Rooted(Insert.Value * Node.Left * Node.Right)
    Node Greater = Node.Key -> Balanced(Node.Left * Node.Right -> Insert(Insert) -> Right * Node.Value)
    Node Less = Node.Key -> Balanced(Node.Left -> Insert(Insert) -> Left * Node.Right * Node.Value)
}

<K: Ord, V>(Map<K, V> * Remove<K>) => Map<K, V> {
    Observe Empty + Node = Map
    Observe Equal + Greater + Less = Remove -> Ord(Node.Key)
    Empty _ = Empty()
    Node Equal = Node.Left -> Merged(Node.Right)
    Node Greater = Node.Key -> Balanced(Node.Left * Node.Right -> Remove(Remove) -> Right * Node.Value)
    Node Less = Node.Key -> Balanced(Node.Left -> Remove(Remove) -> Left * Node.Right * Node.Value)
}

<K, V>(Left<K, V> * Right<K, V>) => Merged<K, V> {
    Observe Empty + Node = Right
    Empty = Left
    Node = Node -> Lowest -> Merged(Left * Right)
}

<K, V>(Key<K> * Left<K, V> * Right<K, V> * Value<V>) => RotatedLeft<K, V> {
    Observe Empty + Node = Right
    Observe False + True = Node.Left -> Height -> Gt(Node.Right -> Height)
    Empty _ = Key -> Rooted(Left * Right * Value)
    Node False = Key -> Rooted(Left * Node.Left -> Right * Value) -> Left -> Rooted(Node.Key
        * Node.Right * Node.Value)
    Node True = Key -> RotatedLeft(Left * Node.Key -> RotatedRight(Node.Left * Node.Right
        * Node.Value) -> Right * Value)
}

<K, V>(Key<K> * Left<K, V> * Right<K, V> * Value<V>) => RotatedRight<K, V> {
    Observe Empty + Node = Left
    Observe False + True = Node.Right -> Height -> Gt(Node.Left -> Height)
    Empty _ = Key -> Rooted(Left * Right * Value)
    Node False = Key -> Rooted(Node.Right -> Left * Right * Value) -> Right -> Rooted(Node.Key
        * Node.Left * Node.Value)
    Node True = Key -> RotatedRight(Node.Key -> RotatedLeft(Node.Left * Node.Right * Node.Value)
        -> Left * Right * Value)
}

<K: Ord, V>(Map<K, V> * Key<K>) => Option<Value<V>> {
    Observe Empty + Node = Map
    Observe Equal + Greater + Less = Key -> Ord(Node.Key)
    Empty _ = None()
    Node Equal = Node.Value -> Some
    Node Greater = Node.Right -> Value(Key)
    Node Less = Node.Left -> Value(Key)
}
