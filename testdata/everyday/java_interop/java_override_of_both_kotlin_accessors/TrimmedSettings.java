public class TrimmedSettings extends Settings {
    @Override
    public void setTitle(String value) {
        super.setTitle(value.trim());
    }

    @Override
    public String getTitle() {
        return super.getTitle().trim();
    }
}
