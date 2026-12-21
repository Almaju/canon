<T: Ord>(List<T>) => Sort<T> {
    Sort -> Ascending = True()
    (Pivot<T>) => (Sort -> Ties(Pivot) = List -> Ties(Pivot))
}
