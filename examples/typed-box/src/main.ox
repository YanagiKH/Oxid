use crate::boxed::try_box;
use crate::boxed::BoxResult;
use crate::boxed::replace;
use crate::boxed::into_inner;

fn main() -> i32 {
    let result = try_box(7);
    match result {
        BoxResult::Ready(value) => {
            let mut score = value;
            let previous = replace(&mut score, 42);
            if previous != 7 { return -1; }
            return into_inner(score);
        },
        BoxResult::Failed(failure) => { return failure.value; },
    }
}
