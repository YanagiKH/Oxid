use crate::types::option::Option;
use crate::types::option::ok_or;
use crate::types::result::Result;

fn requested_port(valid: bool) -> Option<i32> {
    if valid { return Option::<i32>::Some(8080); }
    return Option::<i32>::None;
}

fn checked_port(valid: bool) -> Result<i32, i32> {
    let number = ok_or(requested_port(valid), 1)?;
    if number < 1 || number > 65535 { return Result::<i32, i32>::Err(2); }
    return Result::<i32, i32>::Ok(number);
}

fn main() -> i32 {
    match checked_port(true) {
        Result::Ok(number) => { return number; },
        Result::Err(code) => { return 0 - code; },
    }
}
