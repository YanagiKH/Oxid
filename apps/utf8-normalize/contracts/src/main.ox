use alloc::bytes::ByteBuf;
use alloc::bytes::GrowStatus;
use alloc::bytes::new;
use alloc::bytes::len;
use alloc::bytes::capacity;
use alloc::bytes::try_push;
use alloc::bytes::try_extend;
use alloc::bytes::try_reserve;
use crate::text::Text;
use crate::text::Validation;
use crate::text::PrefixValidation;
use crate::text::validate_prefix;
use crate::text::FromBytes;
use crate::text::AppendStatus;
use crate::text::validate;
use crate::text::new_text;
use crate::text::from_bytes;
use crate::text::byte_len;
use crate::text::scalar_count;
use crate::text::append_utf8;
use crate::text::truncate;

use crate::text::ScalarAppendStatus;
use crate::text::append_scalar;
use crate::text::equals_utf8;
use crate::text::append_to_bytes;
use crate::text::into_bytes;
use crate::text::append_char;
use crate::text::char_at;
use crate::text::CharacterRead;
use crate::text::FromUtf8;
use crate::text::from_utf8;
use crate::text::append_text;
use crate::text::byte_capacity;
use crate::text::try_reserve_bytes;

fn character_append_succeeded(status: AppendStatus) -> bool {
    match status {
        AppendStatus::Ok => { return true; },
        AppendStatus::InvalidInput(offset) => { return false; },
        AppendStatus::CapacityOverflow => { return false; },
        AppendStatus::AllocationFailed => { return false; },
        AppendStatus::MemoryLimit => { return false; },
    }
}

fn character_is(text: &Text, offset: i32, expected: char, next_byte: i32) -> bool {
    let read = char_at(&*text, offset);
    match read {
        CharacterRead::Found(character) => {
            return character.value == expected && character.next_byte == next_byte;
        },
        CharacterRead::End => { return false; },
        CharacterRead::InvalidOffset => { return false; },
    }
}

fn no_character(text: &Text, offset: i32, at_end: bool) -> bool {
    let read = char_at(&*text, offset);
    match read {
        CharacterRead::Found(character) => { return false; },
        CharacterRead::End => { return at_end; },
        CharacterRead::InvalidOffset => { return !at_end; },
    }
}

fn check_character_access() -> i32 {
    let mut text = new_text();
    if !no_character(&text, 0, true) || !no_character(&text, -1, false) || !no_character(&text, 1, false) { return -92; }
    let characters = ['\0', '\u{7f}', '\u{80}', '\u{7ff}', '\u{800}', '\u{d7ff}', '\u{e000}', '\u{ffff}', '\u{10000}', '\u{10ffff}', 'e', '\u{301}'];
    let widths = [1, 1, 2, 2, 3, 3, 3, 3, 4, 4, 1, 2];
    let mut index = 0;
    while index < characters.len() {
        let value = characters[index];
        if !character_append_succeeded(append_char(&mut text, value)) { return -93; }
        index = index + 1;
    }
    if byte_len(&text) != 29 || scalar_count(&text) != 12 { return -94; }
    let mut offset = 0;
    index = 0;
    while index < characters.len() {
        let expected = characters[index];
        let width = widths[index];
        if !character_is(&text, offset, expected, offset + width) { return -95; }
        if !character_is(&text, offset, expected, offset + width) { return -96; }
        let mut interior = 1;
        while interior < width {
            if !no_character(&text, offset + interior, false) { return -97; }
            interior = interior + 1;
        }
        offset = offset + width;
        index = index + 1;
    }
    if !no_character(&text, offset, true) || !no_character(&text, offset + 1, false) { return -98; }
    if !character_append_succeeded(append_char(&mut text, 'Z')) || !character_is(&text, offset, 'Z', offset + 1) { return -99; }
    if !truncate(&mut text, offset) || !no_character(&text, offset, true) { return -100; }
    let mut bytes_text = new_text();
    let bytes = b"\0A¢€😀";
    if !character_append_succeeded(append_utf8(&mut bytes_text, &bytes)) { return -101; }
    if !character_is(&bytes_text, 0, '\0', 1) || !character_is(&bytes_text, 1, 'A', 2) || !character_is(&bytes_text, 2, '¢', 4) || !character_is(&bytes_text, 4, '€', 7) || !character_is(&bytes_text, 7, '😀', 11) || !no_character(&bytes_text, 11, true) { return -102; }
    return 0;
}

fn byte(value: i32) -> u8 {
    return value.to_u8_checked();
}

fn is_valid(input: &[u8]) -> bool {
    let checked = validate(&*input);
    match checked {
        Validation::Valid => { return true; },
        Validation::Invalid(offset) => { return false; },
    }
}

fn invalid_at(input: &[u8], expected_offset: i32) -> bool {
    let checked = validate(&*input);
    match checked {
        Validation::Valid => { return false; },
        Validation::Invalid(actual_offset) => { return actual_offset == expected_offset; },
    }
}

fn equal_bytes(actual: &[u8], expected: &[u8]) -> bool {
    if actual.len() != expected.len() {
        return false;
    }
    let mut index = 0;
    while index < actual.len() {
        if actual[index] != expected[index] {
            return false;
        }
        index = index + 1;
    }
    return true;
}

fn grew(status: GrowStatus) -> bool {
    match status {
        GrowStatus::Ok => { return true; },
        GrowStatus::CapacityOverflow => { return false; },
        GrowStatus::AllocationFailed => { return false; },
        GrowStatus::MemoryLimit => { return false; },
    }
}

fn check_empty() -> i32 {
    let empty_input: [u8; 0] = [];
    let empty_text = new_text();
    if !is_valid(&empty_input) || byte_len(&empty_text) != 0 || scalar_count(&empty_text) != 0 {
        return -1;
    }
    return 0;
}

fn check_valid_edges() -> i32 {
    let edges = [byte(0), byte(127), byte(194), byte(128), byte(223), byte(191), byte(224), byte(160), byte(128), byte(237), byte(159), byte(191), byte(239), byte(191), byte(191), byte(240), byte(144), byte(128), byte(128), byte(244), byte(143), byte(191), byte(191)];
    if !is_valid(&edges) {
        return -2;
    }
    return 0;
}

fn check_invalid_leads() -> i32 {
    let isolated = [byte(128)];
    let overlong_two = [byte(192), byte(128)];
    let overlong_three = [byte(224), byte(159), byte(191)];
    let surrogate = [byte(237), byte(160), byte(128)];
    let overlong_four = [byte(240), byte(143), byte(191), byte(191)];
    let too_high = [byte(244), byte(144), byte(128), byte(128)];
    let forbidden_lead = [byte(245), byte(128), byte(128), byte(128)];
    if !invalid_at(&isolated, 0) || !invalid_at(&overlong_two, 0) || !invalid_at(&overlong_three, 0) || !invalid_at(&surrogate, 0) || !invalid_at(&overlong_four, 0) || !invalid_at(&too_high, 0) || !invalid_at(&forbidden_lead, 0) {
        return -3;
    }
    return 0;
}

fn check_invalid_offsets() -> i32 {
    let invalid_input = [byte(65), byte(226), byte(40), byte(161)];
    let after_multibyte = [byte(194), byte(162), byte(226), byte(40), byte(161)];
    let bad_third = [byte(226), byte(130), byte(65)];
    let bad_fourth = [byte(240), byte(159), byte(152), byte(65)];
    let truncated_two = [byte(65), byte(194)];
    let truncated_three = [byte(65), byte(226), byte(130)];
    let truncated_four = [byte(65), byte(240), byte(159), byte(152)];
    if !invalid_at(&invalid_input, 1) || !invalid_at(&after_multibyte, 2) || !invalid_at(&bad_third, 0) || !invalid_at(&bad_fourth, 0) || !invalid_at(&truncated_two, 1) || !invalid_at(&truncated_three, 1) || !invalid_at(&truncated_four, 1) {
        return -4;
    }
    return 0;
}

fn check_ascii_runs() -> i32 {
    let mut data = b"abcdefghijklmnopqrstuvwxyz0123456789";
    for size in 0..37 {
        if !is_valid(&data[0..size]) { return -101; }
    }
    for index in 0..33 {
        data[index] = 255u8;
        if !invalid_at(&data, index) { return -102; }
        data[index] = 240u8;
        data[index + 1] = 159u8;
        data[index + 2] = 166u8;
        data[index + 3] = 128u8;
        if !is_valid(&data) { return -103; }
        for width in 1..4 {
            let checked = validate_prefix(&data[0..index + width]);
            match checked {
                PrefixValidation::Complete => { return -104; },
                PrefixValidation::Incomplete(offset) => {
                    if offset != index { return -105; }
                },
                PrefixValidation::Invalid(offset) => { return -106; },
            }
        }
        data[index + 3] = 65u8;
        if !invalid_at(&data, index) { return -107; }
        data[index] = 65u8;
        data[index + 1] = 65u8;
        data[index + 2] = 65u8;
    }
    return 0;
}

fn check_invalid_conversion() -> i32 {
    let invalid_input = [byte(65), byte(226), byte(40), byte(161)];
    let mut rejected_owner = new();
    let rejected_growth = try_extend(&mut rejected_owner, &invalid_input);
    if !grew(rejected_growth) {
        return -5;
    }
    let rejected = from_bytes(rejected_owner);
    match rejected {
        FromBytes::Ok(unexpected_text) => { return -6; },
        FromBytes::Invalid(original_owner) => {
            if len(&original_owner) != 4 || !equal_bytes(&original_owner, &invalid_input) {
                return -7;
            }
        },
    }
    return 0;
}

fn check_append(document: &mut Text) -> i32 {
    if byte_len(&*document) != 10 || scalar_count(&*document) != 4 {
        return -10;
    }
    let suffix = [byte(0), byte(101), byte(204), byte(129)];
    let appended = append_utf8(&mut *document, &suffix);
    match appended {
        AppendStatus::Ok => {},
        AppendStatus::InvalidInput(suffix_error) => { return -11; },
        AppendStatus::CapacityOverflow => { return -12; },
        AppendStatus::AllocationFailed => { return -13; },
        AppendStatus::MemoryLimit => { return -14; },
    }
    if byte_len(&*document) != 14 || scalar_count(&*document) != 7 {
        return -15;
    }
    return 0;
}

fn check_invalid_append(document: &mut Text) -> i32 {
    let invalid_input = [byte(65), byte(226), byte(40), byte(161)];
    let refused = append_utf8(&mut *document, &invalid_input);
    match refused {
        AppendStatus::Ok => { return -16; },
        AppendStatus::InvalidInput(append_error) => {
            if append_error != 1 { return -17; }
        },
        AppendStatus::CapacityOverflow => { return -18; },
        AppendStatus::AllocationFailed => { return -19; },
        AppendStatus::MemoryLimit => { return -20; },
    }
    let expected = [byte(65), byte(194), byte(162), byte(226), byte(130), byte(172), byte(240), byte(159), byte(152), byte(128), byte(0), byte(101), byte(204), byte(129)];
    if byte_len(&*document) != 14 || scalar_count(&*document) != 7 || !equals_utf8(&*document, &expected) {
        return -21;
    }
    return 0;
}

fn check_empty_append(document: &mut Text) -> i32 {
    let empty_input: [u8; 0] = [];
    let appended_empty = append_utf8(&mut *document, &empty_input);
    match appended_empty {
        AppendStatus::Ok => {},
        AppendStatus::InvalidInput(empty_error) => { return -22; },
        AppendStatus::CapacityOverflow => { return -23; },
        AppendStatus::AllocationFailed => { return -24; },
        AppendStatus::MemoryLimit => { return -25; },
    }
    return 0;
}

fn check_rejected_truncation(document: &mut Text) -> i32 {
    if truncate(&mut *document, -1) || truncate(&mut *document, 15) || truncate(&mut *document, 13) || truncate(&mut *document, 2) {
        return -26;
    }
    let expected = [byte(65), byte(194), byte(162), byte(226), byte(130), byte(172), byte(240), byte(159), byte(152), byte(128), byte(0), byte(101), byte(204), byte(129)];
    if byte_len(&*document) != 14 || scalar_count(&*document) != 7 || !equals_utf8(&*document, &expected) {
        return -27;
    }
    return 0;
}

fn check_boundary_truncation(document: &mut Text) -> i32 {
    if !truncate(&mut *document, 14) || !truncate(&mut *document, 12) {
        return -28;
    }
    if byte_len(&*document) != 12 || scalar_count(&*document) != 6 {
        return -29;
    }
    if !truncate(&mut *document, 6) {
        return -30;
    }
    if byte_len(&*document) != 6 || scalar_count(&*document) != 3 {
        return -31;
    }
    if !truncate(&mut *document, 0) {
        return -32;
    }
    if byte_len(&*document) != 0 || scalar_count(&*document) != 0 {
        return -33;
    }
    return 0;
}

fn check_valid_conversion() -> i32 {
    let mixed = [byte(65), byte(194), byte(162), byte(226), byte(130), byte(172), byte(240), byte(159), byte(152), byte(128)];
    let mut accepted_owner = new();
    let accepted_growth = try_extend(&mut accepted_owner, &mixed);
    if !grew(accepted_growth) {
        return -8;
    }
    let accepted = from_bytes(accepted_owner);
    match accepted {
        FromBytes::Invalid(unexpected_owner) => { return -9; },
        FromBytes::Ok(owned_text) => {
            let mut document = owned_text;
            let append_result = check_append(&mut document);
            if append_result != 0 { return append_result; }
            let invalid_result = check_invalid_append(&mut document);
            if invalid_result != 0 { return invalid_result; }
            let empty_result = check_empty_append(&mut document);
            if empty_result != 0 { return empty_result; }
            let rejected_boundary_result = check_rejected_truncation(&mut document);
            if rejected_boundary_result != 0 { return rejected_boundary_result; }
            let accepted_boundary_result = check_boundary_truncation(&mut document);
            if accepted_boundary_result != 0 { return accepted_boundary_result; }
            return 0;
        },
    }
}

fn scalar_appended(document: &mut Text, scalar: i32, expected: &[u8], count: i32) -> bool {
    let status = append_scalar(&mut *document, scalar);
    match status {
        ScalarAppendStatus::Ok => {},
        ScalarAppendStatus::InvalidScalar(value) => { return false; },
        ScalarAppendStatus::CapacityOverflow => { return false; },
        ScalarAppendStatus::AllocationFailed => { return false; },
        ScalarAppendStatus::MemoryLimit => { return false; },
    }
    return byte_len(&*document) == expected.len() && scalar_count(&*document) == count && equals_utf8(&*document, &*expected) && is_valid(&*expected);
}

fn check_scalar_low_edges() -> i32 {
    let mut document = new_text();
    let expected = [byte(0), byte(127), byte(194), byte(128), byte(223), byte(191), byte(224), byte(160), byte(128)];
    if !scalar_appended(&mut document, 0, &expected[0..1], 1) { return -34; }
    if !scalar_appended(&mut document, 127, &expected[0..2], 2) { return -35; }
    if !scalar_appended(&mut document, 128, &expected[0..4], 3) { return -36; }
    if !scalar_appended(&mut document, 2047, &expected[0..6], 4) { return -37; }
    if !scalar_appended(&mut document, 2048, &expected, 5) { return -38; }
    if truncate(&mut document, 8) || !equals_utf8(&document, &expected) { return -39; }
    if !truncate(&mut document, 6) || !equals_utf8(&document, &expected[0..6]) || scalar_count(&document) != 4 { return -40; }
    return 0;
}

fn check_scalar_high_edges() -> i32 {
    let mut document = new_text();
    let expected = [byte(237), byte(159), byte(191), byte(238), byte(128), byte(128), byte(239), byte(191), byte(191), byte(240), byte(144), byte(128), byte(128), byte(244), byte(143), byte(191), byte(191)];
    if !scalar_appended(&mut document, 55295, &expected[0..3], 1) { return -41; }
    if !scalar_appended(&mut document, 57344, &expected[0..6], 2) { return -42; }
    if !scalar_appended(&mut document, 65535, &expected[0..9], 3) { return -43; }
    if !scalar_appended(&mut document, 65536, &expected[0..13], 4) { return -44; }
    if !scalar_appended(&mut document, 1114111, &expected, 5) { return -45; }
    if truncate(&mut document, 16) || !equals_utf8(&document, &expected) { return -46; }
    if !truncate(&mut document, 13) || !equals_utf8(&document, &expected[0..13]) || scalar_count(&document) != 4 { return -47; }
    return 0;
}

fn scalar_refused(document: &mut Text, scalar: i32, expected: &[u8]) -> bool {
    let status = append_scalar(&mut *document, scalar);
    match status {
        ScalarAppendStatus::Ok => { return false; },
        ScalarAppendStatus::InvalidScalar(value) => {
            if value != scalar { return false; }
        },
        ScalarAppendStatus::CapacityOverflow => { return false; },
        ScalarAppendStatus::AllocationFailed => { return false; },
        ScalarAppendStatus::MemoryLimit => { return false; },
    }
    return byte_len(&*document) == expected.len() && scalar_count(&*document) == 1 && equals_utf8(&*document, &*expected) && is_valid(&*expected);
}

fn check_scalar_refusals() -> i32 {
    let mut document = new_text();
    let expected = [byte(240), byte(144), byte(128), byte(128), byte(65)];
    if !scalar_appended(&mut document, 65536, &expected[0..4], 1) { return -48; }
    if !scalar_refused(&mut document, -1, &expected[0..4]) { return -49; }
    if !scalar_refused(&mut document, -2147483647 - 1, &expected[0..4]) { return -50; }
    if !scalar_refused(&mut document, 55296, &expected[0..4]) { return -51; }
    if !scalar_refused(&mut document, 56319, &expected[0..4]) { return -52; }
    if !scalar_refused(&mut document, 56320, &expected[0..4]) { return -53; }
    if !scalar_refused(&mut document, 57343, &expected[0..4]) { return -54; }
    if !scalar_refused(&mut document, 1114112, &expected[0..4]) { return -55; }
    if !scalar_refused(&mut document, 2147483647, &expected[0..4]) { return -56; }
    if !scalar_appended(&mut document, 65, &expected, 2) { return -57; }
    return 0;
}

fn check_export() -> i32 {
    let expected = [byte(0), byte(65), byte(194), byte(162), byte(226), byte(130), byte(172), byte(240), byte(159), byte(152), byte(128)];
    let mut owner = new();
    if !grew(try_extend(&mut owner, &expected)) { return -58; }
    let converted = from_bytes(owner);
    match converted {
        FromBytes::Invalid(rejected) => { return -59; },
        FromBytes::Ok(document) => {
            let mut output = new();
            if !grew(append_to_bytes(&document, &mut output)) { return -60; }
            if !equal_bytes(&output, &expected) { return -61; }
            if !equals_utf8(&document, &expected) || byte_len(&document) != 11 || scalar_count(&document) != 5 { return -62; }
            let prefixed_result = check_prefixed_export(&document, &expected);
            if prefixed_result != 0 { return prefixed_result; }
        },
    }
    return 0;
}

fn check_empty_export() -> i32 {
    let document = new_text();
    let mut output = new();
    if !grew(append_to_bytes(&document, &mut output)) || len(&output) != 0 { return -67; }
    let prefix = [byte(255), byte(0)];
    if !grew(try_extend(&mut output, &prefix)) { return -68; }
    if !grew(append_to_bytes(&document, &mut output)) || !equal_bytes(&output, &prefix) { return -69; }
    if byte_len(&document) != 0 || scalar_count(&document) != 0 { return -70; }
    return 0;
}

fn check_prefixed_export(document: &Text, expected: &[u8]) -> i32 {
    let prefix = [byte(255), byte(0)];
    let combined = [byte(255), byte(0), byte(0), byte(65), byte(194), byte(162), byte(226), byte(130), byte(172), byte(240), byte(159), byte(152), byte(128)];
    let mut prefixed = new();
    if !grew(try_extend(&mut prefixed, &prefix)) { return -63; }
    if !grew(append_to_bytes(&*document, &mut prefixed)) { return -64; }
    if !equal_bytes(&prefixed, &combined) { return -65; }
    if !equals_utf8(&*document, &*expected) || byte_len(&*document) != 11 || scalar_count(&*document) != 5 { return -66; }
    return 0;
}

fn check_memory_refusal() -> i32 {
    let expected = [byte(65), byte(66), byte(67), byte(68), byte(69), byte(70), byte(71), byte(72), byte(73)];
    let mut document = new_text();
    let initial = append_utf8(&mut document, &expected[0..8]);
    match initial {
        AppendStatus::Ok => {},
        AppendStatus::InvalidInput(offset) => { return -71; },
        AppendStatus::CapacityOverflow => { return -71; },
        AppendStatus::AllocationFailed => { return -71; },
        AppendStatus::MemoryLimit => { return -71; },
    }
    if equals_utf8(&document, &expected[0..8]) {
        // Leave one byte less than the live memory needed to grow the text.
        let mut filler = new();
        if !grew(try_reserve(&mut filler, 16777097)) { return -72; }
        let refused = append_utf8(&mut document, &expected[8..9]);
        match refused {
            AppendStatus::Ok => { return -73; },
            AppendStatus::InvalidInput(offset) => { return -74; },
            AppendStatus::CapacityOverflow => { return -74; },
            AppendStatus::AllocationFailed => { return -74; },
            AppendStatus::MemoryLimit => {},
        }
        if !equals_utf8(&document, &expected[0..8]) || byte_len(&document) != 8 || scalar_count(&document) != 8 { return -75; }
        let invalid_input = [byte(73), byte(255)];
        let invalid = append_utf8(&mut document, &invalid_input);
        match invalid {
            AppendStatus::Ok => { return -76; },
            AppendStatus::InvalidInput(offset) => { if offset != 1 { return -77; } },
            AppendStatus::CapacityOverflow => { return -78; },
            AppendStatus::AllocationFailed => { return -78; },
            AppendStatus::MemoryLimit => { return -78; },
        }
        let scalar_refusal = append_scalar(&mut document, 73);
        match scalar_refusal {
            ScalarAppendStatus::Ok => { return -79; },
            ScalarAppendStatus::InvalidScalar(value) => { return -80; },
            ScalarAppendStatus::CapacityOverflow => { return -80; },
            ScalarAppendStatus::AllocationFailed => { return -80; },
            ScalarAppendStatus::MemoryLimit => {},
        }
        if !equals_utf8(&document, &expected[0..8]) || byte_len(&document) != 8 || scalar_count(&document) != 8 { return -81; }
    } else {
        return -83;
    }
    if !scalar_appended(&mut document, 73, &expected, 9) { return -82; }
    return 0;
}

fn check_into_bytes() -> i32 {
    let empty = into_bytes(new_text());
    if len(&empty) != 0 || capacity(&empty) != 0 { return -84; }
    let expected = b"\0A¢€😀";
    let mut owner = new();
    if !grew(try_reserve(&mut owner, 4096)) { return -85; }
    if !grew(try_extend(&mut owner, &expected)) { return -85; }
    let original_capacity = capacity(&owner);
    let converted = from_bytes(owner);
    match converted {
        FromBytes::Invalid(rejected) => { return -86; },
        FromBytes::Ok(document) => {
            let output = into_bytes(document);
            if !equal_bytes(&output, &expected) || capacity(&output) != original_capacity { return -87; }
        },
    }
    return 0;
}

enum Exported { Ok(ByteBuf), Refused }

fn export_at_memory_limit(document: Text) -> Exported {
    let mut filler = new();
    if !grew(try_reserve(&mut filler, 16777144)) { return Exported::Refused; }
    let output = into_bytes(document);
    return Exported::Ok(output);
}

fn check_into_bytes_at_memory_limit() -> i32 {
    let expected = [byte(65), byte(66), byte(67), byte(68), byte(69), byte(70), byte(71), byte(72), byte(73)];
    let mut document = new_text();
    let initialized = append_utf8(&mut document, &expected[0..8]);
    match initialized {
        AppendStatus::Ok => {},
        AppendStatus::InvalidInput(offset) => { return -88; },
        AppendStatus::CapacityOverflow => { return -88; },
        AppendStatus::AllocationFailed => { return -88; },
        AppendStatus::MemoryLimit => { return -88; },
    }
    let exported = export_at_memory_limit(document);
    match exported {
        Exported::Refused => { return -89; },
        Exported::Ok(bytes) => {
            let mut output = bytes;
            if capacity(&output) != 8 || !equal_bytes(&output, &expected[0..8]) { return -90; }
            if !grew(try_push(&mut output, byte(73))) || !equal_bytes(&output, &expected) { return -91; }
        },
    }
    return 0;
}

fn borrowed_invalid_at(input: &[u8], expected: i32) -> bool {
    let converted = from_utf8(&*input);
    match converted {
        FromUtf8::Ok(text) => { return false; },
        FromUtf8::InvalidInput(offset) => { return offset == expected; },
        FromUtf8::CapacityOverflow => { return false; },
        FromUtf8::AllocationFailed => { return false; },
        FromUtf8::MemoryLimit => { return false; },
    }
}

fn check_borrowed_conversion() -> i32 {
    let empty: [u8; 0] = [];
    let empty_result = from_utf8(&empty);
    match empty_result {
        FromUtf8::Ok(text) => {
            if byte_len(&text) != 0 || byte_capacity(&text) != 0 || scalar_count(&text) != 0 { return -92; }
        },
        FromUtf8::InvalidInput(offset) => { return -93; },
        FromUtf8::CapacityOverflow => { return -93; },
        FromUtf8::AllocationFailed => { return -93; },
        FromUtf8::MemoryLimit => { return -93; },
    }
    let overlong = [192u8, 128u8];
    let surrogate = [65u8, 237u8, 160u8, 128u8];
    let too_large = [244u8, 144u8, 128u8, 128u8];
    let incomplete = [65u8, 240u8, 159u8, 166u8];
    if !borrowed_invalid_at(&overlong, 0) || !borrowed_invalid_at(&surrogate, 1) || !borrowed_invalid_at(&too_large, 0) || !borrowed_invalid_at(&incomplete, 1) { return -94; }
    let mut input = b"\0A¢€🦀é";
    let expected = b"\0A¢€🦀é";
    let converted = from_utf8(&input);
    match converted {
        FromUtf8::Ok(text) => {
            let mut document = text;
            input[1] = 90u8;
            if !equals_utf8(&document, &expected) || input[1] != 90u8 { return -95; }
            if byte_len(&document) != 14 || scalar_count(&document) != 7 { return -96; }
            if !character_is(&document, 0, '\0', 1) || !character_is(&document, 1, 'A', 2) || !character_is(&document, 2, '¢', 4) || !character_is(&document, 4, '€', 7) || !character_is(&document, 7, '🦀', 11) || !character_is(&document, 11, 'e', 12) || !character_is(&document, 12, '\u{301}', 14) { return -97; }
            if !no_character(&document, 3, false) || !no_character(&document, 5, false) || !no_character(&document, 6, false) || !no_character(&document, 8, false) || !no_character(&document, 9, false) || !no_character(&document, 10, false) || !no_character(&document, 13, false) || !no_character(&document, 14, true) { return -98; }
            if truncate(&mut document, 13) || !equals_utf8(&document, &expected) { return -99; }
            if !truncate(&mut document, 12) || byte_len(&document) != 12 || scalar_count(&document) != 6 { return -100; }
        },
        FromUtf8::InvalidInput(offset) => { return -101; },
        FromUtf8::CapacityOverflow => { return -101; },
        FromUtf8::AllocationFailed => { return -101; },
        FromUtf8::MemoryLimit => { return -101; },
    }
    return 0;
}

fn check_text_reservation() -> i32 {
    let expected = b"\0A¢€🦀é";
    let mut document = new_text();
    let original = byte_capacity(&document);
    if !grew(try_reserve_bytes(&mut document, 0)) || byte_capacity(&document) != original { return -102; }
    let copied = append_utf8(&mut document, &expected);
    match copied {
        AppendStatus::Ok => {},
        AppendStatus::InvalidInput(offset) => { return -103; },
        AppendStatus::CapacityOverflow => { return -103; },
        AppendStatus::AllocationFailed => { return -103; },
        AppendStatus::MemoryLimit => { return -103; },
    }
    if !grew(try_reserve_bytes(&mut document, 32)) { return -104; }
    let reserved = byte_capacity(&document);
    if reserved < 46 || !equals_utf8(&document, &expected) || byte_len(&document) != 14 { return -105; }
    let negative = try_reserve_bytes(&mut document, -1);
    match negative {
        GrowStatus::CapacityOverflow => {},
        GrowStatus::Ok => { return -106; },
        GrowStatus::AllocationFailed => { return -106; },
        GrowStatus::MemoryLimit => { return -106; },
    }
    let overflow = try_reserve_bytes(&mut document, 2147483647);
    match overflow {
        GrowStatus::CapacityOverflow => {},
        GrowStatus::Ok => { return -107; },
        GrowStatus::AllocationFailed => { return -107; },
        GrowStatus::MemoryLimit => { return -107; },
    }
    if byte_capacity(&document) != reserved || !equals_utf8(&document, &expected) || scalar_count(&document) != 7 { return -108; }
    return 0;
}

fn append_greeting(source: Text) -> i32 {
    let prefix = b"Hello, ";
    let suffix = b"Oxid 🦀";
    let expected = b"Hello, Oxid 🦀";
    let mut document = new_text();
    let initialized = append_utf8(&mut document, &prefix);
    match initialized {
        AppendStatus::Ok => {},
        AppendStatus::InvalidInput(offset) => { return -109; },
        AppendStatus::CapacityOverflow => { return -109; },
        AppendStatus::AllocationFailed => { return -109; },
        AppendStatus::MemoryLimit => { return -109; },
    }
    let source_capacity = byte_capacity(&source);
    if !grew(append_text(&mut document, &source)) { return -110; }
    if !equals_utf8(&document, &expected) || byte_len(&document) != 16 || scalar_count(&document) != 13 { return -111; }
    if !equals_utf8(&source, &suffix) || byte_capacity(&source) != source_capacity { return -112; }
    let empty = new_text();
    let previous_capacity = byte_capacity(&document);
    if !grew(append_text(&mut document, &empty)) || byte_capacity(&document) != previous_capacity || !equals_utf8(&document, &expected) { return -113; }
    return 0;
}

fn check_text_append() -> i32 {
    let suffix = b"Oxid 🦀";
    let converted = from_utf8(&suffix);
    match converted {
        FromUtf8::Ok(text) => { return append_greeting(text); },
        FromUtf8::InvalidInput(offset) => { return -114; },
        FromUtf8::CapacityOverflow => { return -114; },
        FromUtf8::AllocationFailed => { return -114; },
        FromUtf8::MemoryLimit => { return -114; },
    }
}

fn refuse_text_growth(source: &Text, output: &mut Text) -> i32 {
    let expected = b"ABCDEFGH";
    let source_capacity = byte_capacity(&*source);
    let output_capacity = byte_capacity(&*output);
    if source_capacity != 8 || output_capacity != 8 { return -115; }
    let mut filler = new();
    // Two text allocations and this filler each have a 32-byte heap header.
    let available = 16777216 - source_capacity - output_capacity - 96;
    if !grew(try_reserve(&mut filler, available)) { return -116; }
    let refused = append_text(&mut *output, &*source);
    match refused {
        GrowStatus::MemoryLimit => {},
        GrowStatus::Ok => { return -117; },
        GrowStatus::CapacityOverflow => { return -117; },
        GrowStatus::AllocationFailed => { return -117; },
    }
    let reservation = try_reserve_bytes(&mut *output, 1);
    match reservation {
        GrowStatus::MemoryLimit => {},
        GrowStatus::Ok => { return -118; },
        GrowStatus::CapacityOverflow => { return -118; },
        GrowStatus::AllocationFailed => { return -118; },
    }
    let copied = from_utf8(&expected);
    match copied {
        FromUtf8::MemoryLimit => {},
        FromUtf8::Ok(text) => { return -119; },
        FromUtf8::InvalidInput(offset) => { return -119; },
        FromUtf8::CapacityOverflow => { return -119; },
        FromUtf8::AllocationFailed => { return -119; },
    }
    let invalid = [65u8, 255u8];
    if !borrowed_invalid_at(&invalid, 1) { return -120; }
    let empty: [u8; 0] = [];
    let empty_result = from_utf8(&empty);
    match empty_result {
        FromUtf8::Ok(text) => {
            if byte_len(&text) != 0 || byte_capacity(&text) != 0 { return -121; }
        },
        FromUtf8::InvalidInput(offset) => { return -122; },
        FromUtf8::CapacityOverflow => { return -122; },
        FromUtf8::AllocationFailed => { return -122; },
        FromUtf8::MemoryLimit => { return -122; },
    }
    if !equals_utf8(&*source, &expected) || !equals_utf8(&*output, &expected) || byte_len(&*source) != 8 || byte_len(&*output) != 8 || byte_capacity(&*source) != source_capacity || byte_capacity(&*output) != output_capacity { return -123; }
    return 0;
}

fn check_text_memory_refusal() -> i32 {
    let expected = b"ABCDEFGH";
    let doubled = b"ABCDEFGHABCDEFGH";
    let converted = from_utf8(&expected);
    match converted {
        FromUtf8::Ok(source) => {
            let mut document = new_text();
            let initialized = append_utf8(&mut document, &expected);
            match initialized {
                AppendStatus::Ok => {},
                AppendStatus::InvalidInput(offset) => { return -124; },
                AppendStatus::CapacityOverflow => { return -124; },
                AppendStatus::AllocationFailed => { return -124; },
                AppendStatus::MemoryLimit => { return -124; },
            }
            let refused = refuse_text_growth(&source, &mut document);
            if refused != 0 { return refused; }
            if !grew(append_text(&mut document, &source)) { return -125; }
            if !equals_utf8(&document, &doubled) || !equals_utf8(&source, &expected) { return -126; }
        },
        FromUtf8::InvalidInput(offset) => { return -127; },
        FromUtf8::CapacityOverflow => { return -127; },
        FromUtf8::AllocationFailed => { return -127; },
        FromUtf8::MemoryLimit => { return -127; },
    }
    return 0;
}

fn main() -> i32 {
    let ascii_result = check_ascii_runs();
    if ascii_result != 0 { return ascii_result; }
    let empty_result = check_empty();
    if empty_result != 0 { return empty_result; }
    let edges_result = check_valid_edges();
    if edges_result != 0 { return edges_result; }
    let leads_result = check_invalid_leads();
    if leads_result != 0 { return leads_result; }
    let offsets_result = check_invalid_offsets();
    if offsets_result != 0 { return offsets_result; }
    let rejected_result = check_invalid_conversion();
    if rejected_result != 0 { return rejected_result; }
    let accepted_result = check_valid_conversion();
    if accepted_result != 0 { return accepted_result; }
    let scalar_low_result = check_scalar_low_edges();
    if scalar_low_result != 0 { return scalar_low_result; }
    let scalar_high_result = check_scalar_high_edges();
    if scalar_high_result != 0 { return scalar_high_result; }
    let scalar_refusal_result = check_scalar_refusals();
    if scalar_refusal_result != 0 { return scalar_refusal_result; }
    let export_result = check_export();
    if export_result != 0 { return export_result; }
    let empty_export_result = check_empty_export();
    if empty_export_result != 0 { return empty_export_result; }
    let memory_result = check_memory_refusal();
    if memory_result != 0 { return memory_result; }
    let into_bytes_result = check_into_bytes();
    if into_bytes_result != 0 { return into_bytes_result; }
    let full_heap_result = check_into_bytes_at_memory_limit();
    if full_heap_result != 0 { return full_heap_result; }
    let character_result = check_character_access();
    if character_result != 0 { return character_result; }
    let borrowed_result = check_borrowed_conversion();
    if borrowed_result != 0 { return borrowed_result; }
    let reservation_result = check_text_reservation();
    if reservation_result != 0 { return reservation_result; }
    let text_append_result = check_text_append();
    if text_append_result != 0 { return text_append_result; }
    let text_memory_result = check_text_memory_refusal();
    if text_memory_result != 0 { return text_memory_result; }
    return 0;
}
