// A getter cannot be less visible than its property.
package secrets

class Credentials {
    var password: String = ""
        private get
}
