mod options;

fn main() -> i32 {
    let max = b"2147483647";
    let overflow = b"2147483648";
    let empty = b"";
    let invalid = b"-3";
    let zero = b"000";
    if crate::options::decimal(&max) != 2147483647i64 { return 1; }
    if crate::options::decimal(&overflow) != -1i64 { return 2; }
    if crate::options::decimal(&empty) != -1i64 { return 3; }
    if crate::options::decimal(&invalid) != -1i64 { return 4; }
    if crate::options::decimal(&zero) != 0i64 { return 5; }
    return 0;
}
