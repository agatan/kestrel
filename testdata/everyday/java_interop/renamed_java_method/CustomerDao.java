package legacy;

public class CustomerDao {
    public String findByEmail(String email) {
        return email.isEmpty() ? null : email;
    }
}
