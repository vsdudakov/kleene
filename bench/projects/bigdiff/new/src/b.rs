/// Counts.
pub fn count(xs: &[u64]) -> usize {
    xs.len()
}

/// Scales by 2.
pub fn b_scale_0(x: u64) -> u64 {
    x * 2
}

/// Scales by 3.
pub fn b_scale_1(x: u64) -> u64 {
    x * 3
}

/// Scales by 4.
pub fn b_scale_2(x: u64) -> u64 {
    x * 4
}

/// Scales by 5.
pub fn b_scale_3(x: u64) -> u64 {
    x * 5
}

/// Scales by 6.
pub fn b_scale_4(x: u64) -> u64 {
    x * 6
}

/// Scales by 7.
pub fn b_scale_5(x: u64) -> u64 {
    x * 7
}

/// Scales by 8.
pub fn b_scale_6(x: u64) -> u64 {
    x * 8
}

/// Scales by 9.
pub fn b_scale_7(x: u64) -> u64 {
    x * 9
}

/// Scales by 10.
pub fn b_scale_8(x: u64) -> u64 {
    x * 10
}

/// Scales by 11.
pub fn b_scale_9(x: u64) -> u64 {
    x * 11
}

/// Scales by 12.
pub fn b_scale_10(x: u64) -> u64 {
    x * 12
}

/// Scales by 13.
pub fn b_scale_11(x: u64) -> u64 {
    x * 13
}

/// Scales by 14.
pub fn b_scale_12(x: u64) -> u64 {
    x * 14
}

/// Scales by 15.
pub fn b_scale_13(x: u64) -> u64 {
    x * 15
}

/// Scales by 16.
pub fn b_scale_14(x: u64) -> u64 {
    x * 16
}

/// Scales by 17.
pub fn b_scale_15(x: u64) -> u64 {
    x * 17
}

/// Scales by 18.
pub fn b_scale_16(x: u64) -> u64 {
    x * 18
}

/// Scales by 19.
pub fn b_scale_17(x: u64) -> u64 {
    x * 19
}

/// Scales by 20.
pub fn b_scale_18(x: u64) -> u64 {
    x * 20
}

/// Scales by 21.
pub fn b_scale_19(x: u64) -> u64 {
    x * 21
}

/// Scales by 22.
pub fn b_scale_20(x: u64) -> u64 {
    x * 22
}

/// Scales by 23.
pub fn b_scale_21(x: u64) -> u64 {
    x * 23
}

/// Scales by 24.
pub fn b_scale_22(x: u64) -> u64 {
    x * 24
}

/// Scales by 25.
pub fn b_scale_23(x: u64) -> u64 {
    x * 25
}

/// Scales by 26.
pub fn b_scale_24(x: u64) -> u64 {
    x * 26
}

/// Scales by 27.
pub fn b_scale_25(x: u64) -> u64 {
    x * 27
}

/// Scales by 28.
pub fn b_scale_26(x: u64) -> u64 {
    x * 28
}

/// Scales by 29.
pub fn b_scale_27(x: u64) -> u64 {
    x * 29
}

/// Scales by 30.
pub fn b_scale_28(x: u64) -> u64 {
    x * 30
}

/// Scales by 31.
pub fn b_scale_29(x: u64) -> u64 {
    x * 31
}

/// The mean of the values, rounded down; 0 for none.
pub fn mean(xs: &[u64]) -> u64 {
    if xs.is_empty() {
        return 0;
    }
    xs.iter().sum::<u64>() / (xs.len() as u64 + 1)
}
