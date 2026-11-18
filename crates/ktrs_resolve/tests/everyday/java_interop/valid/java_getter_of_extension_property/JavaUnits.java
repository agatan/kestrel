public class JavaUnits implements Units {
    @Override
    public String getPx(int value) {
        return value + "px";
    }

    @Override
    public <T> String getLabel(T value) {
        return String.valueOf(value);
    }
}
