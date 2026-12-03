import sqlite3
from pathlib import Path
from orderdesk.domain.models import OrderLine


class OrderRepository:
    def __init__(self, path: str):
        self.db = sqlite3.connect(path)
        self.db.row_factory = sqlite3.Row
        self.db.execute("PRAGMA foreign_keys = ON")
        self.db.executescript(Path(__file__).with_name("schema.sql").read_text())

    def create(self, customer: str, total: int, lines: list[OrderLine]) -> dict:
        with self.db:
            cursor = self.db.execute(
                "INSERT INTO orders(customer,total_cents) VALUES (?,?)",
                (customer, total),
            )
            order_id = cursor.lastrowid
            self.db.executemany(
                "INSERT INTO order_lines VALUES (?,?,?)",
                [(order_id, line.sku, line.quantity) for line in lines],
            )
        return {"id": order_id, "customer": customer, "total_cents": total}

    def list(self) -> list[dict]:
        return [
            dict(row)
            for row in self.db.execute("SELECT * FROM orders ORDER BY id DESC")
        ]

    def close(self):
        self.db.close()
