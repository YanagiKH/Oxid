pub fn load(bytes: &[u8], element: i32) -> f64 {
    let start = element * 8;
    let byte0 = bytes[start + 0];
    let byte1 = bytes[start + 1];
    let byte2 = bytes[start + 2];
    let byte3 = bytes[start + 3];
    let byte4 = bytes[start + 4];
    let byte5 = bytes[start + 5];
    let byte6 = bytes[start + 6];
    let byte7 = bytes[start + 7];
    let bits = byte0.to_u64_checked()
        | (byte1.to_u64_checked() << 8)
        | (byte2.to_u64_checked() << 16)
        | (byte3.to_u64_checked() << 24)
        | (byte4.to_u64_checked() << 32)
        | (byte5.to_u64_checked() << 40)
        | (byte6.to_u64_checked() << 48)
        | (byte7.to_u64_checked() << 56);
    return f64::from_bits(bits);
}

pub fn store(bytes: &mut [u8], element: i32, value: f64) -> () {
    let start = element * 8;
    let bits = value.to_bits();
    for offset in 0..8 {
        let byte = (bits >> (offset * 8)) & 255u64;
        bytes[start + offset] = byte.to_u8_checked();
    }
    return;
}

pub fn put32(bytes: &mut [u8], start: i32, number: u32) -> () {
    for offset in 0..4 { let part = (number >> (offset * 8)) & 255u32; bytes[start + offset] = part.to_u8_checked(); }
    return;
}

pub fn get32(bytes: &[u8], start: i32) -> u32 {
    let mut number = 0u32;
    for offset in 0..4 { let part = bytes[start + offset]; number = number | (part.to_u32_checked() << (offset * 8)); }
    return number;
}

pub fn put64(bytes: &mut [u8], start: i32, number: u64) -> () {
    for offset in 0..8 { let part = (number >> (offset * 8)) & 255u64; bytes[start + offset] = part.to_u8_checked(); }
    return;
}

pub fn get64(bytes: &[u8], start: i32) -> u64 {
    let mut number = 0u64;
    for offset in 0..8 { let part = bytes[start + offset]; number = number | (part.to_u64_checked() << (offset * 8)); }
    return number;
}

pub fn checksum(bytes: &[u8], length: i32) -> u32 {
    return checksum_update(&*bytes, length, 4294967295u32) ^ 4294967295u32;
}

pub fn checksum_update(bytes: &[u8], length: i32, initial: u32) -> u32 {
    let mut crc = initial;
    for index in 0..length {
        let part = bytes[index];
        crc = crc ^ part.to_u32_checked();
        for bit in 0..8 {
            if (crc & 1u32) == 1u32 { crc = (crc >> 1) ^ 3988292384u32; }
            else { crc = crc >> 1; }
        }
    }
    return crc;
}

pub fn encode_values(bytes: &mut [u8], start: i32, values: &[f64]) -> () {
    for index in 0..values.len() {
        let value = values[index];
        put64(&mut *bytes, start + index * 8, value.to_bits());
    }
    return;
}

pub fn decode_values(bytes: &[u8], start: i32, values: &mut [f64]) -> () {
    for index in 0..values.len() {
        let bits = get64(&*bytes, start + index * 8);
        values[index] = f64::from_bits(bits);
    }
    return;
}

pub fn write_magic(bytes: &mut [u8], magic: &[u8]) -> () {
    for index in 0..magic.len() { bytes[index] = magic[index]; }
    return;
}
