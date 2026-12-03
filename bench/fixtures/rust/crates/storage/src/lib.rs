use orderdesk_domain::orders::Order;
use rusqlite::{params, Connection};
pub struct Orders {
    connection: Connection,
}
impl Orders {
    pub fn open(path: &str) -> rusqlite::Result<Self> {
        let connection = Connection::open(path)?;
        connection.execute_batch(include_str!("../migrations/001_orders.sql"))?;
        Ok(Self { connection })
    }
    pub fn create(&mut self, customer: &str, total_cents: u64) -> rusqlite::Result<Order> {
        self.connection
            .execute("INSERT INTO orders(customer,total_cents) VALUES (?1,?2)", params![customer, total_cents])?;
        Ok(Order { id: self.connection.last_insert_rowid() as u64, customer: customer.into(), total_cents })
    }
    pub fn list(&self) -> rusqlite::Result<Vec<Order>> {
        self.connection
            .prepare("SELECT id,customer,total_cents FROM orders ORDER BY id DESC")?
            .query_map([], |row| Ok(Order { id: row.get(0)?, customer: row.get(1)?, total_cents: row.get(2)? }))?
            .collect()
    }
}
