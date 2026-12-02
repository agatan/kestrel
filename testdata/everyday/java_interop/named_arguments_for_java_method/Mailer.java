package legacy;

public class Mailer {
    public boolean send(String to, String subject) {
        return !to.isEmpty() && !subject.isEmpty();
    }
}
