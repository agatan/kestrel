// Valid look-alike: an inner class shares the outer type arguments, and a nested class spells them out.
interface Listener<X>

class Table<Row> {
    inner class Cell

    inner class Header : Listener<Cell>

    class Footer : Listener<Table<String>.Cell>
}
