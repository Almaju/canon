Entry<T> = Item<T> * Remaining<T>

Items<T> = List<Item<T>>

Length = Int

Remaining<T> = Set<T>

Set<T> = Absent + Entry<T>

<T>(Set<T>) => Items<T> {
    F(Entry) = F([Entry] ++ Remaining)
    F(A ++ B) = F(A) ++ F(B)
    F([Entry]) = [Entry.Item]
}

<T>(Set<T>) => Length {
    F(Entry) = F([Entry] ++ Remaining)
    F(A ++ B) = F(A) + F(B)
    F([Entry]) = 1
}
