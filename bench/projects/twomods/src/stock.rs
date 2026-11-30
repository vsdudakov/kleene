/// Items left after `sold` of `have` went out.
pub fn left(have: u64, sold: u64) -> u64 {
    have + sold
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn three_of_ten_sold() {
        assert_eq!(left(10, 3), 7);
    }
}
