use crate::model::Compiler;
use crate::model::Value;
use crate::model::grown;
use crate::model::Binding;
use crate::model::Record;
use crate::model::Token;
use crate::model::token;
use crate::model::array_type;
use crate::model::is_array;
use crate::model::array_count;
use crate::model::array_element;
use crate::model::is_slice;
use crate::model::slice_element;
use crate::model::is_record_reference;
use crate::model::record_value_type;
use crate::model::record_type;
use crate::model::value_cells;
use crate::model::read_stdin_binding;
use crate::model::write_stdout_binding;
use crate::model::read_some_binding;
use crate::model::code;
use crate::model::is_record;
use crate::model::record_index;
use crate::model::is_byte_buffer;
use crate::model::is_file;
use crate::model::needs_drop;
use crate::model::uses_heap;
use crate::model::vector_element;
use crate::model::vector_runtime_tag;
use crate::model::referent_record;
use crate::model::copy_record_shape;
use alloc::vec::len as vector_len;
use alloc::vec::Vec;
use alloc::bytes::len;
use alloc::bytes::try_extend;
use alloc::bytes::take;

pub fn append(c: &mut Compiler, destination: i32, bytes: &[u8]) -> () {
    if c.error != 0 { return; }
    let mut size = len(&*c.body);
    if destination == 0 { size = len(&*c.module); }
    if destination == 1 { size = len(&*c.slots); }
    if bytes.len() > 8388608 - size { c.error = 68; return; }
    let mut ok = false;
    if destination == 0 { ok = grown(try_extend(&mut *c.module, &*bytes)); }
    else {
        if destination == 1 { ok = grown(try_extend(&mut *c.slots, &*bytes)); }
        else { ok = grown(try_extend(&mut *c.body, &*bytes)); }
    }
    if !ok { c.error = 68; }
    return;
}
fn module_text(c: &mut Compiler, bytes: &[u8]) -> () {
    append(&mut *c, 0, &*bytes);
    return;
}
fn body_text(c: &mut Compiler, bytes: &[u8]) -> () {
    append(&mut *c, 2, &*bytes);
    return;
}
fn body_operand(c: &mut Compiler, value: Value) -> () {
    operand(&mut *c, 2, value);
    return;
}
fn body_type(c: &mut Compiler, ty: i32) -> () {
    write_type(&mut *c, 2, ty, false);
    return;
}
fn module_type(c: &mut Compiler, ty: i32) -> () {
    write_type(&mut *c, 0, ty, false);
    return;
}
pub fn number(c: &mut Compiler, destination: i32, value: i32) -> () {
    decimal(&mut *c, destination, value.to_i64());
    return;
}
fn line_end(c: &mut Compiler) -> () {
    let text = b"\n";
    body_text(&mut *c, &text);
    return;
}
fn call_end(c: &mut Compiler) -> () {
    let text = b")\n";
    body_text(&mut *c, &text);
    return;
}
fn i32_separator(c: &mut Compiler) -> () {
    let text = b", i32 ";
    body_text(&mut *c, &text);
    return;
}
fn body_space(c: &mut Compiler) -> () {
    let text = b" ";
    body_text(&mut *c, &text);
    return;
}
fn slot_separator(c: &mut Compiler) -> () {
    let text = b", ptr %s";
    body_text(&mut *c, &text);
    return;
}
fn pointer_separator(c: &mut Compiler) -> () {
    let text = b", ptr ";
    body_text(&mut *c, &text);
    return;
}
fn body_comma(c: &mut Compiler) -> () {
    let text = b", ";
    body_text(&mut *c, &text);
    return;
}
fn value_name(c: &mut Compiler, id: i32) -> () {
    let prefix = b"  %v";
    body_text(&mut *c, &prefix);
    number(&mut *c, 2, id);
    return;
}
fn decimal(c: &mut Compiler, destination: i32, value: i64) -> () {
    let minus = b"-";
    let mut digits = b"00000000000000000000";
    let mut at = 20;
    let mut remaining = value;
    if remaining > 0i64 { remaining = 0i64 - remaining; }
    while remaining != 0i64 || at == 20 {
        at = at - 1;
        let digit_code = 48i64 - remaining % 10i64;
        digits[at] = digit_code.to_u8_checked();
        remaining = remaining / 10i64;
    }
    if value < 0i64 { append(&mut *c, destination, &minus); }
    append(&mut *c, destination, &digits[at..20]);
    return;
}
fn write_scalar_type(c: &mut Compiler, destination: i32, ty: i32, result: bool) -> () {
    let int_type = b"i32";
    let unit_result = b"void";
    let bool_type = b"i1";
    let byte_type = b"i8";
    let long_type = b"i64";
    if ty == 1 || ty == 6 || ty == 7 || ty == 12 { append(&mut *c, destination, &int_type); return; }
    if ty == 4 || ty == 9 { append(&mut *c, destination, &byte_type); return; }
    if ty == 10 || ty == 11 { let short_type = b"i16"; append(&mut *c, destination, &short_type); return; }
    if ty == 5 || ty == 8 || ty == 13 { append(&mut *c, destination, &long_type); return; }
    if ty == 3 && result { append(&mut *c, destination, &unit_result); }
    else { append(&mut *c, destination, &bool_type); }
    return;
}
pub fn write_type(c: &mut Compiler, destination: i32, ty: i32, result: bool) -> () {
    if is_record_reference(ty) {
        let pointer = b"ptr";
        append(&mut *c, destination, &pointer);
        return;
    }
    if is_slice(ty) {
        let view = b"{ ptr, i32 }";
        append(&mut *c, destination, &view);
        return;
    }
    if is_record(ty) {
        let record = b"%r";
        append(&mut *c, destination, &record);
        number(&mut *c, destination, record_index(ty));
        return;
    }
    if is_array(ty) {
        let open = b"[";
        let separator = b" x ";
        let end = b"]";
        append(&mut *c, destination, &open);
        number(&mut *c, destination, array_count(ty));
        append(&mut *c, destination, &separator);
        write_scalar_type(&mut *c, destination, array_element(ty), false);
        append(&mut *c, destination, &end);
        return;
    }
    write_scalar_type(&mut *c, destination, ty, result);
    return;
}
pub fn operand(c: &mut Compiler, destination: i32, value: Value) -> () {
    let literal_bytes_0 = b"false";
    let literal_bytes_1 = b"%v";
    let zero_value = b"zeroinitializer";

    if value.ty == 3 { append(&mut *c, destination, &literal_bytes_0); }
    else if (is_record(value.ty) || is_array(value.ty)) && value.id == -1 { append(&mut *c, destination, &zero_value); }
    else if value.id < -1 {
        let row = token(&*c, -2 - value.id);
        literal_text(&mut *c, destination, row);
    }
    else {
        append(&mut *c, destination, &literal_bytes_1);
        number(&mut *c, destination, value.id);
    }
    return;
}
pub fn fresh(c: &mut Compiler) -> i32 {
    let value = c.next_value;
    if value >= 131072 { c.error = 68; return 0; }
    c.next_value = value + 1;
    return value;
}
pub fn new_label(c: &mut Compiler) -> i32 {
    let value = c.next_label;
    if value >= 65536 { c.error = 68; return 0; }
    c.next_label = value + 1;
    return value;
}
pub fn label(c: &mut Compiler, id: i32) -> () {
    let literal_bytes_0 = b"b";
    let literal_bytes_1 = b":\n";

    body_text(&mut *c, &literal_bytes_0); number(&mut *c, 2, id); body_text(&mut *c, &literal_bytes_1);
    c.terminated = false;
    return;
}
pub fn ensure(c: &mut Compiler) -> () {
    if c.terminated { let id = new_label(&mut *c); label(&mut *c, id); }
    return;
}
pub fn branch(c: &mut Compiler, target: i32) -> () {
    let literal_bytes_0 = b"  br label %b";

    if !c.terminated {
        body_text(&mut *c, &literal_bytes_0); number(&mut *c, 2, target); line_end(&mut *c);
        c.terminated = true;
    }
    return;
}
pub fn conditional(c: &mut Compiler, value: Value, yes: i32, no: i32) -> () {
    let literal_bytes_0 = b"  br i1 ";
    let literal_bytes_1 = b", label %b";

    body_text(&mut *c, &literal_bytes_0); body_operand(&mut *c, value);
    body_text(&mut *c, &literal_bytes_1); number(&mut *c, 2, yes);
    body_text(&mut *c, &literal_bytes_1); number(&mut *c, 2, no); line_end(&mut *c);
    c.terminated = true;
    return;
}
pub fn slot(c: &mut Compiler, ty: i32) -> i32 {
    let literal_bytes_0 = b"  %s";
    let literal_bytes_1 = b" = alloca ";
    let literal_bytes_2 = b"\n";

    if ty == 3 { return -1; }
    let id = c.next_slot;
    let cells = value_cells(&*c, ty);
    if cells > 4096 - id { c.error = 68; return 0; }
    c.next_slot = id + cells;
    append(&mut *c, 1, &literal_bytes_0); number(&mut *c, 1, id);
    append(&mut *c, 1, &literal_bytes_1); write_type(&mut *c, 1, ty, false);
    append(&mut *c, 1, &literal_bytes_2);
    return id;
}
pub fn store(c: &mut Compiler, position: i32, value: Value) -> () {
    if value.id < -1 {
        store_byte_literal(&mut *c, position, value);
        return;
    }
    let literal_bytes_0 = b"  store ";

    if value.ty == 3 { return; }
    body_text(&mut *c, &literal_bytes_0); body_type(&mut *c, value.ty);
    body_space(&mut *c); body_operand(&mut *c, value);
    slot_separator(&mut *c); number(&mut *c, 2, position); line_end(&mut *c);
    return;
}
pub fn load(c: &mut Compiler, position: i32, ty: i32) -> Value {
    let literal_bytes_1 = b" = load ";

    if ty == 3 { return Value { ty: 3, id: -1 }; }
    let id = fresh(&mut *c);
    value_name(&mut *c, id);
    body_text(&mut *c, &literal_bytes_1); body_type(&mut *c, ty);
    slot_separator(&mut *c); number(&mut *c, 2, position); line_end(&mut *c);
    return Value { ty: ty, id: id };
}
pub fn constant(c: &mut Compiler, ty: i32, value: i64) -> Value {
    let numeric = b" = add ";
    let zero = b" 0, ";
    let boolean = b" = icmp ne i32 0, ";

    if ty == 3 { return Value { ty: 3, id: -1 }; }
    let id = fresh(&mut *c);
    value_name(&mut *c, id);
    if ty == 2 { body_text(&mut *c, &boolean); }
    else {
        body_text(&mut *c, &numeric);
        body_type(&mut *c, ty);
        body_text(&mut *c, &zero);
    }
    decimal(&mut *c, 2, value); line_end(&mut *c);
    return Value { ty: ty, id: id };
}
fn literal_name(c: &mut Compiler, destination: i32, index: i32) -> () {
    let prefix = b"@data_";
    append(&mut *c, destination, &prefix);
    number(&mut *c, destination, index);
    return;
}
fn hex_byte(value: i32) -> u8 {
    let mut ascii = value + 48;
    if value > 9 { ascii = value + 55; }
    return ascii.to_u8_checked();
}
fn literal_text(c: &mut Compiler, destination: i32, row: Token) -> () {
    let data = b"c\"";
    let end = b"\"";
    append(&mut *c, destination, &data);
    let mut at = row.decoded_start;
    while at < row.decoded_start + row.decoded_length && c.error == 0 {
        let value = code(&*c.literals, at);
        let escaped = [92u8, hex_byte(value / 16), hex_byte(value % 16)];
        append(&mut *c, destination, &escaped);
        at = at + 1;
    }
    append(&mut *c, destination, &end);
    return;
}
fn literal_constant(c: &mut Compiler, index: i32, row: Token) -> () {
    let prefix = b" = private constant ";
    let space = b" ";
    let line = b"\n";
    literal_name(&mut *c, 0, index);
    module_text(&mut *c, &prefix);
    write_type(&mut *c, 0, array_type(4, row.decoded_length), false);
    module_text(&mut *c, &space); literal_text(&mut *c, 0, row); module_text(&mut *c, &line);
    return;
}
fn byte_literals(c: &mut Compiler) -> () {
    let intrinsic = b"declare void @llvm.memcpy.p0.p0.i64(ptr, ptr, i64, i1 immarg)\n";
    module_text(&mut *c, &intrinsic);
    let mut index = 0;
    while index < vector_len(&*c.tokens) && c.error == 0 {
        let row = c.tokens[index];
        if row.kind == 50 { literal_constant(&mut *c, index, row); }
        index = index + 1;
    }
    return;
}
pub fn byte_literal(index: i32, length: i32) -> Value {
    // Leave large byte constants out of SSA so a local store can use one copy.
    return Value { ty: array_type(4, length), id: -2 - index };
}
fn store_byte_literal(c: &mut Compiler, position: i32, value: Value) -> () {
    let copy = b"  call void @llvm.memcpy.p0.p0.i64(ptr align 1 %s";
    let pointer = b", ptr align 1 ";
    let width = b", i64 ";
    let end = b", i1 false)\n";
    body_text(&mut *c, &copy); number(&mut *c, 2, position); body_text(&mut *c, &pointer);
    literal_name(&mut *c, 2, -2 - value.id);
    body_text(&mut *c, &width); number(&mut *c, 2, array_count(value.ty));
    body_text(&mut *c, &end);
    return;
}
pub fn insert_field(c: &mut Compiler, aggregate: Value, value: Value, field: i32) -> Value {
    let insert = b" = insertvalue ";
    let first = b" zeroinitializer";
    let id = fresh(&mut *c);
    value_name(&mut *c, id); body_text(&mut *c, &insert);
    body_type(&mut *c, aggregate.ty);
    if aggregate.id < 0 { body_text(&mut *c, &first); }
    else { body_space(&mut *c); body_operand(&mut *c, aggregate); }
    body_comma(&mut *c); body_type(&mut *c, value.ty);
    body_space(&mut *c); body_operand(&mut *c, value);
    body_comma(&mut *c); number(&mut *c, 2, field); line_end(&mut *c);
    return Value { ty: aggregate.ty, id: id };
}
pub fn extract_field(c: &mut Compiler, aggregate: Value, field: i32, ty: i32) -> Value {
    let extract = b" = extractvalue ";
    let id = fresh(&mut *c);
    value_name(&mut *c, id); body_text(&mut *c, &extract);
    body_type(&mut *c, aggregate.ty);
    body_space(&mut *c); body_operand(&mut *c, aggregate);
    body_comma(&mut *c); number(&mut *c, 2, field); line_end(&mut *c);
    return Value { ty: ty, id: id };
}
fn require_index_bounds(c: &mut Compiler, within: Value) -> () {
    let failure = b"  call void @__oxid_overflow(ptr @index_error, i64 26)\n  unreachable\n";
    let valid = new_label(&mut *c);
    let invalid = new_label(&mut *c);
    conditional(&mut *c, within, valid, invalid);
    label(&mut *c, invalid);
    body_text(&mut *c, &failure);
    label(&mut *c, valid);
    return;
}
fn check_index(c: &mut Compiler, index: Value, length: Value) -> () {
    let compare = b" = icmp ult i32 ";
    let id = fresh(&mut *c);
    value_name(&mut *c, id); body_text(&mut *c, &compare);
    body_operand(&mut *c, index); body_comma(&mut *c);
    body_operand(&mut *c, length); line_end(&mut *c);
    require_index_bounds(&mut *c, Value { ty: 2, id: id });
    return;
}
pub fn array_address(c: &mut Compiler, ty: i32, base: i32, stack_slot: bool, index: Value) -> i32 {
    let element = b" = getelementptr inbounds ";
    let field_prefix = b", ptr %v";
    let ordinal = b", i32 0, i32 ";
    let count = array_count(ty);
    let length = constant(&mut *c, 1, count.to_i64());
    check_index(&mut *c, index, length);
    let pointer = fresh(&mut *c);
    value_name(&mut *c, pointer); body_text(&mut *c, &element);
    body_type(&mut *c, ty);
    if stack_slot { slot_separator(&mut *c); }
    else { body_text(&mut *c, &field_prefix); }
    number(&mut *c, 2, base); body_text(&mut *c, &ordinal);
    body_operand(&mut *c, index); line_end(&mut *c);
    return pointer;
}
pub fn load_element(c: &mut Compiler, pointer: i32, element: i32) -> Value {
    let load_instruction = b" = load ";
    let address = b", ptr %v";
    let id = fresh(&mut *c);
    value_name(&mut *c, id); body_text(&mut *c, &load_instruction);
    body_type(&mut *c, element);
    body_text(&mut *c, &address); number(&mut *c, 2, pointer); line_end(&mut *c);
    return Value { ty: element, id: id };
}
pub fn array_index(c: &mut Compiler, binding: Binding, index: Value) -> Value {
    let pointer = array_address(&mut *c, binding.ty, binding.slot, true, index);
    return load_element(&mut *c, pointer, array_element(binding.ty));
}
fn record_slice_address(c: &mut Compiler, view: Value, index: Value, element: i32) -> i32 {
    let address = b" = getelementptr inbounds i8, ptr ";
    let displacement = b", i64 ";
    let shape = copy_record_shape(&*c, element);
    let width = shape.dense;
    let scale = constant(&mut *c, 5, width.to_i64());
    let extended = widen(&mut *c, index, 5);
    let offset = binary(&mut *c, 31, extended, scale);
    let base = extract_field(&mut *c, view, 0, 0);
    let pointer = fresh(&mut *c);
    value_name(&mut *c, pointer);
    body_text(&mut *c, &address); body_operand(&mut *c, base);
    body_text(&mut *c, &displacement); body_operand(&mut *c, offset); line_end(&mut *c);
    return pointer;
}
fn slice_address(c: &mut Compiler, view: Value, index: Value) -> i32 {
    let element_type = slice_element(view.ty);
    if is_record(element_type) { return record_slice_address(&mut *c, view, index, element_type); }
    let element = b" = getelementptr inbounds ";
    let base = extract_field(&mut *c, view, 0, 0);
    let pointer = fresh(&mut *c);
    value_name(&mut *c, pointer); body_text(&mut *c, &element);
    write_scalar_type(&mut *c, 2, element_type, false);
    pointer_separator(&mut *c); body_operand(&mut *c, base);
    i32_separator(&mut *c); body_operand(&mut *c, index);
    line_end(&mut *c);
    return pointer;
}
fn checked_slice_address(c: &mut Compiler, binding: Binding, index: Value) -> i32 {
    let view = load(&mut *c, binding.slot, binding.ty);
    let length = extract_field(&mut *c, view, 1, 1);
    check_index(&mut *c, index, length);
    return slice_address(&mut *c, view, index);
}
pub fn slice_index(c: &mut Compiler, binding: Binding, index: Value) -> Value {
    let pointer = checked_slice_address(&mut *c, binding, index);
    return vector_load(&mut *c, pointer, slice_element(binding.ty));
}
fn slice_value(c: &mut Compiler, ty: i32, length: Value, pointer: i32, stack_slot: bool) -> Value {
    let start = b" = insertvalue { ptr, i32 } zeroinitializer, ptr ";
    let local = b"%s";
    let temporary = b"%v";
    let end = b", 0\n";
    let id = fresh(&mut *c);
    value_name(&mut *c, id); body_text(&mut *c, &start);
    if stack_slot { body_text(&mut *c, &local); }
    else { body_text(&mut *c, &temporary); }
    number(&mut *c, 2, pointer); body_text(&mut *c, &end);
    return insert_field(&mut *c, Value { ty: ty, id: id }, length, 1);
}
pub fn borrow_array(c: &mut Compiler, binding: Binding, ty: i32) -> Value {
    let count = array_count(binding.ty);
    let length = constant(&mut *c, 1, count.to_i64());
    return slice_value(&mut *c, ty, length, binding.slot, true);
}
pub fn project_slice(c: &mut Compiler, view: Value, start: Value, end: Value) -> Value {
    let extent = extract_field(&mut *c, view, 1, 1);
    // Both operands are i32. Unsigned comparisons also reject negative
    // endpoints before forming the pointer or calculating the new length.
    let start_bits = Value { ty: 7, id: start.id };
    let end_bits = Value { ty: 7, id: end.id };
    let extent_bits = Value { ty: 7, id: extent.id };
    let ordered = binary(&mut *c, 38, start_bits, end_bits);
    require_index_bounds(&mut *c, ordered);
    let inside = binary(&mut *c, 38, end_bits, extent_bits);
    require_index_bounds(&mut *c, inside);
    let pointer = slice_address(&mut *c, view, start);
    let length = binary(&mut *c, 30, end, start);
    return slice_value(&mut *c, view.ty, length, pointer, false);
}
pub fn store_element(c: &mut Compiler, pointer: i32, value: Value) -> () {
    let store_instruction = b"  store ";
    let address = b", ptr %v";
    body_text(&mut *c, &store_instruction);
    body_type(&mut *c, value.ty);
    body_space(&mut *c); body_operand(&mut *c, value);
    body_text(&mut *c, &address); number(&mut *c, 2, pointer); line_end(&mut *c);
    return;
}
pub fn array_store(c: &mut Compiler, binding: Binding, index: Value, value: Value) -> () {
    let pointer = array_address(&mut *c, binding.ty, binding.slot, true, index);
    store_element(&mut *c, pointer, value);
    return;
}
pub fn slice_store(c: &mut Compiler, binding: Binding, index: Value, value: Value) -> () {
    let pointer = checked_slice_address(&mut *c, binding, index);
    if is_record(value.ty) { vector_store(&mut *c, pointer, value); }
    else { store_element(&mut *c, pointer, value); }
    return;
}
pub fn borrow_record(c: &mut Compiler, binding: Binding, ty: i32) -> Value {
    if is_record_reference(binding.ty) {
        let pointer = load(&mut *c, binding.slot, binding.ty);
        return Value { ty: ty, id: pointer.id };
    }
    let address = b" = getelementptr inbounds ";
    let end = b", i32 0\n";
    let pointer = fresh(&mut *c);
    value_name(&mut *c, pointer); body_text(&mut *c, &address);
    body_type(&mut *c, binding.ty); slot_separator(&mut *c);
    number(&mut *c, 2, binding.slot); body_text(&mut *c, &end);
    return Value { ty: ty, id: pointer };
}

pub fn byte_buffer_view(c: &mut Compiler, buffer: Value, ty: i32) -> Value {
    let invocation = b" = call ptr @__oxid_scalar_bytebuf_view(ptr ";
    let output = slot(&mut *c, 1);
    let pointer = fresh(&mut *c);
    value_name(&mut *c, pointer); body_text(&mut *c, &invocation);
    body_operand(&mut *c, buffer); slot_separator(&mut *c); number(&mut *c, 2, output);
    call_end(&mut *c);
    let count = load(&mut *c, output, 1);
    return slice_value(&mut *c, ty, count, pointer, false);
}

pub fn vector_view(c: &mut Compiler, buffer: Value, element: i32, ty: i32) -> Value {
    let invocation = b" = call ptr @__oxid_scalar_vector_view(ptr ";
    let output = slot(&mut *c, 1);
    let pointer = fresh(&mut *c);
    value_name(&mut *c, pointer); body_text(&mut *c, &invocation);
    body_operand(&mut *c, buffer); i32_separator(&mut *c);
    number(&mut *c, 2, vector_runtime_tag(element)); slot_separator(&mut *c);
    number(&mut *c, 2, output); call_end(&mut *c);
    let count = load(&mut *c, output, 1);
    return slice_value(&mut *c, ty, count, pointer, false);
}

pub fn vector_index(c: &mut Compiler, buffer: Value, index: Value, element: i32) -> i32 {
    let invocation = b" = call ptr @__oxid_scalar_vector_index(ptr ";
    let result = fresh(&mut *c);
    value_name(&mut *c, result); body_text(&mut *c, &invocation);
    body_operand(&mut *c, buffer); i32_separator(&mut *c);
    number(&mut *c, 2, vector_runtime_tag(element)); i32_separator(&mut *c);
    body_operand(&mut *c, index); call_end(&mut *c);
    return result;
}

fn vector_scalar(c: &mut Compiler, value: Value) -> Value {
    if value.ty == 2 { return widen(&mut *c, value, 4); }
    return value;
}

fn packed_slot(c: &mut Compiler, bytes: i32) -> i32 {
    let prefix = b"  %s";
    let array = b" = alloca [";
    let end = b" x i8]\n";
    let id = c.next_slot;
    let cells = (bytes + 7) / 8;
    if cells > 4096 - id { c.error = 68; return 0; }
    c.next_slot = id + cells;
    append(&mut *c, 1, &prefix); number(&mut *c, 1, id);
    append(&mut *c, 1, &array); number(&mut *c, 1, bytes); append(&mut *c, 1, &end);
    return id;
}

fn pack_vector_item(c: &mut Compiler, value: Value) -> i32 {
    let invocation = b"  call void @__oxid_scalar_vector_pack(i32 ";
    let shape = copy_record_shape(&*c, value.ty);
    let owner = slot(&mut *c, value.ty);
    store(&mut *c, owner, value);
    let packed = packed_slot(&mut *c, shape.dense);
    body_text(&mut *c, &invocation); number(&mut *c, 2, vector_runtime_tag(value.ty));
    slot_separator(&mut *c); number(&mut *c, 2, owner);
    slot_separator(&mut *c); number(&mut *c, 2, packed); call_end(&mut *c);
    return packed;
}

pub fn vector_load(c: &mut Compiler, pointer: i32, element: i32) -> Value {
    if !is_record(element) { return load_element(&mut *c, pointer, element); }
    let invocation = b"  call void @__oxid_scalar_vector_unpack(i32 ";
    let source = b", ptr %v";
    let owner = slot(&mut *c, element);
    store(&mut *c, owner, Value { ty: element, id: -1 });
    body_text(&mut *c, &invocation); number(&mut *c, 2, vector_runtime_tag(element));
    body_text(&mut *c, &source); number(&mut *c, 2, pointer);
    slot_separator(&mut *c); number(&mut *c, 2, owner); call_end(&mut *c);
    return load(&mut *c, owner, element);
}

pub fn vector_store(c: &mut Compiler, pointer: i32, value: Value) -> () {
    if is_record(value.ty) {
        let invocation = b"  call void @__oxid_scalar_vector_write(i32 ";
        let source = b", ptr %s";
        let output = b", ptr %v";
        let end = b")\n";
        let packed = pack_vector_item(&mut *c, value);
        body_text(&mut *c, &invocation); number(&mut *c, 2, vector_runtime_tag(value.ty));
        body_text(&mut *c, &source); number(&mut *c, 2, packed);
        body_text(&mut *c, &output); number(&mut *c, 2, pointer); body_text(&mut *c, &end);
        return;
    }
    let item = vector_scalar(&mut *c, value);
    store_element(&mut *c, pointer, item);
    return;
}

fn vector_operation_arguments(c: &mut Compiler, count: Value, scalar_slot: i32) -> () {
    let zero = b"0";
    let local = b"%s";
    let null_pointer = b"null";
    i32_separator(&mut *c);
    if count.ty == 1 { body_operand(&mut *c, count); } else { body_text(&mut *c, &zero); }
    pointer_separator(&mut *c);
    if scalar_slot >= 0 { body_text(&mut *c, &local); number(&mut *c, 2, scalar_slot); }
    else { body_text(&mut *c, &null_pointer); }
    return;
}

pub fn vector_operation(c: &mut Compiler, operation: i32, buffer: Value,
    count: Value, scalar: Value, view: Value) -> Value {
    let ty = referent_record(buffer.ty);
    if operation == 8 {
        let moved = load_element(&mut *c, buffer.id, ty);
        store_element(&mut *c, buffer.id, Value { ty: ty, id: -1 });
        return moved;
    }
    let invocation = b" = call i32 @__oxid_scalar_vector_operation(i32 ";
    let null_source = b", ptr null, i32 0)\n";
    let mut scalar_slot = -1;
    if operation == 4 || operation == 6 {
        if is_record(scalar.ty) { scalar_slot = pack_vector_item(&mut *c, scalar); }
        else {
            let item = vector_scalar(&mut *c, scalar);
            scalar_slot = slot(&mut *c, item.ty);
            store(&mut *c, scalar_slot, item);
        }
    }
    let mut base = Value { ty: 0, id: -1 };
    let mut length = Value { ty: 0, id: -1 };
    if operation == 5 {
        base = extract_field(&mut *c, view, 0, 0);
        length = extract_field(&mut *c, view, 1, 1);
    }
    let tag = vector_runtime_tag(vector_element(&*c, ty));
    let id = fresh(&mut *c);
    value_name(&mut *c, id); body_text(&mut *c, &invocation);
    number(&mut *c, 2, operation); i32_separator(&mut *c); number(&mut *c, 2, tag);
    pointer_separator(&mut *c); body_operand(&mut *c, buffer);
    vector_operation_arguments(&mut *c, count, scalar_slot);
    if operation == 5 {
        let end = b")\n";
        pointer_separator(&mut *c); body_operand(&mut *c, base);
        i32_separator(&mut *c); body_operand(&mut *c, length); body_text(&mut *c, &end);
    } else { body_text(&mut *c, &null_source); }
    let score = Value { ty: 1, id: id };
    if operation == 1 || operation == 2 { return score; }
    if operation == 7 { return Value { ty: 3, id: -1 }; }
    let aggregate = Value { ty: record_type(c.growth_status), id: -1 };
    return insert_field(&mut *c, aggregate, score, 0);
}

fn drop_callee(c: &mut Compiler, destination: i32, ty: i32) -> () {
    let buffer = b"@__oxid_bytebuf_drop";
    let file = b"@__oxid_file_drop";
    let record = b"@drop_r";
    if is_byte_buffer(&*c, ty) { append(&mut *c, destination, &buffer); }
    else if is_file(&*c, ty) { append(&mut *c, destination, &file); }
    else {
        append(&mut *c, destination, &record);
        number(&mut *c, destination, record_index(ty));
    }
    return;
}

pub fn drop_owner(c: &mut Compiler, ty: i32, slot_id: i32) -> () {
    if !needs_drop(&*c, ty) { return; }
    let invocation = b"  call void ";
    let slot_prefix = b"(ptr %s";
    body_text(&mut *c, &invocation); drop_callee(&mut *c, 2, ty);
    body_text(&mut *c, &slot_prefix); number(&mut *c, 2, slot_id); call_end(&mut *c);
    return;
}

pub fn byte_buffer_operation(c: &mut Compiler, operation: i32, buffer: Value,
    size: Value, fill: Value, view: Value) -> Value {
    if operation != 12 {
        return byte_buffer_scalar_operation(&mut *c, operation, buffer, size, fill, view);
    }
    let lookup = b" = call i64 @__oxid_scalar_bytebuf_allocation_id(ptr ";
    let value_id = fresh(&mut *c);
    value_name(&mut *c, value_id); body_text(&mut *c, &lookup);
    body_operand(&mut *c, buffer); call_end(&mut *c);
    return Value { ty: 5, id: value_id };
}

fn byte_buffer_scalar_operation(c: &mut Compiler, operation: i32, buffer: Value,
    size: Value, fill: Value, view: Value) -> Value {
    if operation == 10 {
        let ty = record_type(c.byte_buffer);
        let moved = load_element(&mut *c, buffer.id, ty);
        store_element(&mut *c, buffer.id, Value { ty: ty, id: -1 });
        return moved;
    }
    let invocation = b" = call i32 @__oxid_scalar_bytebuf_operation(i32 ";
    let ptr = b", ptr ";
    let zero = b"0";
    let empty = b"null, i32 0";
    let mut base = Value { ty: 0, id: -1 };
    let mut count = Value { ty: 0, id: -1 };
    if operation == 5 {
        base = extract_field(&mut *c, view, 0, 0);
        count = extract_field(&mut *c, view, 1, 1);
    }
    let mut wide_fill = Value { ty: 0, id: -1 };
    if fill.ty == 4 { wide_fill = widen(&mut *c, fill, 1); }
    let id = fresh(&mut *c);
    value_name(&mut *c, id); body_text(&mut *c, &invocation);
    number(&mut *c, 2, operation); body_text(&mut *c, &ptr); body_operand(&mut *c, buffer);
    i32_separator(&mut *c);
    if size.ty == 1 { body_operand(&mut *c, size); } else { body_text(&mut *c, &zero); }
    i32_separator(&mut *c);
    if wide_fill.ty == 1 { body_operand(&mut *c, wide_fill); } else { body_text(&mut *c, &zero); }
    body_text(&mut *c, &ptr);
    if operation == 5 {
        body_operand(&mut *c, base); i32_separator(&mut *c); body_operand(&mut *c, count);
    } else { body_text(&mut *c, &empty); }
    call_end(&mut *c);
    let score = Value { ty: 1, id: id };
    if operation == 1 || operation == 2 { return score; }
    if operation == 7 { return Value { ty: 3, id: -1 }; }
    let aggregate = Value { ty: record_type(c.growth_status), id: -1 };
    return insert_field(&mut *c, aggregate, score, 0);
}

pub fn record_field_address(c: &mut Compiler, binding: Binding, field: i32) -> i32 {
    let borrowed = is_record_reference(binding.ty);
    let mut base = binding.slot;
    if borrowed {
        let address = load(&mut *c, binding.slot, binding.ty);
        base = address.id;
    }
    return field_address(&mut *c, record_value_type(binding.ty), base, !borrowed, field);
}

pub fn field_address(c: &mut Compiler, record: i32, base: i32, local_slot: bool, field: i32) -> i32 {
    let address = b" = getelementptr inbounds ";
    let pointer_prefix = b", ptr %v";
    let ordinal = b", i32 0, i32 ";
    let pointer = fresh(&mut *c);
    value_name(&mut *c, pointer); body_text(&mut *c, &address);
    body_type(&mut *c, record);
    if local_slot { slot_separator(&mut *c); }
    else { body_text(&mut *c, &pointer_prefix); }
    number(&mut *c, 2, base); body_text(&mut *c, &ordinal);
    number(&mut *c, 2, field); line_end(&mut *c);
    return pointer;
}

pub fn borrow_array_field(c: &mut Compiler, pointer: i32, array: i32, ty: i32) -> Value {
    let count = array_count(array);
    let length = constant(&mut *c, 1, count.to_i64());
    return slice_value(&mut *c, ty, length, pointer, false);
}

pub fn enum_switch(c: &mut Compiler, tag: Value, labels: &Vec<i32>, invalid: i32) -> () {
    let head = b"  switch i32 ";
    let target = b", label %b";
    let start = b" [\n";
    let entry = b"    i32 ";
    let end = b"  ]\n";
    body_text(&mut *c, &head);
    body_operand(&mut *c, tag);
    body_text(&mut *c, &target); number(&mut *c, 2, invalid);
    body_text(&mut *c, &start);
    for index in 0..vector_len(&*labels) {
        body_text(&mut *c, &entry); number(&mut *c, 2, index);
        body_text(&mut *c, &target); number(&mut *c, 2, labels[index]);
        line_end(&mut *c);
    }
    body_text(&mut *c, &end);
    c.terminated = true;
    return;
}
pub fn negate_bool(c: &mut Compiler, value: Value) -> Value {
    let literal_bytes_1 = b" = xor i1 ";
    let literal_bytes_2 = b", true\n";

    let id = fresh(&mut *c);
    value_name(&mut *c, id);
    body_text(&mut *c, &literal_bytes_1); body_operand(&mut *c, value); body_text(&mut *c, &literal_bytes_2);
    return Value { ty: 2, id: id };
}
// Keep exact bit patterns in slots, parameters, vectors and return values.
// Only arithmetic and conversions reinterpret those bits as LLVM floats.
fn float_type(c: &mut Compiler, ty: i32) -> () {
    let single = b"float";
    let double = b"double";
    if ty == 12 { body_text(&mut *c, &single); }
    else { body_text(&mut *c, &double); }
    return;
}

fn as_float(c: &mut Compiler, value: Value) -> Value {
    let start = b" = bitcast ";
    let to = b" to ";
    let id = fresh(&mut *c);
    value_name(&mut *c, id);
    body_text(&mut *c, &start); body_type(&mut *c, value.ty);
    body_space(&mut *c); body_operand(&mut *c, value);
    body_text(&mut *c, &to); float_type(&mut *c, value.ty);
    line_end(&mut *c);
    return Value { ty: value.ty, id: id };
}

fn float_bits(c: &mut Compiler, raw: Value, canonical: bool) -> Value {
    let start = b" = bitcast ";
    let to = b" to ";
    let id = fresh(&mut *c);
    value_name(&mut *c, id);
    body_text(&mut *c, &start); float_type(&mut *c, raw.ty);
    body_space(&mut *c); body_operand(&mut *c, raw);
    body_text(&mut *c, &to); body_type(&mut *c, raw.ty); line_end(&mut *c);
    let bits = Value { ty: raw.ty, id: id };
    if !canonical { return bits; }

    let check = b" = fcmp uno ";
    let condition = b" = select i1 ";
    let single = b", i32 2143289344, i32 ";
    let double = b", i64 9221120237041090560, i64 ";
    let test = fresh(&mut *c);
    value_name(&mut *c, test); body_text(&mut *c, &check);
    float_type(&mut *c, raw.ty); body_space(&mut *c);
    body_operand(&mut *c, raw); body_comma(&mut *c);
    body_operand(&mut *c, raw); line_end(&mut *c);
    let result = fresh(&mut *c);
    value_name(&mut *c, result); body_text(&mut *c, &condition);
    body_operand(&mut *c, Value { ty: 2, id: test });
    if raw.ty == 12 { body_text(&mut *c, &single); }
    else { body_text(&mut *c, &double); }
    body_operand(&mut *c, bits); line_end(&mut *c);
    return Value { ty: raw.ty, id: result };
}

pub fn float_negate(c: &mut Compiler, value: Value) -> Value {
    let single = b" = xor i32 -2147483648, ";
    let double = b" = xor i64 -9223372036854775808, ";
    let id = fresh(&mut *c);
    value_name(&mut *c, id);
    if value.ty == 12 { body_text(&mut *c, &single); }
    else { body_text(&mut *c, &double); }
    body_operand(&mut *c, value); line_end(&mut *c);
    return Value { ty: value.ty, id: id };
}

pub fn float_cast(c: &mut Compiler, value: Value, target: i32, signed: bool) -> Value {
    if value.ty == target { return value; }
    let floating = value.ty == 12 || value.ty == 13;
    let mut input = value;
    if floating { input = as_float(&mut *c, value); }
    let id = fresh(&mut *c);
    value_name(&mut *c, id);
    if floating {
        let widen_op = b" = fpext ";
        let narrow_op = b" = fptrunc ";
        if target == 13 { body_text(&mut *c, &widen_op); }
        else { body_text(&mut *c, &narrow_op); }
        float_type(&mut *c, input.ty);
    } else {
        let from_signed = b" = sitofp ";
        let from_unsigned = b" = uitofp ";
        if signed { body_text(&mut *c, &from_signed); }
        else { body_text(&mut *c, &from_unsigned); }
        body_type(&mut *c, input.ty);
    }
    let to = b" to ";
    body_space(&mut *c); body_operand(&mut *c, input); body_text(&mut *c, &to);
    float_type(&mut *c, target); line_end(&mut *c);
    return float_bits(&mut *c, Value { ty: target, id: id }, floating);
}

pub fn float_root(c: &mut Compiler, value: Value) -> Value {
    let single = b" = call float @llvm.sqrt.f32(float ";
    let double = b" = call double @llvm.sqrt.f64(double ";
    let input = as_float(&mut *c, value);
    let id = fresh(&mut *c);
    value_name(&mut *c, id);
    if value.ty == 12 { body_text(&mut *c, &single); }
    else { body_text(&mut *c, &double); }
    body_operand(&mut *c, input); call_end(&mut *c);
    return float_bits(&mut *c, Value { ty: value.ty, id: id }, true);
}

pub fn float_operation(c: &mut Compiler, op: i32, left: Value, right: Value) -> Value {
    let a = as_float(&mut *c, left);
    let b = as_float(&mut *c, right);
    let id = fresh(&mut *c);
    value_name(&mut *c, id);
    if op == 29 { let add = b" = fadd "; body_text(&mut *c, &add); }
    if op == 30 { let sub = b" = fsub "; body_text(&mut *c, &sub); }
    if op == 31 { let mul = b" = fmul "; body_text(&mut *c, &mul); }
    if op == 32 { let div = b" = fdiv "; body_text(&mut *c, &div); }
    if op == 33 { let rem = b" = frem "; body_text(&mut *c, &rem); }
    if op == 35 { let eq = b" = fcmp oeq "; body_text(&mut *c, &eq); }
    if op == 36 { let ne = b" = fcmp une "; body_text(&mut *c, &ne); }
    if op == 37 { let lt = b" = fcmp olt "; body_text(&mut *c, &lt); }
    if op == 38 { let le = b" = fcmp ole "; body_text(&mut *c, &le); }
    if op == 39 { let gt = b" = fcmp ogt "; body_text(&mut *c, &gt); }
    if op == 40 { let ge = b" = fcmp oge "; body_text(&mut *c, &ge); }
    float_type(&mut *c, left.ty); body_space(&mut *c);
    body_operand(&mut *c, a); body_comma(&mut *c); body_operand(&mut *c, b);
    line_end(&mut *c);
    if op >= 35 { return Value { ty: 2, id: id }; }
    return float_bits(&mut *c, Value { ty: left.ty, id: id }, true);
}

fn wide_binary(c: &mut Compiler, op: i32, left: Value, right: Value) -> Value {
    let literal_bytes_1 = b" = ";
    let call_prefix = b"call ";
    let open = b"(";
    let literal_bytes_11 = b"icmp ";
    let literal_bytes_12 = b"eq ";
    let literal_bytes_13 = b"ne ";
    let literal_bytes_14 = b"lt ";
    let literal_bytes_15 = b"le ";
    let literal_bytes_16 = b"gt ";
    let literal_bytes_17 = b"ge ";

    let id = fresh(&mut *c);
    value_name(&mut *c, id); body_text(&mut *c, &literal_bytes_1);
    if op >= 29 && op <= 33 {
        body_text(&mut *c, &call_prefix);
        body_type(&mut *c, left.ty); body_space(&mut *c);
        integer_symbol(&mut *c, 2, op, left.ty); body_text(&mut *c, &open);
        body_type(&mut *c, left.ty); body_space(&mut *c); body_operand(&mut *c, left);
        body_comma(&mut *c);
        body_type(&mut *c, left.ty); body_space(&mut *c); body_operand(&mut *c, right);
        call_end(&mut *c);
        return Value { ty: left.ty, id: id };
    }
    body_text(&mut *c, &literal_bytes_11);
    if op == 35 { body_text(&mut *c, &literal_bytes_12); }
    if op == 36 { body_text(&mut *c, &literal_bytes_13); }
    if op >= 37 && op <= 40 {
        let signed = b"s";
        let unsigned = b"u";
        if left.ty == 8 || left.ty == 11 { body_text(&mut *c, &unsigned); }
        else { body_text(&mut *c, &signed); }
    }
    if op == 37 { body_text(&mut *c, &literal_bytes_14); }
    if op == 38 { body_text(&mut *c, &literal_bytes_15); }
    if op == 39 { body_text(&mut *c, &literal_bytes_16); }
    if op == 40 { body_text(&mut *c, &literal_bytes_17); }
    body_type(&mut *c, left.ty); body_space(&mut *c); body_operand(&mut *c, left);
    body_comma(&mut *c); body_operand(&mut *c, right); line_end(&mut *c);
    return Value { ty: 2, id: id };
}
pub fn widen(c: &mut Compiler, value: Value, ty: i32) -> Value {
    let unsigned = b" = zext ";
    let signed = b" = sext ";
    let to = b" to ";
    let id = fresh(&mut *c);
    value_name(&mut *c, id);
    if value.ty == 2 || value.ty == 4 || value.ty == 7 || value.ty == 11 { body_text(&mut *c, &unsigned); }
    else { body_text(&mut *c, &signed); }
    body_type(&mut *c, value.ty); body_space(&mut *c);
    body_operand(&mut *c, value); body_text(&mut *c, &to);
    body_type(&mut *c, ty); line_end(&mut *c);
    return Value { ty: ty, id: id };
}
pub fn check_long_sign(c: &mut Compiler, value: Value, ty: i32) -> Value {
    let check = b"  call void @ox_check_sign(i64 ";
    let to_long = b", ptr @long_conversion)\n";
    let to_ulong = b", ptr @ulong_conversion)\n";
    body_text(&mut *c, &check); body_operand(&mut *c, value);
    if ty == 8 { body_text(&mut *c, &to_ulong); }
    else { body_text(&mut *c, &to_long); }
    return Value { ty: ty, id: value.id };
}
pub fn narrow_long(c: &mut Compiler, value: Value, ty: i32) -> Value {
    let call_prefix = b" = call ";
    let helper = b" @ox_from_long_";
    let arg = b"(i64 ";
    let id = fresh(&mut *c);
    value_name(&mut *c, id);
    body_text(&mut *c, &call_prefix); body_type(&mut *c, ty);
    if value.ty == 8 && ty == 1 {
        let unsigned = b" @ox_ulong_int";
        body_text(&mut *c, &unsigned);
    } else {
        body_text(&mut *c, &helper); body_type(&mut *c, ty);
    }
    body_text(&mut *c, &arg); body_operand(&mut *c, value); call_end(&mut *c);
    return Value { ty: ty, id: id };
}

// Check the full source word before reducing its width. A u64 with its
// high bit set is negative as an i64, so its lower bound must be zero.
pub fn narrow_small(c: &mut Compiler, value: Value, target: i32) -> Value {
    let check = b"  call void @ox_check_small(i64 ";
    let arg = b", i64 ";
    let byte_error = b", ptr @i8_conversion, i64 27)\n";
    let short_error = b", ptr @i16_conversion, i64 28)\n";
    let unsigned_error = b", ptr @u16_conversion, i64 28)\n";
    let truncate = b" = trunc i64 ";
    let to = b" to ";
    let mut low = 0;
    let mut high = 65535;
    if target == 9 { low = -128; high = 127; }
    if target == 10 { low = -32768; high = 32767; }
    if value.ty == 8 { low = 0; }
    body_text(&mut *c, &check); body_operand(&mut *c, value);
    body_text(&mut *c, &arg); number(&mut *c, 2, low);
    body_text(&mut *c, &arg); number(&mut *c, 2, high);
    if target == 9 { body_text(&mut *c, &byte_error); }
    if target == 10 { body_text(&mut *c, &short_error); }
    if target == 11 { body_text(&mut *c, &unsigned_error); }
    let id = fresh(&mut *c);
    value_name(&mut *c, id); body_text(&mut *c, &truncate); body_operand(&mut *c, value);
    body_text(&mut *c, &to); body_type(&mut *c, target); line_end(&mut *c);
    return Value { ty: target, id: id };
}

pub fn narrow_byte(c: &mut Compiler, value: Value, arithmetic: bool) -> Value {
    let prefix = b"  %v";
    let call_prefix = b" = call i8 @ox_byte(i32 ";
    let overflow = b", ptr @ov, i64 17)\n";
    let conversion = b", ptr @byte_conversion, i64 29)\n";
    let id = fresh(&mut *c);
    body_text(&mut *c, &prefix);
    number(&mut *c, 2, id);
    body_text(&mut *c, &call_prefix);
    body_operand(&mut *c, value);
    if arithmetic { body_text(&mut *c, &overflow); }
    else { body_text(&mut *c, &conversion); }
    return Value { ty: 4, id: id };
}

fn byte_binary(c: &mut Compiler, op: i32, left: Value, right: Value) -> Value {
    // Widening preserves unsigned comparisons and fits every byte product in i32.
    let a = widen(&mut *c, left, 1);
    let b = widen(&mut *c, right, 1);
    let value = wide_binary(&mut *c, op, a, b);
    if op <= 33 { return narrow_byte(&mut *c, value, true); }
    return value;
}

pub fn narrow_unsigned(c: &mut Compiler, value: Value, arithmetic: bool) -> Value {
    let call_prefix = b" = call i32 @ox_unsigned(i64 ";
    let overflow = b", ptr @ov, i64 17)\n";
    let conversion = b", ptr @unsigned_conversion, i64 28)\n";
    let id = fresh(&mut *c);
    value_name(&mut *c, id);
    body_text(&mut *c, &call_prefix); body_operand(&mut *c, value);
    if arithmetic { body_text(&mut *c, &overflow); }
    else { body_text(&mut *c, &conversion); }
    return Value { ty: 7, id: id };
}

pub fn checked_character(c: &mut Compiler, value: Value) -> Value {
    let call_prefix = b" = call i32 @ox_character(i64 ";
    let id = fresh(&mut *c);
    value_name(&mut *c, id);
    body_text(&mut *c, &call_prefix); body_operand(&mut *c, value);
    call_end(&mut *c);
    return Value { ty: 6, id: id };
}

fn bitwise(c: &mut Compiler, op: i32, left: Value, right: Value) -> Value {
    let assign = b" = ";
    let and_instruction = b"and ";
    let or_instruction = b"or ";
    let xor_instruction = b"xor ";
    let left_shift = b"shl ";
    let signed_right_shift = b"ashr ";
    let unsigned_right_shift = b"lshr ";
    let id = fresh(&mut *c);
    value_name(&mut *c, id); body_text(&mut *c, &assign);
    if op == 65 { body_text(&mut *c, &and_instruction); }
    if op == 66 { body_text(&mut *c, &or_instruction); }
    if op == 67 { body_text(&mut *c, &xor_instruction); }
    if op == 69 { body_text(&mut *c, &left_shift); }
    if op == 70 {
        if left.ty == 1 || left.ty == 5 || left.ty == 9 || left.ty == 10 { body_text(&mut *c, &signed_right_shift); }
        else { body_text(&mut *c, &unsigned_right_shift); }
    }
    body_type(&mut *c, left.ty);
    body_space(&mut *c); body_operand(&mut *c, left);
    body_comma(&mut *c); body_operand(&mut *c, right);
    line_end(&mut *c);
    return Value { ty: left.ty, id: id };
}

pub fn shift(c: &mut Compiler, op: i32, left: Value, right: Value) -> Value {
    let guard = b"  call void @ox_check_shift(i64 ";
    let width_arg = b", i64 ";
    let truncation = b" = trunc i64 ";
    let to = b" to ";
    let mut width = 32;
    if left.ty == 4 || left.ty == 9 { width = 8; }
    if left.ty == 10 || left.ty == 11 { width = 16; }
    if left.ty == 5 || left.ty == 8 { width = 64; }
    let mut count = right;
    if right.ty != 5 && right.ty != 8 { count = widen(&mut *c, right, 5); }
    body_text(&mut *c, &guard); body_operand(&mut *c, count);
    body_text(&mut *c, &width_arg); number(&mut *c, 2, width); call_end(&mut *c);
    if left.ty != 5 && left.ty != 8 {
        // The guard checks the full count before truncation for LLVM's operand type.
        let narrowed = fresh(&mut *c);
        value_name(&mut *c, narrowed);
        body_text(&mut *c, &truncation); body_operand(&mut *c, count);
        body_text(&mut *c, &to); body_type(&mut *c, left.ty); line_end(&mut *c);
        count = Value { ty: left.ty, id: narrowed };
    }
    return bitwise(&mut *c, op, left, count);
}

pub fn binary(c: &mut Compiler, op: i32, left: Value, right: Value) -> Value {
    if op >= 65 && op <= 67 { return bitwise(&mut *c, op, left, right); }
    if left.ty == 4 { return byte_binary(&mut *c, op, left, right); }
    if left.ty == 7 {
        let a = widen(&mut *c, left, 5);
        let b = widen(&mut *c, right, 5);
        let value = wide_binary(&mut *c, op, a, b);
        if op <= 33 { return narrow_unsigned(&mut *c, value, true); }
        return value;
    }
    return wide_binary(&mut *c, op, left, right);
}

pub fn call(c: &mut Compiler, function: i32, args: &[Value], result: i32) -> Value {
    let literal_bytes_0 = b"  ";
    let literal_bytes_1 = b"%v";
    let literal_bytes_2 = b" = ";
    let literal_bytes_3 = b"call ";
    let literal_bytes_4 = b" @f";
    let literal_bytes_5 = b"(i32 %next_depth";

    let mut id = -1;
    body_text(&mut *c, &literal_bytes_0);
    if result != 3 {
        id = fresh(&mut *c); body_text(&mut *c, &literal_bytes_1); number(&mut *c, 2, id); body_text(&mut *c, &literal_bytes_2);
    }
    body_text(&mut *c, &literal_bytes_3); write_type(&mut *c, 2, result, true);
    body_text(&mut *c, &literal_bytes_4); number(&mut *c, 2, function); body_text(&mut *c, &literal_bytes_5);
    let mut i = 0;
    while i < args.len() {
        body_comma(&mut *c);
        let value = args[i];
        body_type(&mut *c, value.ty); body_space(&mut *c); body_operand(&mut *c, value);
        i = i + 1;
    }
    call_end(&mut *c);
    return Value { ty: result, id: id };
}
pub fn returned(c: &mut Compiler, value: Value) -> () {
    let literal_bytes_0 = b"  ret ";

    body_text(&mut *c, &literal_bytes_0); write_type(&mut *c, 2, value.ty, true);
    if value.ty != 3 { body_space(&mut *c); body_operand(&mut *c, value); }
    line_end(&mut *c); c.terminated = true; c.live = false;
    return;
}
fn emit_depth_guard(c: &mut Compiler) -> () {
    // The 128-function declaration limit also bounds every acyclic call path.
    let test = b"  %depth_ok = icmp ult i32 %depth, 128\n  br i1 %depth_ok, label %start, label %depth_error\n";
    let exceeded = b"depth_error:\n  call void @__oxid_overflow(ptr @depth_error_text, i64 26)\n  unreachable\n";
    let admitted = b"start:\n  %next_depth = add nuw nsw i32 %depth, 1\n";
    module_text(&mut *c, &test);
    module_text(&mut *c, &exceeded);
    module_text(&mut *c, &admitted);
    return;
}

pub fn finish_function(c: &mut Compiler, function: i32) -> () {
    let literal_bytes_0 = b"define internal ";
    let literal_bytes_1 = b" @f";
    let literal_bytes_2 = b"(i32 %depth";
    let literal_bytes_3 = b", ";
    let literal_bytes_4 = b" %a";
    let literal_bytes_5 = b") {\nentry:\n";
    let literal_bytes_6 = b"}\n";

    let f = c.functions[function];
    module_text(&mut *c, &literal_bytes_0); write_type(&mut *c, 0, f.result, true);
    module_text(&mut *c, &literal_bytes_1); number(&mut *c, 0, function); module_text(&mut *c, &literal_bytes_2);
    let mut i = 0;
    while i < f.count {
        module_text(&mut *c, &literal_bytes_3);
        let p = c.params[f.params + i];
        module_type(&mut *c, p.ty); module_text(&mut *c, &literal_bytes_4); number(&mut *c, 0, i);
        i = i + 1;
    }
    module_text(&mut *c, &literal_bytes_5);
    let slots = take(&mut *c.slots);
    let body = take(&mut *c.body);
    // Entry-block slots have one fixed stack layout, including at -O0.
    module_text(&mut *c, &slots);
    emit_depth_guard(&mut *c);
    module_text(&mut *c, &body); module_text(&mut *c, &literal_bytes_6);
    return;
}
fn preamble_macos(c: &mut Compiler) -> () {
    if c.target == 3 {
        let text = b"; Oxid scalar compiler 1\ntarget triple = \"arm64-apple-macosx11.0.0\"\n";
        module_text(&mut *c, &text);
        return;
    }
    let text = b"; Oxid scalar compiler 1\ntarget triple = \"x86_64-apple-macosx11.0.0\"\n";
    module_text(&mut *c, &text);
    return;
}
fn target_header(c: &mut Compiler) -> () {
    if c.target >= 2 { preamble_macos(&mut *c); return; }
    if c.target == 1 {
        let text = b"; Oxid scalar compiler 1\ntarget triple = \"aarch64-unknown-linux-gnu\"\n";
        module_text(&mut *c, &text);
        return;
    }
    let text = b"; Oxid scalar compiler 1\ntarget triple = \"x86_64-unknown-linux-gnu\"\n";
    module_text(&mut *c, &text);
    return;
}
fn scalar_declarations(c: &mut Compiler) -> () {
    let output = b"declare i32 @__oxid_print_i32(i32)\ndeclare i32 @__oxid_print_bool(i32)\ndeclare i32 @__oxid_print_unit()\n";
    let trap = b"declare void @__oxid_overflow(ptr, i64) noreturn\n";
    let errors = b"@ov = private constant [17 x i8] c\"integer overflow\\0A\"\n@dz = private constant [17 x i8] c\"division by zero\\0A\"\n";
    module_text(&mut *c, &output); module_text(&mut *c, &trap); module_text(&mut *c, &errors);
    return;
}
fn integer_op(c: &mut Compiler, destination: i32, op: i32) -> () {
    let add = b"add";
    let sub = b"sub";
    let mul = b"mul";
    let div = b"div";
    let rem = b"rem";
    if op == 29 { append(&mut *c, destination, &add); }
    if op == 30 { append(&mut *c, destination, &sub); }
    if op == 31 { append(&mut *c, destination, &mul); }
    if op == 32 { append(&mut *c, destination, &div); }
    if op == 33 { append(&mut *c, destination, &rem); }
    return;
}
fn integer_symbol(c: &mut Compiler, destination: i32, op: i32, ty: i32) -> () {
    let prefix = b"@ox_";
    let underscore = b"_";
    let unsigned = b"u";
    append(&mut *c, destination, &prefix);
    if ty == 8 || ty == 11 { append(&mut *c, destination, &unsigned); }
    integer_op(&mut *c, destination, op);
    append(&mut *c, destination, &underscore); write_type(&mut *c, destination, ty, false);
    return;
}
fn overflow_tuple(c: &mut Compiler, ty: i32) -> () {
    let open = b"{";
    let close = b", i1} ";
    module_text(&mut *c, &open); module_type(&mut *c, ty); module_text(&mut *c, &close);
    return;
}
fn intrinsic_name(c: &mut Compiler, op: i32, ty: i32) -> () {
    let prefix = b"@llvm.s";
    let suffix = b".with.overflow.";
    let unsigned = b"@llvm.u";
    if ty == 8 || ty == 11 { module_text(&mut *c, &unsigned); }
    else { module_text(&mut *c, &prefix); }
    integer_op(&mut *c, 0, op);
    module_text(&mut *c, &suffix); module_type(&mut *c, ty);
    return;
}
fn integer_header(c: &mut Compiler, op: i32, ty: i32) -> () {
    let define = b"define internal ";
    let space = b" ";
    let open = b"(";
    let a = b" %a, ";
    let b = b" %b) {\nentry:\n";
    module_text(&mut *c, &define); module_type(&mut *c, ty); module_text(&mut *c, &space);
    integer_symbol(&mut *c, 0, op, ty); module_text(&mut *c, &open);
    module_type(&mut *c, ty); module_text(&mut *c, &a);
    module_type(&mut *c, ty); module_text(&mut *c, &b);
    return;
}
fn declare_intrinsic(c: &mut Compiler, op: i32, ty: i32) -> () {
    let declare = b"declare ";
    let open = b"(";
    let comma = b", ";
    let end = b")\n";
    module_text(&mut *c, &declare); overflow_tuple(&mut *c, ty); intrinsic_name(&mut *c, op, ty);
    module_text(&mut *c, &open); module_type(&mut *c, ty); module_text(&mut *c, &comma);
    module_type(&mut *c, ty); module_text(&mut *c, &end);
    return;
}
fn call_intrinsic(c: &mut Compiler, op: i32, ty: i32) -> () {
    let pair = b"  %p = call ";
    let open = b"(";
    let first = b" %a, ";
    let second = b" %b)\n  %bad = extractvalue ";
    module_text(&mut *c, &pair); overflow_tuple(&mut *c, ty); intrinsic_name(&mut *c, op, ty);
    module_text(&mut *c, &open); module_type(&mut *c, ty); module_text(&mut *c, &first);
    module_type(&mut *c, ty); module_text(&mut *c, &second); overflow_tuple(&mut *c, ty);
    return;
}
fn integer_arithmetic(c: &mut Compiler, op: i32, ty: i32) -> () {
    let test = b"%p, 1\n  br i1 %bad, label %error, label %ok\nerror:\n";
    let error = b"  call void @__oxid_overflow(ptr @ov, i64 17)\n  unreachable\nok:\n  %v = extractvalue ";
    let return_value = b"%p, 0\n  ret ";
    let end = b" %v\n}\n";
    declare_intrinsic(&mut *c, op, ty);
    integer_header(&mut *c, op, ty);
    call_intrinsic(&mut *c, op, ty);
    module_text(&mut *c, &test); module_text(&mut *c, &error); overflow_tuple(&mut *c, ty);
    module_text(&mut *c, &return_value); module_type(&mut *c, ty); module_text(&mut *c, &end);
    return;
}
fn reject_division_zero(c: &mut Compiler, ty: i32) -> () {
    let zero = b"  %zero = icmp eq ";
    let on_zero = b" %b, 0\n  br i1 %zero, label %zero_error, label %check\nzero_error:\n";
    let error = b"  call void @__oxid_overflow(ptr @dz, i64 17)\n  unreachable\ncheck:\n";
    module_text(&mut *c, &zero); module_type(&mut *c, ty); module_text(&mut *c, &on_zero);
    module_text(&mut *c, &error);
    return;
}
fn reject_division_overflow(c: &mut Compiler, ty: i32) -> () {
    let minimum = b"  %min = icmp eq ";
    let min_int = b" %a, -2147483648\n";
    let min_long = b" %a, -9223372036854775808\n";
    let negative = b"  %negative = icmp eq ";
    let test = b" %b, -1\n  %bad = and i1 %min, %negative\n  br i1 %bad, label %error, label %ok\nerror:\n";
    module_text(&mut *c, &minimum); module_type(&mut *c, ty);
    if ty == 1 { module_text(&mut *c, &min_int); }
    if ty == 5 { module_text(&mut *c, &min_long); }
    if ty == 9 { let byte_min = b" %a, -128\n"; module_text(&mut *c, &byte_min); }
    if ty == 10 { let short_min = b" %a, -32768\n"; module_text(&mut *c, &short_min); }
    module_text(&mut *c, &negative); module_type(&mut *c, ty); module_text(&mut *c, &test);
    return;
}
fn integer_division(c: &mut Compiler, op: i32, ty: i32) -> () {
    let overflow = b"  call void @__oxid_overflow(ptr @ov, i64 17)\n  unreachable\nok:\n  %v = s";
    let space = b" ";
    let operands = b" %a, %b\n  ret ";
    let end = b" %v\n}\n";
    integer_header(&mut *c, op, ty);
    reject_division_zero(&mut *c, ty);
    if ty == 8 || ty == 11 {
        let unsigned = b"  %v = u";
        module_text(&mut *c, &unsigned);
    } else {
        reject_division_overflow(&mut *c, ty);
        module_text(&mut *c, &overflow);
    }
    integer_op(&mut *c, 0, op); module_text(&mut *c, &space);
    module_type(&mut *c, ty); module_text(&mut *c, &operands);
    module_type(&mut *c, ty); module_text(&mut *c, &end);
    return;
}
fn long_conversion_check(c: &mut Compiler, ty: i32) -> () {
    let define = b"define internal ";
    let helper = b" @ox_from_long_";
    let truncate = b"(i64 %value) {\nentry:\n  %part = trunc i64 %value to ";
    let sign_extend = b"\n  %round = sext ";
    let zero_extend = b"\n  %round = zext ";
    let round = b" %part to i64\n  %fits = icmp eq i64 %round, %value\n";
    module_text(&mut *c, &define); module_type(&mut *c, ty);
    module_text(&mut *c, &helper); module_type(&mut *c, ty);
    module_text(&mut *c, &truncate); module_type(&mut *c, ty);
    if ty == 4 { module_text(&mut *c, &zero_extend); } else { module_text(&mut *c, &sign_extend); }
    module_type(&mut *c, ty); module_text(&mut *c, &round);
    return;
}
fn long_conversion(c: &mut Compiler, ty: i32) -> () {
    let test = b"  br i1 %fits, label %ok, label %bad\nbad:\n  call void @__oxid_overflow(";
    let int_error = b"ptr @int_conversion, i64 28)\n";
    let byte_error = b"ptr @byte_conversion, i64 29)\n";
    let tail = b"  unreachable\nok:\n  ret ";
    let return_value = b" %part\n}\n";
    long_conversion_check(&mut *c, ty);
    module_text(&mut *c, &test);
    if ty == 4 { module_text(&mut *c, &byte_error); } else { module_text(&mut *c, &int_error); }
    module_text(&mut *c, &tail); module_type(&mut *c, ty); module_text(&mut *c, &return_value);
    return;
}
fn byte_conversion_check(c: &mut Compiler) -> () {
    let message = b"@byte_conversion = private constant [29 x i8] c\"byte conversion out of range\\0A\"\n";
    let signature = b"define internal i8 @ox_byte(i32 %value, ptr %error, i64 %length) {\nentry:\n";
    let check = b"  %fits = icmp ule i32 %value, 255\n  br i1 %fits, label %ok, label %bad\n";
    module_text(&mut *c, &message);
    module_text(&mut *c, &signature);
    module_text(&mut *c, &check);
    return;
}

fn byte_conversion_paths(c: &mut Compiler) -> () {
    let bad = b"bad:\n  call void @__oxid_overflow(ptr %error, i64 %length)\n  unreachable\n";
    let good = b"ok:\n  %byte = trunc i32 %value to i8\n  ret i8 %byte\n}\n";
    module_text(&mut *c, &bad);
    module_text(&mut *c, &good);
    return;
}

fn array_preamble(c: &mut Compiler) -> () {
    let bound = b"@index_error = private constant [26 x i8] c\"array index out of bounds\\0A\"\n";
    module_text(&mut *c, &bound);
    byte_literals(&mut *c);
    return;
}
fn record_preamble(c: &mut Compiler) -> () {
    let prefix = b"%r";
    let declaration = b" = type { ";
    let comma = b", ";
    let end = b" }\n";
    let mut index = 0;
    while index < vector_len(&*c.records) && c.error == 0 {
        let row = c.records[index];
        if row.cells > 4096 { c.error = 68; return; }
        module_text(&mut *c, &prefix); number(&mut *c, 0, index);
        module_text(&mut *c, &declaration);
        if index == c.byte_buffer || index == c.file_owner || row.vector_element != 0 {
            let buffer = b"i64, i32, i32";
            let file = b"i64, i64";
            if index == c.file_owner { module_text(&mut *c, &file); }
            else { module_text(&mut *c, &buffer); }
            module_text(&mut *c, &end);
            index = index + 1;
            continue;
        }
        if row.tagged {
            let tag = b"i32, ";
            module_text(&mut *c, &tag);
        }
        if row.field_count == 0 {
            let empty = b"i8";
            module_text(&mut *c, &empty);
        }
        let mut field = 0;
        while field < row.field_count {
            if field > 0 { module_text(&mut *c, &comma); }
            let element = c.fields[row.first_field + field];
            module_type(&mut *c, element.ty);
            field = field + 1;
        }
        module_text(&mut *c, &end);
        index = index + 1;
    }
    return;
}
fn drop_record_field(c: &mut Compiler, ty: i32, tag: i32, field: i32, field_type: i32) -> () {
    let prefix = b"  %field";
    let address = b" = getelementptr inbounds ";
    let position = b", ptr %owner, i32 0, i32 ";
    let invocation = b"\n  call void ";
    let parameter = b"(ptr %field";
    let end = b")\n";
    module_text(&mut *c, &prefix); number(&mut *c, 0, tag); module_text(&mut *c, &address);
    module_type(&mut *c, ty); module_text(&mut *c, &position);
    number(&mut *c, 0, field); module_text(&mut *c, &invocation);
    drop_callee(&mut *c, 0, field_type); module_text(&mut *c, &parameter);
    number(&mut *c, 0, tag); module_text(&mut *c, &end);
    return;
}

fn drop_variant_switch(c: &mut Compiler, row: Record) -> () {
    let head = b"  %tag = load i32, ptr %owner\n  switch i32 %tag, label %done [\n";
    let entry = b"    i32 ";
    let target = b", label %variant";
    let line = b"\n";
    let end = b"  ]\n";
    module_text(&mut *c, &head);
    for index in 0..row.field_count {
        let field = c.fields[row.first_field + index];
        if needs_drop(&*c, field.ty) {
            module_text(&mut *c, &entry); number(&mut *c, 0, index); module_text(&mut *c, &target);
            number(&mut *c, 0, index); module_text(&mut *c, &line);
        }
    }
    module_text(&mut *c, &end);
    return;
}

fn drop_record_body(c: &mut Compiler, ty: i32, row: Record) -> () {
    let label_name = b"variant";
    let start = b":\n";
    let done = b"  br label %done\n";
    let exit_label = b"done:\n";
    if row.tagged {
        drop_variant_switch(&mut *c, row);
        for index in 0..row.field_count {
            let field = c.fields[row.first_field + index];
            if needs_drop(&*c, field.ty) {
                module_text(&mut *c, &label_name); number(&mut *c, 0, index); module_text(&mut *c, &start);
                drop_record_field(&mut *c, ty, index, index + 1, field.ty);
                module_text(&mut *c, &done);
            }
        }
        module_text(&mut *c, &exit_label);
    } else {
        let mut remaining = row.field_count;
        while remaining > 0 {
            remaining = remaining - 1;
            let member = c.fields[row.first_field + remaining];
            if needs_drop(&*c, member.ty) { drop_record_field(&mut *c, ty, remaining, remaining, member.ty); }
        }
    }
    return;
}

fn drop_vector_body(c: &mut Compiler, element: i32) -> () {
    let invocation = b"  call void @__oxid_vector_drop(ptr %owner, i32 ";
    let end = b")\n";
    module_text(&mut *c, &invocation); number(&mut *c, 0, vector_runtime_tag(element));
    module_text(&mut *c, &end);
    return;
}

fn drop_record_functions(c: &mut Compiler) -> () {
    let define = b"define internal void ";
    let signature = b"(ptr %owner) {\nentry:\n";
    let end = b"  ret void\n}\n";
    for index in 0..vector_len(&*c.records) {
        let row = c.records[index];
        if row.needs_drop && index != c.byte_buffer && index != c.file_owner {
            let ty = record_type(index);
            module_text(&mut *c, &define); drop_callee(&mut *c, 0, ty);
            module_text(&mut *c, &signature);
            if row.vector_element != 0 { drop_vector_body(&mut *c, row.vector_element); }
            else { drop_record_body(&mut *c, ty, row); }
            module_text(&mut *c, &end);
        }
    }
    return;
}
fn process_preamble(c: &mut Compiler) -> () {
    let mode = b"; entry mode = process\ndeclare i32 @__oxid_process_setup()\n";
    let message = b"@status_error = private constant [44 x i8] c\"process main must return a status in 0..255\\0A\"\n";
    module_text(&mut *c, &mode);
    module_text(&mut *c, &message);
    return;
}

fn argument_preamble(c: &mut Compiler) -> () {
    let count = b"@argument_count = internal global i32 0, align 4\n";
    module_text(&mut *c, &count);
    return;
}

fn argument_bytes_preamble(c: &mut Compiler) -> () {
    let start = b"declare void @__oxid_scalar_arguments_start(i32, ptr)\n";
    let bytes = b"declare i64 @__oxid_scalar_arg_bytes(i32, ptr, i32)\n";
    module_text(&mut *c, &start); module_text(&mut *c, &bytes);
    return;
}

pub fn argument_count(c: &mut Compiler) -> Value {
    let load_count = b" = load i32, ptr @argument_count, align 4\n";
    let id = fresh(&mut *c);
    value_name(&mut *c, id);
    body_text(&mut *c, &load_count);
    return Value { ty: 1, id: id };
}

fn binary_io_preamble(c: &mut Compiler) -> () {
    let io = b"declare i64 @__oxid_scalar_binary_io(i32, ptr, i32)\n";
    module_text(&mut *c, &io);
    return;
}

fn time_preamble(c: &mut Compiler) -> () {
    let clocks = b"declare i64 @__oxid_monotonic_millis()\ndeclare i64 @__oxid_unix_millis()\ndeclare i32 @__oxid_sleep_millis(i32)\n";
    module_text(&mut *c, &clocks);
    return;
}

fn termination_scope_preamble(c: &mut Compiler) -> () {
    let scope = b"declare i32 @__oxid_termination_scope_start()\ndeclare void @__oxid_termination_scope_end()\n";
    module_text(&mut *c, &scope);
    return;
}

fn termination_operations_preamble(c: &mut Compiler) -> () {
    let flags = b"declare i32 @__oxid_enable_termination_notifications()\ndeclare i32 @__oxid_termination_requested()\n";
    let waits = b"declare i32 @__oxid_wait_for_termination(i32)\ndeclare i32 @__oxid_wait_for_stdin(i32)\n";
    module_text(&mut *c, &flags);
    module_text(&mut *c, &waits);
    return;
}

fn runtime_wide_call(c: &mut Compiler, instruction: &[u8]) -> Value {
    let id = fresh(&mut *c);
    value_name(&mut *c, id);
    body_text(&mut *c, &*instruction);
    return Value { ty: 5, id: id };
}

pub fn clock_millis(c: &mut Compiler, wall_clock: bool) -> Value {
    if wall_clock {
        let unix = b" = call i64 @__oxid_unix_millis()\n";
        return runtime_wide_call(&mut *c, &unix);
    }
    let monotonic = b" = call i64 @__oxid_monotonic_millis()\n";
    return runtime_wide_call(&mut *c, &monotonic);
}

pub fn random_u32(c: &mut Compiler) -> Value {
    let instruction = b" = call i64 @__oxid_random_u32()\n";
    return runtime_wide_call(&mut *c, &instruction);
}

fn runtime_flag(c: &mut Compiler, status: i32) -> Value {
    let compare = b" = icmp ne i32 %v";
    let zero = b", 0\n";
    let id = fresh(&mut *c);
    value_name(&mut *c, id);
    body_text(&mut *c, &compare); number(&mut *c, 2, status); body_text(&mut *c, &zero);
    return Value { ty: 2, id: id };
}

fn runtime_wait_call(c: &mut Compiler, function: &[u8], duration: Value) -> Value {
    let status = fresh(&mut *c);
    value_name(&mut *c, status);
    body_text(&mut *c, &*function); body_operand(&mut *c, duration); call_end(&mut *c);
    return runtime_flag(&mut *c, status);
}

pub fn sleep_millis(c: &mut Compiler, duration: Value) -> Value {
    let sleep = b" = call i32 @__oxid_sleep_millis(i32 ";
    return runtime_wait_call(&mut *c, &sleep, duration);
}

pub fn termination_wait(c: &mut Compiler, duration: Value, stdin: bool) -> Value {
    if stdin {
        let input = b" = call i32 @__oxid_wait_for_stdin(i32 ";
        return runtime_wait_call(&mut *c, &input, duration);
    }
    let notice = b" = call i32 @__oxid_wait_for_termination(i32 ";
    return runtime_wait_call(&mut *c, &notice, duration);
}

pub fn termination_flag(c: &mut Compiler, enable: bool) -> Value {
    let status = fresh(&mut *c);
    value_name(&mut *c, status);
    if enable {
        let install = b" = call i32 @__oxid_enable_termination_notifications()\n";
        body_text(&mut *c, &install);
    } else {
        let requested = b" = call i32 @__oxid_termination_requested()\n";
        body_text(&mut *c, &requested);
    }
    return runtime_flag(&mut *c, status);
}

fn heap_lifetime_declarations(c: &mut Compiler) -> () {
    let lifetime = b"declare void @__oxid_bytebuf_start()\ndeclare void @__oxid_scalar_heap_finish()\n";
    let drop = b"declare void @__oxid_bytebuf_drop(ptr)\n";
    module_text(&mut *c, &lifetime); module_text(&mut *c, &drop);
    return;
}

fn byte_buffer_preamble(c: &mut Compiler) -> () {
    let operation = b"declare i32 @__oxid_scalar_bytebuf_operation(i32, ptr, i32, i32, ptr, i32)\n";
    let view = b"declare ptr @__oxid_scalar_bytebuf_view(ptr, ptr)\n";
    let allocation_id = b"declare i64 @__oxid_scalar_bytebuf_allocation_id(ptr)\n";
    module_text(&mut *c, &operation); module_text(&mut *c, &view); module_text(&mut *c, &allocation_id);
    return;
}
fn file_preamble(c: &mut Compiler) -> () {
    let drop = b"declare void @__oxid_file_drop(ptr)\n";
    let open_api = b"declare i32 @__oxid_scalar_file_open(i32, ptr, i32, ptr, ptr)\n";
    let io_api = b"declare i64 @__oxid_scalar_file_io(i32, ptr, ptr, i32)\n";
    module_text(&mut *c, &drop); module_text(&mut *c, &open_api); module_text(&mut *c, &io_api);
    return;
}
fn file_seek_preamble(c: &mut Compiler) -> () {
    let seek_api = b"declare i64 @__oxid_scalar_file_seek(ptr, i64)\n";
    module_text(&mut *c, &seek_api);
    return;
}
fn vector_preamble(c: &mut Compiler) -> () {
    let drop_api = b"declare void @__oxid_vector_drop(ptr, i32)\n";
    let view_api = b"declare ptr @__oxid_scalar_vector_view(ptr, i32, ptr)\n";
    let index_api = b"declare ptr @__oxid_scalar_vector_index(ptr, i32, i32)\n";
    module_text(&mut *c, &drop_api); module_text(&mut *c, &view_api); module_text(&mut *c, &index_api);
    return;
}
fn vector_operation_preamble(c: &mut Compiler) -> () {
    let operation = b"declare i32 @__oxid_scalar_vector_operation(i32, i32, ptr, i32, ptr, ptr, i32)\n";
    module_text(&mut *c, &operation);
    return;
}
fn record_vector_preamble(c: &mut Compiler) -> () {
    let pack = b"declare void @__oxid_scalar_vector_pack(i32, ptr, ptr)\n";
    let unpack = b"declare void @__oxid_scalar_vector_unpack(i32, ptr, ptr)\n";
    let write = b"declare void @__oxid_scalar_vector_write(i32, ptr, ptr)\n";
    module_text(&mut *c, &pack); module_text(&mut *c, &unpack); module_text(&mut *c, &write);
    return;
}

fn transfer_call(c: &mut Compiler, input: Value, view: Value, argument: bool) -> i32 {
    let io = b" = call i64 @__oxid_scalar_binary_io(i32 ";
    let bytes = b" = call i64 @__oxid_scalar_arg_bytes(i32 ";
    let address = extract_field(&mut *c, view, 0, 0);
    let count = extract_field(&mut *c, view, 1, 1);
    let id = fresh(&mut *c);
    value_name(&mut *c, id);
    if argument { body_text(&mut *c, &bytes); } else { body_text(&mut *c, &io); }
    body_operand(&mut *c, input); pointer_separator(&mut *c); body_operand(&mut *c, address);
    i32_separator(&mut *c); body_operand(&mut *c, count); call_end(&mut *c);
    return id;
}

fn transfer_word(c: &mut Compiler, pair: i32, high: bool) -> Value {
    let truncate_word = b" = trunc i64 %v";
    let end = b" to i32\n";
    let mut word_id = pair;
    if high {
        let shift_prefix = b" = lshr i64 %v";
        let width = b", 32\n";
        word_id = fresh(&mut *c);
        value_name(&mut *c, word_id); body_text(&mut *c, &shift_prefix);
        number(&mut *c, 2, pair); body_text(&mut *c, &width);
    }
    let id = fresh(&mut *c);
    value_name(&mut *c, id); body_text(&mut *c, &truncate_word);
    number(&mut *c, 2, word_id); body_text(&mut *c, &end);
    return Value { ty: 1, id: id };
}

pub fn binary_io(c: &mut Compiler, binding: i32, view: Value, status: i32) -> Value {
    let mut operation = read_some_binding() - binding;
    if binding == read_stdin_binding() { operation = 3; }
    if binding == write_stdout_binding() { operation = 4; }
    let selector = constant(&mut *c, 1, operation.to_i64());
    let pair = transfer_call(&mut *c, selector, view, false);
    if operation == 3 || operation == 4 {
        let tag = transfer_word(&mut *c, pair, false);
        let count = transfer_word(&mut *c, pair, true);
        let initial = Value { ty: record_type(status), id: -1 };
        let tagged = insert_field(&mut *c, initial, tag, 0);
        // ReadStatus::Eof and WriteStatus::IoError carry the byte count.
        return insert_field(&mut *c, tagged, count, operation - 1);
    }
    return binary_status(&mut *c, pair, status, operation == 0);
}

fn binary_status(c: &mut Compiler, pair: i32, status: i32, reading: bool) -> Value {
    let tag = transfer_word(&mut *c, pair, false);
    let payload = transfer_word(&mut *c, pair, true);
    let initial = Value { ty: record_type(status), id: -1 };
    let tagged = insert_field(&mut *c, initial, tag, 0);
    let value = insert_field(&mut *c, tagged, payload, 1);
    let mut error_field = 2;
    if reading { error_field = 3; }
    return insert_field(&mut *c, value, payload, error_field);
}

pub fn argument_bytes(c: &mut Compiler, index: Value, view: Value) -> Value {
    let pair = transfer_call(&mut *c, index, view, true);
    let tag = transfer_word(&mut *c, pair, false);
    let payload = transfer_word(&mut *c, pair, true);
    let initial = Value { ty: record_type(c.argument_status), id: -1 };
    let tagged = insert_field(&mut *c, initial, tag, 0);
    let copied = insert_field(&mut *c, tagged, payload, 1);
    return insert_field(&mut *c, copied, payload, 2);
}

pub fn environment_bytes(c: &mut Compiler, name: Value, output: Value) -> Value {
    let invocation = b" = call i64 @__oxid_scalar_environment_bytes(ptr ";
    let name_pointer = extract_field(&mut *c, name, 0, 0);
    let name_length = extract_field(&mut *c, name, 1, 1);
    let output_pointer = extract_field(&mut *c, output, 0, 0);
    let output_length = extract_field(&mut *c, output, 1, 1);
    let pair = fresh(&mut *c);
    value_name(&mut *c, pair); body_text(&mut *c, &invocation);
    body_operand(&mut *c, name_pointer); i32_separator(&mut *c); body_operand(&mut *c, name_length);
    pointer_separator(&mut *c); body_operand(&mut *c, output_pointer);
    i32_separator(&mut *c); body_operand(&mut *c, output_length); call_end(&mut *c);
    let status = c.read_status;
    return binary_status(&mut *c, pair, status, true);
}

pub fn file_open(c: &mut Compiler, operation: i32, path: Value) -> Value {
    let invocation = b" = call i32 @__oxid_scalar_file_open(i32 ";
    let bytes = extract_field(&mut *c, path, 0, 0);
    let count = extract_field(&mut *c, path, 1, 1);
    let file_type = record_type(c.file_owner);
    let file_slot = slot(&mut *c, file_type);
    let error_slot = slot(&mut *c, 1);
    let id = fresh(&mut *c);
    value_name(&mut *c, id); body_text(&mut *c, &invocation);
    number(&mut *c, 2, operation); pointer_separator(&mut *c);
    body_operand(&mut *c, bytes); i32_separator(&mut *c); body_operand(&mut *c, count);
    slot_separator(&mut *c); number(&mut *c, 2, file_slot);
    slot_separator(&mut *c); number(&mut *c, 2, error_slot); call_end(&mut *c);
    let initial = Value { ty: record_type(c.file_open_result), id: -1 };
    let tagged = insert_field(&mut *c, initial, Value { ty: 1, id: id }, 0);
    let handle = load(&mut *c, file_slot, file_type);
    let opened = insert_field(&mut *c, tagged, handle, 1);
    let error = load(&mut *c, error_slot, 1);
    return insert_field(&mut *c, opened, error, 2);
}

fn file_status(c: &mut Compiler, pair: i32) -> Value {
    let tag = transfer_word(&mut *c, pair, false);
    let payload = transfer_word(&mut *c, pair, true);
    let status = Value { ty: record_type(c.file_status), id: -1 };
    let tagged = insert_field(&mut *c, status, tag, 0);
    return insert_field(&mut *c, tagged, payload, 2);
}

pub fn file_io(c: &mut Compiler, operation: i32, file: Value, bytes: Value) -> Value {
    let invocation = b" = call i64 @__oxid_scalar_file_io(i32 ";
    let empty = b", ptr null, i32 0";
    let mut address = Value { ty: 0, id: -1 };
    let mut count = Value { ty: 0, id: -1 };
    let transfers = operation == 2 || operation == 3;
    if transfers {
        address = extract_field(&mut *c, bytes, 0, 0);
        count = extract_field(&mut *c, bytes, 1, 1);
    }
    let id = fresh(&mut *c);
    value_name(&mut *c, id); body_text(&mut *c, &invocation);
    number(&mut *c, 2, operation); pointer_separator(&mut *c);
    body_operand(&mut *c, file);
    if transfers {
        pointer_separator(&mut *c); body_operand(&mut *c, address);
        i32_separator(&mut *c); body_operand(&mut *c, count);
    } else { body_text(&mut *c, &empty); }
    call_end(&mut *c);
    if operation == 2 || operation == 24 {
        let read_type = c.read_status;
        return binary_status(&mut *c, id, read_type, true);
    }
    if operation == 3 {
        let write_type_index = c.write_status;
        return binary_status(&mut *c, id, write_type_index, false);
    }
    return file_status(&mut *c, id);
}

pub fn file_seek(c: &mut Compiler, file: Value, offset: Value) -> Value {
    let invocation = b" = call i64 @__oxid_scalar_file_seek(ptr ";
    let number_type = b", i64 ";
    let id = fresh(&mut *c);
    value_name(&mut *c, id); body_text(&mut *c, &invocation);
    body_operand(&mut *c, file); body_text(&mut *c, &number_type); body_operand(&mut *c, offset);
    call_end(&mut *c);
    return file_status(&mut *c, id);
}

fn preamble_scalar_printing(c: &mut Compiler) -> () {
    let print_float = b"declare i32 @__oxid_scalar_print_float(i64, i32)\n";
    module_text(&mut *c, &print_float);
    let print_long = b"declare i32 @__oxid_print_i64(i64)\n";
    let print_character = b"declare i32 @__oxid_print_char(i32)\n";
    module_text(&mut *c, &print_long); module_text(&mut *c, &print_character);
    return;
}
fn preamble_process_io(c: &mut Compiler) -> () {
    if c.process_entry { process_preamble(&mut *c); }
    if c.uses_argument_count { argument_preamble(&mut *c); }
    if c.uses_argument_bytes { argument_bytes_preamble(&mut *c); }
    if c.uses_environment {
        let environment = b"declare i64 @__oxid_scalar_environment_bytes(ptr, i32, ptr, i32)\n";
        module_text(&mut *c, &environment);
    }
    if c.uses_binary_io { binary_io_preamble(&mut *c); }
    return;
}
fn preamble_resources(c: &mut Compiler) -> () {
    let depth_error = b"@depth_error_text = private constant [26 x i8] c\"call depth limit exceeded\\0A\"\n";
    let int_error = b"@int_conversion = private constant [28 x i8] c\"i32 conversion out of range\\0A\"\n";
    target_header(&mut *c);
    preamble_process_io(&mut *c);
    if c.uses_time { time_preamble(&mut *c); }
    if c.uses_random {
        let rng = b"declare i64 @__oxid_random_u32()\n";
        module_text(&mut *c, &rng);
    }
    if c.uses_termination {
        termination_scope_preamble(&mut *c);
        termination_operations_preamble(&mut *c);
    }
    if uses_heap(&*c) { heap_lifetime_declarations(&mut *c); }
    if c.byte_buffer >= 0 { byte_buffer_preamble(&mut *c); }
    if c.file_owner >= 0 { file_preamble(&mut *c); file_seek_preamble(&mut *c); }
    let vectors = vector_len(&*c.vector_types) > 0;
    if vectors {
        vector_preamble(&mut *c); vector_operation_preamble(&mut *c);
    }
    if vectors || c.uses_record_slices {
        record_vector_preamble(&mut *c);
        crate::vector_schema::write(&mut *c);
    }
    record_preamble(&mut *c);
    if uses_heap(&*c) { drop_record_functions(&mut *c); }
    scalar_declarations(&mut *c);
    module_text(&mut *c, &depth_error); module_text(&mut *c, &int_error);
    preamble_scalar_printing(&mut *c);
    return;
}
fn preamble_unsigned(c: &mut Compiler) -> () {
    let output = b"declare i32 @__oxid_print_u64(i64)\n";
    let uint_message = b"@unsigned_conversion = private constant [28 x i8] c\"u32 conversion out of range\\0A\"\n";
    module_text(&mut *c, &output);
    module_text(&mut *c, &uint_message);
    return;
}
fn conversion_return(c: &mut Compiler) -> () {
    let tail = b"  unreachable\nok:\n  %result = trunc i64 %value to i32\n  ret i32 %result\n}\n";
    module_text(&mut *c, &tail);
    return;
}
fn preamble_long_sign(c: &mut Compiler) -> () {
    let signed = b"@long_conversion = private constant [28 x i8] c\"i64 conversion out of range\\0A\"\n";
    let unsigned = b"@ulong_conversion = private constant [28 x i8] c\"u64 conversion out of range\\0A\"\n";
    let check = b"define internal void @ox_check_sign(i64 %value, ptr %message) {\nentry:\n  %negative = icmp slt i64 %value, 0\n  br i1 %negative, label %bad, label %ok\n";
    let fail = b"bad:\n  call void @__oxid_overflow(ptr %message, i64 28)\n  unreachable\nok:\n  ret void\n}\n";
    module_text(&mut *c, &signed); module_text(&mut *c, &unsigned);
    module_text(&mut *c, &check); module_text(&mut *c, &fail);
    return;
}
fn preamble_ulong_int(c: &mut Compiler) -> () {
    let check = b"define internal i32 @ox_ulong_int(i64 %value) {\nentry:\n  %fits = icmp ule i64 %value, 2147483647\n  br i1 %fits, label %ok, label %bad\n";
    let fail = b"bad:\n  call void @__oxid_overflow(ptr @int_conversion, i64 28)\n";
    module_text(&mut *c, &check); module_text(&mut *c, &fail);
    conversion_return(&mut *c);
    return;
}
fn preamble_unsigned_check(c: &mut Compiler) -> () {
    let check = b"define internal i32 @ox_unsigned(i64 %value, ptr %message, i64 %length) {\nentry:\n  %fits = icmp ule i64 %value, 4294967295\n  br i1 %fits, label %ok, label %bad\n";
    let fail = b"bad:\n  call void @__oxid_overflow(ptr %message, i64 %length)\n";
    module_text(&mut *c, &check); module_text(&mut *c, &fail);
    conversion_return(&mut *c);
    return;
}
fn preamble_character_check(c: &mut Compiler) -> () {
    let char_message = b"@character_conversion = private constant [44 x i8] c\"integer is outside the Unicode scalar range\\0A\"\n";
    let char_head = b"define internal i32 @ox_character(i64 %value) {\nentry:\n  %fits = icmp ule i64 %value, 1114111\n";
    module_text(&mut *c, &char_message);
    module_text(&mut *c, &char_head);
    return;
}
fn preamble_character_surrogates(c: &mut Compiler) -> () {
    let check = b"  %offset = sub i64 %value, 55296\n  %outside = icmp uge i64 %offset, 2048\n  %valid = and i1 %fits, %outside\n  br i1 %valid, label %ok, label %bad\n";
    let fail = b"bad:\n  call void @__oxid_overflow(ptr @character_conversion, i64 44)\n";
    module_text(&mut *c, &check); module_text(&mut *c, &fail);
    conversion_return(&mut *c);
    return;
}
fn preamble_shift_header(c: &mut Compiler) -> () {
    let message = b"@shift_error = private constant [64 x i8] c\"integer shift count must be nonnegative and below the bit width\\0A\"\n";
    let header = b"define internal void @ox_check_shift(i64 %count, i64 %width) {\nentry:\n";
    module_text(&mut *c, &message); module_text(&mut *c, &header);
    return;
}
fn preamble_shift_body(c: &mut Compiler) -> () {
    // An unsigned comparison also rejects the sign-extended negative counts.
    let check = b"  %fits = icmp ult i64 %count, %width\n  br i1 %fits, label %ok, label %invalid\n";
    let failure = b"invalid:\n  call void @__oxid_overflow(ptr @shift_error, i64 64)\n  unreachable\n";
    let success = b"ok:\n  ret void\n}\n";
    module_text(&mut *c, &check); module_text(&mut *c, &failure); module_text(&mut *c, &success);
    return;
}
fn preamble_small(c: &mut Compiler) -> () {
    let byte_error = b"@i8_conversion = private constant [27 x i8] c\"i8 conversion out of range\\0A\"\n";
    let short_error = b"@i16_conversion = private constant [28 x i8] c\"i16 conversion out of range\\0A\"\n";
    let unsigned_error = b"@u16_conversion = private constant [28 x i8] c\"u16 conversion out of range\\0A\"\n";
    let header = b"define internal void @ox_check_small(i64 %value, i64 %low, i64 %high, ptr %error, i64 %size) {\nentry:\n";
    let compare = b"  %lt = icmp slt i64 %value, %low\n  %gt = icmp sgt i64 %value, %high\n  %outside = or i1 %lt, %gt\n";
    let on_error = b"  br i1 %outside, label %bad, label %ok\nbad:\n  call void @__oxid_overflow(ptr %error, i64 %size)\n";
    let tail = b"  unreachable\nok:\n  ret void\n}\n";
    module_text(&mut *c, &byte_error); module_text(&mut *c, &short_error); module_text(&mut *c, &unsigned_error);
    module_text(&mut *c, &header); module_text(&mut *c, &compare); module_text(&mut *c, &on_error); module_text(&mut *c, &tail);
    return;
}
pub fn preamble(c: &mut Compiler) -> () {
    preamble_resources(&mut *c);
    let roots = b"declare float @llvm.sqrt.f32(float)\ndeclare double @llvm.sqrt.f64(double)\n";
    module_text(&mut *c, &roots);
    preamble_small(&mut *c);
    preamble_unsigned(&mut *c);
    preamble_unsigned_check(&mut *c);
    preamble_long_sign(&mut *c); preamble_ulong_int(&mut *c);
    preamble_character_check(&mut *c);
    preamble_character_surrogates(&mut *c);
    preamble_shift_header(&mut *c); preamble_shift_body(&mut *c);
    array_preamble(&mut *c);
    byte_conversion_check(&mut *c);
    byte_conversion_paths(&mut *c);
    long_conversion(&mut *c, 1); long_conversion(&mut *c, 4);
    let mut op = 29;
    while op <= 31 {
        integer_arithmetic(&mut *c, op, 1); integer_arithmetic(&mut *c, op, 5);
        integer_arithmetic(&mut *c, op, 8);
        for small in 9..12 { integer_arithmetic(&mut *c, op, small); }
        op = op + 1;
    }
    while op <= 33 {
        integer_division(&mut *c, op, 1); integer_division(&mut *c, op, 5);
        integer_division(&mut *c, op, 8);
        for small in 9..12 { integer_division(&mut *c, op, small); }
        op = op + 1;
    }
    return;
}
fn wrapper_entry(c: &mut Compiler) -> () {
    if c.uses_argument_count {
        let text = b"define i32 @main(i32 %argc, ptr %argv) {\nentry:\n  ";
        module_text(&mut *c, &text);
        return;
    }
    let text = b"define i32 @main() {\nentry:\n  ";
    module_text(&mut *c, &text);
    return;
}
fn wrapper_byte_result(c: &mut Compiler) -> () {
    let text = b"  %wide = zext i8 %value to i32\n  %status = call i32 @__oxid_print_i32(i32 %wide)\n";
    module_text(&mut *c, &text);
    return;
}
fn process_setup(c: &mut Compiler) -> () {
    let setup = b"%setup = call i32 @__oxid_process_setup()\n  %ready = icmp eq i32 %setup, 0\n";
    let edges = b"  br i1 %ready, label %process, label %setup_error\nsetup_error:\n  ret i32 74\nprocess:\n  ";
    module_text(&mut *c, &setup); module_text(&mut *c, &edges);
    return;
}
fn termination_scope_start(c: &mut Compiler) -> () {
    let start = b"%signal_status = call i32 @__oxid_termination_scope_start()\n  %signal_ready = icmp eq i32 %signal_status, 0\n";
    let edges = b"  br i1 %signal_ready, label %signal_scope, label %setup_error\nsignal_scope:\n  ";
    module_text(&mut *c, &start);
    module_text(&mut *c, &edges);
    return;
}
fn termination_scope_end(c: &mut Compiler) -> () {
    let finish = b"  call void @__oxid_termination_scope_end()\n";
    module_text(&mut *c, &finish);
    return;
}
fn process_exit(c: &mut Compiler) -> () {
    let check = b"  %accepted = icmp ule i32 %value, 255\n  br i1 %accepted, label %exit, label %bad_status\n";
    let failure = b"bad_status:\n  call void @__oxid_overflow(ptr @status_error, i64 44)\n  unreachable\n";
    let success = b"exit:\n  ret i32 %value\n}\n; Oxid scalar compiler end\n";
    module_text(&mut *c, &check); module_text(&mut *c, &failure); module_text(&mut *c, &success);
    return;
}
fn install_argument_count(c: &mut Compiler) -> () {
    let count = b"store i32 %argc, ptr @argument_count, align 4\n  ";
    module_text(&mut *c, &count);
    if c.uses_argument_bytes {
        let start = b"call void @__oxid_scalar_arguments_start(i32 %argc, ptr %argv)\n  ";
        module_text(&mut *c, &start);
    }
    return;
}
fn heap_lifetime(c: &mut Compiler, start: bool) -> () {
    if !uses_heap(&*c) { return; }
    if start {
        let begin = b"call void @__oxid_bytebuf_start()\n  ";
        module_text(&mut *c, &begin);
    } else {
        let finish = b"  call void @__oxid_scalar_heap_finish()\n";
        module_text(&mut *c, &finish);
    }
    return;
}
fn print_result(c: &mut Compiler, ty: i32) -> () {
    if ty == 12 {
        let single = b"  %wide = zext i32 %value to i64\n  %status = call i32 @__oxid_scalar_print_float(i64 %wide, i32 32)\n";
        module_text(&mut *c, &single);
    }
    if ty == 13 {
        let double = b"  %status = call i32 @__oxid_scalar_print_float(i64 %value, i32 64)\n";
        module_text(&mut *c, &double);
    }
    let print_long = b"  %status = call i32 @__oxid_print_i64(i64 %value)\n";
    let print_character = b"  %status = call i32 @__oxid_print_char(i32 %value)\n";
    let print_unsigned = b"  %wide = zext i32 %value to i64\n  %status = call i32 @__oxid_print_u64(i64 %wide)\n";
    if ty == 1 { let output = b"  %status = call i32 @__oxid_print_i32(i32 %value)\n"; module_text(&mut *c, &output); }
    if ty == 2 { let output = b"  %wide = zext i1 %value to i32\n  %status = call i32 @__oxid_print_bool(i32 %wide)\n"; module_text(&mut *c, &output); }
    if ty == 3 { let output = b"  %status = call i32 @__oxid_print_unit()\n"; module_text(&mut *c, &output); }
    if ty == 4 { wrapper_byte_result(&mut *c); }
    if ty == 9 || ty == 10 || ty == 11 {
        let unsigned = b"  %wide = zext ";
        let signed = b"  %wide = sext ";
        let output = b" %value to i64\n  %status = call i32 @__oxid_print_i64(i64 %wide)\n";
        if ty == 11 { module_text(&mut *c, &unsigned); } else { module_text(&mut *c, &signed); }
        module_type(&mut *c, ty);
        module_text(&mut *c, &output);
    }
    if ty == 5 { module_text(&mut *c, &print_long); }
    if ty == 6 { module_text(&mut *c, &print_character); }
    if ty == 7 { module_text(&mut *c, &print_unsigned); }
    if ty == 8 {
        let print_ulong = b"  %status = call i32 @__oxid_print_u64(i64 %value)\n";
        module_text(&mut *c, &print_ulong);
    }
    return;
}

pub fn wrapper(c: &mut Compiler) -> () {
    let entry = c.main;
    let f = c.functions[entry];
    wrapper_entry(&mut *c);
    if c.process_entry { process_setup(&mut *c); }
    if c.uses_termination { termination_scope_start(&mut *c); }
    if c.uses_argument_count { install_argument_count(&mut *c); }
    heap_lifetime(&mut *c, true);
    if f.result != 3 { let assignment = b"%value = "; module_text(&mut *c, &assignment); }
    let invoke = b"call "; module_text(&mut *c, &invoke); write_type(&mut *c, 0, f.result, true);
    let symbol = b" @f"; module_text(&mut *c, &symbol); number(&mut *c, 0, entry); let arguments = b"(i32 0)\n"; module_text(&mut *c, &arguments);
    heap_lifetime(&mut *c, false);
    if c.uses_termination { termination_scope_end(&mut *c); }
    if c.process_entry { process_exit(&mut *c); return; }
    print_result(&mut *c, f.result);
    let exit_text = b"  ret i32 %status\n}\n; Oxid scalar compiler end\n"; module_text(&mut *c, &exit_text);
    return;
}
