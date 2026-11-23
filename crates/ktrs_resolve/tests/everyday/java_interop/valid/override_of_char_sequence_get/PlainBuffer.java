public abstract class PlainBuffer implements CharSequence {
    public int length() {
        return 0;
    }

    public char charAt(int index) {
        return ' ';
    }
}
