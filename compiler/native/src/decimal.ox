// Convert the magnitude of a decimal literal directly to IEEE 754 bits.
// Each limb holds 20 bits. A product by at most 1024 plus its carry fits i32.
use alloc::vec::Vec;
use alloc::vec::new;
use alloc::vec::try_push;
use alloc::vec::truncate;
use alloc::vec::len;
use crate::model::code;
use crate::model::grown;

fn multiply(words: &mut Vec<i32>, factor: i32, extra: i32) -> bool {
    let mut carry = extra;
    for i in 0..len(&*words) {
        let value = words[i] * factor + carry;
        words[i] = value % 1048576;
        carry = value / 1048576;
    }
    return carry == 0 || grown(try_push(&mut *words, carry));
}

fn scale(words: &mut Vec<i32>, count: i32, decimal: bool) -> bool {
    let mut remaining = count;
    let mut base = 2;
    let mut stride = 10;
    let mut multiple = 1024;
    if decimal { base = 10; stride = 3; multiple = 1000; }
    while remaining >= stride {
        if !multiply(&mut *words, multiple, 0) { return false; }
        remaining = remaining - stride;
    }
    let mut factor = 1;
    for index in 0..remaining { factor = factor * base; }
    return factor == 1 || multiply(&mut *words, factor, 0);
}

fn width(words: &Vec<i32>) -> i32 {
    let last = len(&*words) - 1;
    let mut top = words[last];
    let mut size = last * 20;
    while top > 0 { size = size + 1; top = top / 2; }
    return size;
}

fn compare(a: &Vec<i32>, b: &Vec<i32>) -> i32 {
    let mut i = len(&*a);
    let difference = i - len(&*b);
    if difference != 0 { return difference; }
    while i > 0 {
        i = i - 1;
        if a[i] != b[i] { return a[i] - b[i]; }
    }
    return 0;
}

fn subtract(a: &mut Vec<i32>, b: &Vec<i32>) -> () {
    let mut borrow = 0;
    let mut used = 0;
    for i in 0..len(&*a) {
        let mut word = a[i] - borrow;
        if i < len(&*b) { word = word - b[i]; }
        borrow = 0;
        if word < 0 { borrow = 1; word = word + 1048576; }
        a[i] = word;
        if word != 0 { used = i + 1; }
    }
    truncate(&mut *a, used);
    return;
}

// The ratio is normalized to [1,2). After the last significant bit, twice
// the remainder determines which neighbor to select, including subnormals.
fn rounded(numerator: &mut Vec<i32>, denominator: &mut Vec<i32>, single: bool, sticky: bool) -> i64 {
    let mut exponent = width(&*numerator) - width(&*denominator);
    if exponent < 0 {
        if !scale(&mut *numerator, 0 - exponent, false) { return -2i64; }
    } else {
        if !scale(&mut *denominator, exponent, false) { return -2i64; }
    }
    if compare(&*numerator, &*denominator) < 0 {
        if !multiply(&mut *numerator, 2, 0) { return -2i64; }
        exponent = exponent - 1;
    }
    let mut precision = 53;
    let mut bias = 1023;
    let mut unit = 4503599627370496i64;
    if single { precision = 24; bias = 127; unit = 8388608i64; }
    if exponent > bias { return -1i64; }
    let minimum = 1 - bias;
    let mut count = precision;
    if exponent < minimum { count = precision + exponent - minimum; }
    if count < 0 { return 0i64; }
    let mut mantissa = 0i64;
    for bit in 0..count {
        mantissa = mantissa * 2i64;
        if compare(&*numerator, &*denominator) >= 0 {
            subtract(&mut *numerator, &*denominator);
            mantissa = mantissa + 1i64;
        }
        if !multiply(&mut *numerator, 2, 0) { return -2i64; }
    }
    let tie = compare(&*numerator, &*denominator);
    if tie > 0 || (tie == 0 && (sticky || mantissa % 2i64 != 0i64)) {
        mantissa = mantissa + 1i64;
    }
    if exponent < minimum { return mantissa; }
    if exponent == bias && mantissa == 2i64 * unit { return -1i64; }
    let field = exponent + bias - 1;
    return field.to_i64() * unit + mantissa;
}

// The caller supplies a checked digit sequence, without its sign or suffix.
// -1 denotes overflow, -2 an allocation failure.
pub fn bits(source: &[u8], start: i32, end: i32, single: bool) -> i64 {
    let mut numerator = new::<i32>();
    let mut offset = start;
    let mut fraction = false;
    let mut power = 0;
    let mut digits = 0;
    let mut sticky = false;
    while offset < end {
        let b = code(&*source, offset);
        offset = offset + 1;
        if b == 46 { fraction = true; continue; }
        if b == 69 || b == 101 { break; }
        if fraction { power = power - 1; }
        if b == 48 && digits == 0 { continue; }
        // Every binary64 rounding boundary has a finite decimal expansion
        // with at most 1075 fractional digits and at most 309 integer digits.
        // Keeping 1400 significant digits can only discard a tie breaker.
        if digits < 1400 {
            if !multiply(&mut numerator, 10, b - 48) { return -2i64; }
            digits = digits + 1;
        } else {
            if b != 48 { sticky = true; }
            power = power + 1;
        }
    }
    if digits == 0 { return 0i64; }
    if offset < end {
        let sign = code(&*source, offset);
        if sign == 43 || sign == 45 { offset = offset + 1; }
        let mut magnitude = 0;
        // An exponent this large dominates even a full 512 KiB mantissa.
        while offset < end && magnitude < 1000000 {
            magnitude = magnitude * 10 + (code(&*source, offset) - 48);
            offset = offset + 1;
        }
        if sign == 45 { power = power - magnitude; }
        else { power = power + magnitude; }
    }
    let order = digits + power - 1;
    if order > 308 || (single && order > 38) { return -1i64; }
    if order < -324 || (single && order < -46) { return 0i64; }
    let mut denominator = new::<i32>();
    if !grown(try_push(&mut denominator, 1)) { return -2i64; }
    if power < 0 {
        if !scale(&mut denominator, 0 - power, true) { return -2i64; }
    } else {
        if !scale(&mut numerator, power, true) { return -2i64; }
    }
    return rounded(&mut numerator, &mut denominator, single, sticky);
}
