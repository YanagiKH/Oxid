use alloc::bytes::ByteBuf;
use alloc::bytes::GrowStatus;
use alloc::bytes::new as new_bytes;
use alloc::bytes::len as bytes_len;
use alloc::bytes::capacity as bytes_capacity;
use alloc::bytes::try_reserve as reserve_bytes;
use alloc::bytes::try_extend;
use alloc::bytes::take;
use alloc::bytes::truncate as truncate_bytes;

pub struct Text {
    bytes: ByteBuf
}

pub struct Character {
    pub value: char,
    pub next_byte: i32
}

pub enum CharacterRead {
    Found(Character),
    End,
    InvalidOffset
}

pub enum Validation {
    Valid,
    Invalid(i32)
}

pub enum PrefixValidation {
    Complete,
    Incomplete(i32),
    Invalid(i32)
}

pub enum FromBytes {
    Ok(Text),
    Invalid(ByteBuf)
}

pub enum FromUtf8 {
    Ok(Text),
    InvalidInput(i32),
    CapacityOverflow,
    AllocationFailed,
    MemoryLimit
}

pub enum AppendStatus {
    Ok,
    InvalidInput(i32),
    CapacityOverflow,
    AllocationFailed,
    MemoryLimit
}

pub enum ScalarAppendStatus {
    Ok,
    InvalidScalar(i32),
    CapacityOverflow,
    AllocationFailed,
    MemoryLimit
}

fn continuation(value: i32) -> bool {
    return value >= 128 && value <= 191;
}

// Width 0 is invalid. Width -1 is a valid prefix of a multibyte scalar.
fn scalar_width(input: &[u8], offset: i32) -> i32 {
    let lead_byte = input[offset];
    let lead = lead_byte.to_i32();
    if lead <= 127 { return 1; }
    if lead < 194 || lead > 244 { return 0; }

    let remaining = input.len() - offset;
    if remaining < 2 { return -1; }
    let second_byte = input[offset + 1];
    let second = second_byte.to_i32();
    if !continuation(second) { return 0; }
    if lead <= 223 { return 2; }
    if lead == 224 && second < 160 { return 0; }
    if lead == 237 && second > 159 { return 0; }
    if lead == 240 && second < 144 { return 0; }
    if lead == 244 && second > 143 { return 0; }

    if remaining < 3 { return -1; }
    let third_byte = input[offset + 2];
    let third = third_byte.to_i32();
    if !continuation(third) { return 0; }
    if lead <= 239 { return 3; }

    if remaining < 4 { return -1; }
    let fourth_byte = input[offset + 3];
    let fourth = fourth_byte.to_i32();
    if !continuation(fourth) { return 0; }
    return 4;
}

pub fn validate_prefix(input: &[u8]) -> PrefixValidation {
    let mut offset = 0;
    let length = input.len();
    while offset < length {
        let lead = input[offset];
        if lead < 128u8 {
            offset = offset + 1;
            // A clear high bit in every byte proves the run is ASCII.
            // Check a mixed group one byte at a time from its first byte.
            while length - offset >= 8 {
                let left = input[offset] | input[offset + 1] | input[offset + 2] | input[offset + 3];
                let right = input[offset + 4] | input[offset + 5] | input[offset + 6] | input[offset + 7];
                if (left | right) >= 128u8 { break; }
                offset = offset + 8;
            }
            continue;
        }
        if length - offset < 4 {
            let width = scalar_width(&*input, offset);
            if width == 0 { return PrefixValidation::Invalid(offset); }
            if width < 0 { return PrefixValidation::Incomplete(offset); }
            offset = offset + width;
            continue;
        }
        if lead < 194u8 || lead > 244u8 { return PrefixValidation::Invalid(offset); }
        let second = input[offset + 1];
        if lead <= 223u8 {
            if (second & 192u8) != 128u8 { return PrefixValidation::Invalid(offset); }
            offset = offset + 2;
            continue;
        }
        let third = input[offset + 2];
        let difference = (second ^ 128u8) | (third ^ 128u8);
        if lead <= 239u8 {
            if (difference & 192u8) != 0u8 { return PrefixValidation::Invalid(offset); }
            if lead == 224u8 && second < 160u8 { return PrefixValidation::Invalid(offset); }
            if lead == 237u8 && second > 159u8 { return PrefixValidation::Invalid(offset); }
            offset = offset + 3;
        } else {
            let fourth = input[offset + 3];
            let invalid = difference | (fourth ^ 128u8);
            if (invalid & 192u8) != 0u8 { return PrefixValidation::Invalid(offset); }
            if lead == 240u8 && second < 144u8 { return PrefixValidation::Invalid(offset); }
            if lead == 244u8 && second > 143u8 { return PrefixValidation::Invalid(offset); }
            offset = offset + 4;
        }
    }
    return PrefixValidation::Complete;
}

pub fn validate(input: &[u8]) -> Validation {
    let checked = validate_prefix(&*input);
    match checked {
        PrefixValidation::Complete => { return Validation::Valid; },
        PrefixValidation::Incomplete(offset) => { return Validation::Invalid(offset); },
        PrefixValidation::Invalid(offset) => { return Validation::Invalid(offset); },
    }
}

pub fn new_text() -> Text {
    return Text { bytes: new_bytes() };
}

pub fn from_bytes(input: ByteBuf) -> FromBytes {
    let checked = validate(&input);
    match checked {
        Validation::Valid => {
            return FromBytes::Ok(Text { bytes: input });
        },
        Validation::Invalid(invalid_offset) => {
            return FromBytes::Invalid(input);
        },
    }
}

pub fn from_utf8(input: &[u8]) -> FromUtf8 {
    let checked = validate(&*input);
    match checked {
        Validation::Valid => {},
        Validation::Invalid(invalid_offset) => {
            return FromUtf8::InvalidInput(invalid_offset);
        },
    }
    let mut bytes = new_bytes();
    let grown = try_extend(&mut bytes, &*input);
    match grown {
        GrowStatus::Ok => { return FromUtf8::Ok(Text { bytes: bytes }); },
        GrowStatus::CapacityOverflow => { return FromUtf8::CapacityOverflow; },
        GrowStatus::AllocationFailed => { return FromUtf8::AllocationFailed; },
        GrowStatus::MemoryLimit => { return FromUtf8::MemoryLimit; },
    }
}

pub fn byte_len(text: &Text) -> i32 {
    return bytes_len(&*text.bytes);
}

pub fn byte_capacity(text: &Text) -> i32 {
    return bytes_capacity(&*text.bytes);
}

pub fn try_reserve_bytes(text: &mut Text, additional: i32) -> GrowStatus {
    if additional < 0 {
        return GrowStatus::CapacityOverflow;
    }
    return reserve_bytes(&mut *text.bytes, additional);
}

fn count_valid_scalars(input: &[u8]) -> i32 {
    let mut count = 0;
    let mut offset = 0;
    while offset < input.len() {
        let current_byte = input[offset];
        let current = current_byte.to_i32();
        if !continuation(current) {
            count = count + 1;
        }
        offset = offset + 1;
    }
    return count;
}

pub fn scalar_count(text: &Text) -> i32 {
    return count_valid_scalars(&*text.bytes);
}

pub fn append_utf8(text: &mut Text, input: &[u8]) -> AppendStatus {
    let checked = validate(&*input);
    match checked {
        Validation::Valid => {},
        Validation::Invalid(invalid_offset) => {
            return AppendStatus::InvalidInput(invalid_offset);
        },
    }
    let grown = try_extend(&mut *text.bytes, &*input);
    match grown {
        GrowStatus::Ok => { return AppendStatus::Ok; },
        GrowStatus::CapacityOverflow => { return AppendStatus::CapacityOverflow; },
        GrowStatus::AllocationFailed => { return AppendStatus::AllocationFailed; },
        GrowStatus::MemoryLimit => { return AppendStatus::MemoryLimit; },
    }
}

pub fn append_text(text: &mut Text, input: &Text) -> GrowStatus {
    return try_extend(&mut *text.bytes, &*input.bytes);
}

fn equal_initialized_bytes(actual: &[u8], input: &[u8]) -> bool {
    if actual.len() != input.len() {
        return false;
    }
    let mut offset = 0;
    while offset < input.len() {
        if actual[offset] != input[offset] {
            return false;
        }
        offset = offset + 1;
    }
    return true;
}

pub fn equals_utf8(text: &Text, input: &[u8]) -> bool {
    return equal_initialized_bytes(&*text.bytes, &*input);
}

pub fn append_scalar(text: &mut Text, scalar: i32) -> ScalarAppendStatus {
    if scalar < 0 || scalar > 1114111 {
        return ScalarAppendStatus::InvalidScalar(scalar);
    }
    if scalar >= 55296 && scalar <= 57343 {
        return ScalarAppendStatus::InvalidScalar(scalar);
    }
    let zero = 0;
    let mut encoded = [zero.to_u8_checked(), zero.to_u8_checked(), zero.to_u8_checked(), zero.to_u8_checked()];
    let mut width = 1;
    if scalar <= 127 {
        encoded[0] = scalar.to_u8_checked();
    }
    if scalar >= 128 && scalar <= 2047 {
        let lead_two = 192 + scalar / 64;
        let tail_two = 128 + scalar % 64;
        encoded[0] = lead_two.to_u8_checked();
        encoded[1] = tail_two.to_u8_checked();
        width = 2;
    }
    if scalar >= 2048 && scalar <= 65535 {
        let lead_three = 224 + scalar / 4096;
        let middle_three = 128 + (scalar / 64) % 64;
        let tail_three = 128 + scalar % 64;
        encoded[0] = lead_three.to_u8_checked();
        encoded[1] = middle_three.to_u8_checked();
        encoded[2] = tail_three.to_u8_checked();
        width = 3;
    }
    if scalar >= 65536 {
        let lead_four = 240 + scalar / 262144;
        let second_four = 128 + (scalar / 4096) % 64;
        let third_four = 128 + (scalar / 64) % 64;
        let tail_four = 128 + scalar % 64;
        encoded[0] = lead_four.to_u8_checked();
        encoded[1] = second_four.to_u8_checked();
        encoded[2] = third_four.to_u8_checked();
        encoded[3] = tail_four.to_u8_checked();
        width = 4;
    }
    let grown = try_extend(&mut *text.bytes, &encoded[0..width]);
    match grown {
        GrowStatus::Ok => { return ScalarAppendStatus::Ok; },
        GrowStatus::CapacityOverflow => { return ScalarAppendStatus::CapacityOverflow; },
        GrowStatus::AllocationFailed => { return ScalarAppendStatus::AllocationFailed; },
        GrowStatus::MemoryLimit => { return ScalarAppendStatus::MemoryLimit; },
    }
}

pub fn append_char(text: &mut Text, value: char) -> AppendStatus {
    let code = value.to_u32();
    let scalar = code.to_i32_checked();
    let status = append_scalar(&mut *text, scalar);
    match status {
        ScalarAppendStatus::Ok => { return AppendStatus::Ok; },
        ScalarAppendStatus::InvalidScalar(invalid) => { return AppendStatus::InvalidInput(invalid); },
        ScalarAppendStatus::CapacityOverflow => { return AppendStatus::CapacityOverflow; },
        ScalarAppendStatus::AllocationFailed => { return AppendStatus::AllocationFailed; },
        ScalarAppendStatus::MemoryLimit => { return AppendStatus::MemoryLimit; },
    }
}

fn read_character(input: &[u8], offset: i32) -> CharacterRead {
    if !valid_boundary(&*input, offset) {
        return CharacterRead::InvalidOffset;
    }
    if offset == input.len() {
        return CharacterRead::End;
    }
    let width = scalar_width(&*input, offset);
    if width <= 0 {
        return CharacterRead::InvalidOffset;
    }
    let lead_byte = input[offset];
    let lead = lead_byte.to_i32();
    let mut scalar = lead;
    if width == 2 {
        let second_byte = input[offset + 1];
        let second = second_byte.to_i32();
        scalar = (lead - 192) * 64 + second - 128;
    }
    if width == 3 {
        let second_byte = input[offset + 1];
        let second = second_byte.to_i32();
        let third_byte = input[offset + 2];
        let third = third_byte.to_i32();
        scalar = (lead - 224) * 4096 + (second - 128) * 64 + third - 128;
    }
    if width == 4 {
        let second_byte = input[offset + 1];
        let second = second_byte.to_i32();
        let third_byte = input[offset + 2];
        let third = third_byte.to_i32();
        let fourth_byte = input[offset + 3];
        let fourth = fourth_byte.to_i32();
        scalar = (lead - 240) * 262144 + (second - 128) * 4096 + (third - 128) * 64 + fourth - 128;
    }
    let value = scalar.to_char_checked();
    return CharacterRead::Found(Character { value: value, next_byte: offset + width });
}

pub fn char_at(text: &Text, byte_offset: i32) -> CharacterRead {
    return read_character(&*text.bytes, byte_offset);
}

fn valid_boundary(input: &[u8], length: i32) -> bool {
    let original_length = input.len();
    if length < 0 || length > original_length {
        return false;
    }
    if length == 0 || length == original_length {
        return true;
    }
    let next_byte = input[length];
    let next = next_byte.to_i32();
    return !continuation(next);
}

pub fn truncate(text: &mut Text, length: i32) -> bool {
    if !valid_boundary(&*text.bytes, length) {
        return false;
    }
    truncate_bytes(&mut *text.bytes, length);
    return true;
}

// Append initialized bytes without exposing or moving the private owner.
pub fn append_to_bytes(text: &Text, output: &mut ByteBuf) -> GrowStatus {
    return try_extend(&mut *output, &*text.bytes);
}

pub fn into_bytes(input: Text) -> ByteBuf {
    let mut document = input;
    return take(&mut document.bytes);
}
