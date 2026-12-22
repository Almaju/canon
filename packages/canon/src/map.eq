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
    Inorder = Left ++ [Key * Value] ++ Right
    MaxGap = 1
    Helpers = RotatedLeft * RotatedRight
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

<K: Ord, V>(Map<K, V> * Key<K>) => Option<Value<V>> {
    Observe Empty + Node = Map
    Observe Equal + Greater + Less = Key -> Ord(Node.Key)
    Empty _ = None()
    Node Equal = Node.Value -> Some
    Node Greater = Node.Right -> Value(Key)
    Node Less = Node.Left -> Value(Key)
}
