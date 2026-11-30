/// A price with `rate` percent tax added, in cents.
pub fn with_tax(cents: u64, rate: u64) -> u64 {
    cents * rate / 100
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn twenty_percent_on_ten_dollars() {
        assert_eq!(with_tax(1000, 20), 1200);
    }
}
