package demo.dto;

public record CreateOrderRequest(@NotNull UUID customerId, @NotNull Integer quantity, Instant plannedAt, String note) {}