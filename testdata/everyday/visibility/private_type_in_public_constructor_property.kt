// A public class takes a private class in its public constructor.
package services

private class Credentials(val user: String, val secret: String)

class ApiClient(val credentials: Credentials)
