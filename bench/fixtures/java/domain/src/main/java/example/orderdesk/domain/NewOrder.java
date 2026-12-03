package example.orderdesk.domain;
public record NewOrder(String customer, java.util.List<Line> lines) {}
