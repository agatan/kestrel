public interface Limits {
    int MAX = 10;
    String LABEL = "max:" + MAX;
    long WINDOW = (long) MAX << 2;
    String OWNER = Names.OWNER + "/" + LABEL;
}
