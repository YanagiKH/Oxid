mod lib;

fn main() -> i32 {
    if crate::lib::quote(1, 1, 0) != 350 {
        return 1;
    }
    if crate::lib::quote(500, 2, 0) != 550 {
        return 2;
    }
    if crate::lib::quote(501, 1, 1) != 623 {
        return 3;
    }
    if crate::lib::quote(1000, 3, 0) != 885 {
        return 4;
    }
    if crate::lib::quote(30000, 3, 1) != 13073 {
        return 5;
    }
    if crate::lib::quote(0, 2, 0) != -1 {
        return 6;
    }
    if crate::lib::quote(30001, 1, 1) != -1 {
        return 7;
    }
    if crate::lib::quote(120, 4, 0) != -2 {
        return 8;
    }
    if crate::lib::quote(120, 1, 2) != -3 {
        return 9;
    }
    return 0;
}
