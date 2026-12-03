use crate::orders::Line;

pub fn total_cents(lines: &[Line]) -> Result<u64, String> {
    if lines.is_empty() {
        return Err("An order must contain items".into());
    }
    lines.iter().try_fold(0u64, |total, line| {
        if line.quantity == 0 {
            return Err("Quantity must be positive".into());
        }
        let price = match line.sku.as_str() {
            "notebook" => 700u64,
            "pen" => 150u64,
            _ => return Err("Unknown product".into()),
        };
        total.checked_add(price * u64::from(line.quantity)).ok_or_else(|| "Total overflow".into())
    })
}
