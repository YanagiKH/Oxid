pub fn quote(grams: i32, zone: i32, express: i32) -> i32 {
    if grams < 1 || grams > 30000 {
        return -1;
    }
    if zone < 1 || zone > 3 {
        return -2;
    }
    if express != 0 && express != 1 {
        return -3;
    }

    let extra = (grams - 1) / 500;
    let distance = zone - 1;
    let standard = 350 + distance * 200 + extra * (65 + distance * 35);
    if express == 1 {
        return (standard * 3 + 1) / 2;
    }
    return standard;
}
