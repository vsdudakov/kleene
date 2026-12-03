package example.orderdesk.domain;
import java.util.List;
import java.util.Map;
public final class Pricing {
    private static final Map<String, Long> PRICES = Map.of("notebook", 700L, "pen", 150L);
    private Pricing() {}
    public static long totalCents(List<Line> lines) {
        if (lines == null || lines.isEmpty()) throw new IllegalArgumentException("Order needs items");
        long total = 0;
        for (Line line : lines) {
            if (line == null || line.sku() == null || line.quantity() < 1 || !PRICES.containsKey(line.sku())) throw new IllegalArgumentException("Invalid line");
            long amount = Math.multiplyExact(PRICES.get(line.sku()), line.quantity());
            total = Math.addExact(total, amount);
        }
        return total;
    }
}
