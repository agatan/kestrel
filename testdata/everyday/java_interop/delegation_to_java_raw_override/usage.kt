// Mistake: a generic interface function is implemented by delegation to a Java object whose override is raw.
class CachedSource : Source by RawSource()
