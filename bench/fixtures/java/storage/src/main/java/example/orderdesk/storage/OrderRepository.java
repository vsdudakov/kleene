package example.orderdesk.storage;
import example.orderdesk.domain.Order;
import com.fasterxml.jackson.databind.ObjectMapper;
import java.nio.file.*;
import java.util.*;
import java.io.IOException;
public final class OrderRepository {
    private final Path path;
    private final ObjectMapper json = new ObjectMapper();
    private List<Order> orders;
    public OrderRepository(Path path) throws IOException {
        this.path = path.toAbsolutePath();
        this.orders = Files.exists(path) ? new ArrayList<>(Arrays.asList(json.readValue(path.toFile(), Order[].class))) : new ArrayList<>();
    }
    public synchronized List<Order> list() {
        var copy = new ArrayList<>(orders); Collections.reverse(copy); return List.copyOf(copy);
    }
    public synchronized Order create(String customer, long total) throws IOException {
        Order order = new Order(orders.size() + 1L, customer, total);
        var next = new ArrayList<>(orders); next.add(order);
        Files.createDirectories(path.getParent());
        Path temporary = path.resolveSibling(path.getFileName() + ".tmp");
        json.writeValue(temporary.toFile(), next);
        Files.move(temporary, path, StandardCopyOption.REPLACE_EXISTING);
        orders = next;
        return order;
    }
}
