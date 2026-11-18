package legacy.model;

public record Customer(Long id, String name) implements Identified<Long> {}
