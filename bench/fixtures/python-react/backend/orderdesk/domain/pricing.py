from .models import OrderLine, Product


def total_cents(products: dict[str, Product], lines: list[OrderLine]) -> int:
    if not lines:
        raise ValueError("An order must contain at least one item")
    total = 0
    for line in lines:
        if (
            isinstance(line.quantity, bool)
            or not isinstance(line.quantity, int)
            or line.quantity < 1
        ):
            raise ValueError("Quantity must be a positive integer")
        if line.sku not in products:
            raise ValueError("Unknown product")
        total += products[line.sku].price_cents * line.quantity
    return total
