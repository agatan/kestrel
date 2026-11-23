public class AuditedSettings extends Settings {
    @Override
    public void setTitle(String value) {
        super.setTitle(value.trim());
    }

    @Override
    public String getOwner() {
        return "audit";
    }
}
