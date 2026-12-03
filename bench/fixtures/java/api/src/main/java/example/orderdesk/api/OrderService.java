package example.orderdesk.api;
import example.orderdesk.domain.*;
import example.orderdesk.storage.OrderRepository;
import java.io.IOException;
import java.util.List;
public final class OrderService {
    private final OrderRepository repository;
    public OrderService(OrderRepository repository) { this.repository = repository; }
    public Order create(NewOrder input) throws IOException {
        if (input == null || input.customer() == null || input.customer().isBlank()) throw new IllegalArgumentException("Customer required");
        return repository.create(input.customer().trim(), Pricing.totalCents(input.lines()));
    }
    public List<Order> list() { return repository.list(); }
}
