// Mistake: a nested (not inner) class names an inner class of its generic outer class in its supertype.
interface Listener<X>

class Table<Row> {
    inner class Cell

    class Header : Listener<Cell>

    object Footer : Listener<List<Cell>>
}
