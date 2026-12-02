public abstract class TextBuffer implements CharSequence {
    public int length() {
        return 0;
    }

    public char charAt(int index) {
        return ' ';
    }

    // A Java helper with the name Kotlin uses for `charAt`.
    public char get(int index) {
        return charAt(index);
    }
}
