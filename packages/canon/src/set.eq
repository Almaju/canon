Add<T> = T

Contains = Bool

Item<T> = T

Remove<T> = T

<T>(Unit) => Set<T> {
    F = Absent()
}

<T>(Set<T> * T) => Contains {
    Observe Absent + Entry = Set
    Observe False + True = Entry.Item -> Eq(T)
    Absent _ = False()
    Entry False = Entry.Remaining -> Contains(T)
    Entry True = True()
}

<T: Ord>(Add<T> * Set<T>) => Set<T> {
    Observe Absent + Entry = Set
    Observe Equal + Greater + Less = Add -> Ord(Entry.Item)
    Absent _ = Absent() -> Entry(Add)
    Entry Equal = Set
    Entry Greater = Entry.Item -> Entry(Entry.Remaining -> Add(Add))
    Entry Less = Set -> Entry(Add)
}

<T>(Remove<T> * Set<T>) => Set<T> {
    Observe Absent + Entry = Set
    Observe False + True = Entry.Item -> Eq(Remove)
    Absent _ = Absent()
    Entry False = Entry.Item -> Entry(Entry.Remaining -> Remove(Remove))
    Entry True = Entry.Remaining
}
