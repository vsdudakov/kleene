use orderdesk_storage::Orders;
#[test]
fn stores_and_lists_newest_first() {
    let mut db = Orders::open(":memory:").unwrap();
    db.create("Alice", 700).unwrap();
    let latest = db.create("Bob", 450).unwrap();
    let orders = db.list().unwrap();
    assert_eq!(orders.len(), 2);
    assert_eq!(orders[0].id, latest.id);
    assert_eq!(orders[1].total_cents, 700);
}
