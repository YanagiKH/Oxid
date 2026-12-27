use crate::emit::widen;
use crate::emit::vector_index;
use crate::emit::store as emit_store;
use crate::emit::slot as emit_slot;
use crate::emit::new_label;
use crate::emit::narrow_long;
use crate::emit::load;
use crate::emit::label as emit_label;
use crate::emit::insert_field;
use crate::emit::extract_field;
use crate::emit::drop_owner;
use crate::emit::constant;
use crate::emit::conditional;
use crate::emit::branch as emit_branch;
use crate::emit::borrow_record;
use crate::emit::binary;
use crate::emit::append;
use crate::model::Compiler;
use crate::model::Value;
use crate::model::Token;
use crate::model::Binding;
use crate::model::Loan;
use crate::model::Record;
use crate::model::grown;
use crate::model::token;
use crate::model::kind;
use crate::model::expect;
use crate::model::fail;
use crate::model::local;
use crate::model::function;
use crate::model::function_binding;
use crate::model::argument_count_binding;
use crate::model::argument_bytes_binding;
use crate::model::environment_binding;
use crate::model::unix_millis_binding;
use crate::model::sleep_millis_binding;
use crate::model::random_u32_binding;
use crate::model::is_time_operation;
use crate::model::enable_termination_binding;
use crate::model::wait_for_termination_binding;
use crate::model::wait_for_stdin_binding;
use crate::model::is_termination_operation;
use crate::model::byte_operation_code;
use crate::model::is_byte_operation;
use crate::model::is_byte_buffer;
use crate::model::needs_drop;
use crate::model::uses_heap;
use crate::model::file_seek_binding;
use crate::model::file_open_operation;
use crate::model::file_transfer_operation;
use crate::model::is_file_operation;
use crate::model::vector_operation_binding;
use crate::model::is_vector_operation;
use crate::model::vector_element;
use crate::model::record_reference;
use crate::model::is_binary_io_binding;
use crate::model::read_stdin_binding;
use crate::model::write_stdout_binding;
use crate::model::read_some_binding;
use crate::model::function_visible;
use crate::model::path_module;
use crate::model::is_array;
use crate::model::array_count;
use crate::model::array_element;
use crate::model::is_value_scalar;
use crate::model::array_type;
use crate::model::is_slice;
use crate::model::is_mutable_slice;
use crate::model::slice_type;
use crate::model::slice_element;
use crate::model::is_record_reference;
use crate::model::is_mutable_record_reference;
use crate::model::referent_record;
use crate::model::record_value_type;
use crate::model::FieldPath;
use crate::model::record;
use crate::model::record_binding;
use crate::model::record_type;
use crate::model::record_index;
use crate::model::is_record;
use crate::model::record_field;
use crate::model::record_visible;
use crate::model::visible_field;
use crate::model::word;
use crate::headers::ty as parse_type;
use crate::headers::path_name;
use crate::headers::vector_type_argument;
use alloc::vec::Vec;
use alloc::vec::new;
use alloc::vec::len;
use alloc::vec::try_push;
use alloc::vec::truncate;

#[derive(Copy)]
struct IndexedAssignment { index: Value, item: Value }

fn invalid() -> Value { return Value { ty: 0, id: 0 }; }
fn signed_integer(ty: i32) -> bool { return ty == 1 || ty == 5 || ty == 9 || ty == 10; }
fn floating(ty: i32) -> bool { return ty == 12 || ty == 13; }
fn integer_type(ty: i32) -> bool { return signed_integer(ty) || ty == 4 || ty == 7 || ty == 8 || ty == 11; }
fn precedence(op: i32) -> i32 {
    if op == 42 { return 1; }
    if op == 41 { return 2; }
    if op == 35 || op == 36 { return 3; }
    if op >= 37 && op <= 40 { return 4; }
    if op == 66 { return 5; }
    if op == 67 { return 6; }
    if op == 65 { return 7; }
    if op == 69 || op == 70 { return 8; }
    if op == 29 || op == 30 { return 9; }
    if op >= 31 && op <= 33 { return 10; }
    return 0;
}
fn infix(c: &Compiler) -> i32 {
    let current = token(&*c, c.cursor);
    if current.kind == 37 || current.kind == 39 {
        let next = token(&*c, c.cursor + 1);
        if current.kind == next.kind && current.end == next.start {
            if current.kind == 37 { return 69; }
            return 70;
        }
    }
    return current.kind;
}
fn bind(c: &mut Compiler, name: i32, ty: i32, writable: bool, slot: i32) -> () {
    let owner = c.functions[c.current];
    if local(&*c, name) >= 0 || function_binding(&*c, owner.source_module, name) != -1 { fail(&mut *c); return; }
    if len(&*c.vars) >= 4096 { c.error = 68; return; }
    let row = Binding { name: name, ty: ty, slot: slot, writable: writable, available: true };
    if !grown(try_push(&mut *c.vars, row)) { c.error = 68; }
    return;
}
fn set_available(c: &mut Compiler, position: i32, available: bool) -> () {
    let mut binding = c.vars[position];
    binding.available = available;
    c.vars[position] = binding;
    return;
}
fn availability(c: &mut Compiler) -> Vec<bool> {
    let mut result = new::<bool>();
    let mut index = 0;
    while index < len(&*c.vars) && c.error == 0 {
        let binding = c.vars[index];
        if !grown(try_push(&mut result, binding.available)) { c.error = 68; }
        index = index + 1;
    }
    return result;
}
fn restore_availability(c: &mut Compiler, state: &Vec<bool>) -> () {
    let mut index = 0;
    while index < len(&*state) && c.error == 0 {
        set_available(&mut *c, index, state[index]);
        index = index + 1;
    }
    return;
}
fn intersect_availability(c: &mut Compiler, previous: &Vec<bool>) -> () {
    for index in 0..len(&*previous) {
        let binding = c.vars[index];
        let available = binding.available && previous[index];
        set_available(&mut *c, index, available);
    }
    return;
}
// Each field occupies one base-64 digit. Drop the extra digits on a deeper
// path to compare the common prefix, including the whole-owner prefix.
fn paths_overlap(a: i64, a_depth: i32, b: i64, b_depth: i32) -> bool {
    let mut left = a;
    let mut right = b;
    let mut difference = a_depth - b_depth;
    while difference > 0 { left = left / 64i64; difference = difference - 1; }
    while difference < 0 { right = right / 64i64; difference = difference + 1; }
    return left == right;
}
fn access_allowed(c: &Compiler, position: i32, path: i64, depth: i32, exclusive: bool) -> bool {
    for index in 0..len(&*c.loans) {
        let loan = c.loans[index];
        if loan.binding == position && (exclusive || loan.exclusive)
            && paths_overlap(path, depth, loan.path, loan.depth) { return false; }
    }
    return true;
}
fn collection_slice_element(c: &Compiler, ty: i32) -> i32 {
    if is_byte_buffer(&*c, ty) { return 4; }
    return vector_element(&*c, ty);
}
fn slice_owner_matches(c: &Compiler, binding: Binding, expected: i32, reborrow: bool) -> bool {
    let exclusive = is_mutable_slice(expected);
    let element = collection_slice_element(&*c, record_value_type(binding.ty));
    if element != 0 {
        let reference = is_record_reference(binding.ty);
        let mut writable = binding.writable;
        if reference { writable = is_mutable_record_reference(binding.ty); }
        return expected == slice_type(element, exclusive) && reborrow == reference && (!exclusive || writable);
    }
    if reborrow {
        return is_slice(binding.ty) && slice_element(binding.ty) == slice_element(expected)
            && (!exclusive || is_mutable_slice(binding.ty));
    }
    return is_array(binding.ty) && slice_type(array_element(binding.ty), exclusive) == expected
        && (!exclusive || binding.writable);
}
fn collection_view(c: &mut Compiler, buffer: Value, expected: i32) -> Value {
    let element = vector_element(&*c, referent_record(buffer.ty));
    if element > 0 { return crate::emit::vector_view(&mut *c, buffer, element, expected); }
    return crate::emit::byte_buffer_view(&mut *c, buffer, expected);
}
fn slice_owner_view(c: &mut Compiler, binding: Binding, path: FieldPath, expected: i32) -> Value {
    if path.depth > 0 {
        if collection_slice_element(&*c, path.ty) != 0 {
            let ptr_type = record_reference(path.ty, is_mutable_slice(expected));
            return collection_view(&mut *c, Value { ty: ptr_type, id: path.pointer }, expected);
        }
        return crate::emit::borrow_array_field(&mut *c, path.pointer, path.ty, expected);
    }
    if collection_slice_element(&*c, record_value_type(binding.ty)) != 0 {
        let ptr_type = record_reference(record_value_type(binding.ty), is_mutable_slice(expected));
        let buffer = borrow_record(&mut *c, binding, ptr_type);
        return collection_view(&mut *c, buffer, expected);
    }
    if is_slice(binding.ty) {
        let loaded = load(&mut *c, binding.slot, binding.ty);
        return Value { ty: expected, id: loaded.id };
    }
    return crate::emit::borrow_array(&mut *c, binding, expected);
}
fn is_slice_field(c: &Compiler, ty: i32, expected: i32, exclusive: bool) -> bool {
    if is_array(ty) { return slice_type(array_element(ty), exclusive) == expected; }
    let element = collection_slice_element(&*c, ty);
    return element > 0 && expected == slice_type(element, exclusive);
}
fn slice_argument(c: &mut Compiler, expected: i32, depth: i32) -> Value {
    return borrow_slice(&mut *c, expected, depth, false);
}
fn local_slice_element(c: &mut Compiler, ty: i32) -> i32 {
    if is_slice(ty) { return slice_element(ty); }
    if kind(&*c) != 51 { fail(&mut *c); return 0; }
    if is_array(ty) { return array_element(ty); }
    let element = collection_slice_element(&*c, record_value_type(ty));
    if element == 0 { fail(&mut *c); return 0; }
    if is_record(element) {
        let row = c.records[record_index(element)];
        if !row.copy { fail(&mut *c); return 0; }
        c.uses_record_slices = true;
    }
    return element;
}
fn borrow_slice(c: &mut Compiler, annotation: i32, depth: i32, local_binding: bool) -> Value {
    expect(&mut *c, 65);
    let exclusive = kind(&*c) == 5;
    if exclusive { expect(&mut *c, 5); }
    if annotation != 0 && (!is_slice(annotation) || exclusive != is_mutable_slice(annotation)) {
        fail(&mut *c); return invalid();
    }
    let reborrow = kind(&*c) == 31;
    if reborrow { expect(&mut *c, 31); }
    let position = local(&*c, c.cursor);
    expect(&mut *c, 1);
    if position < 0 || c.error != 0 { fail(&mut *c); return invalid(); }
    let binding = c.vars[position];
    let mut expected = annotation;
    if expected == 0 {
        if !local_binding { fail(&mut *c); return invalid(); }
        let element = local_slice_element(&mut *c, binding.ty);
        if element == 0 { return invalid(); }
        expected = slice_type(element, exclusive);
    }
    let mut path = FieldPath { code: 1i64, depth: 0, ty: binding.ty, pointer: -1 };
    if kind(&*c) == 43 {
        let target = record_value_type(binding.ty);
        let reference = is_record_reference(binding.ty);
        let mut writable = binding.writable;
        if reference { writable = is_mutable_record_reference(binding.ty); }
        if !is_record(target) || reborrow != reference || (exclusive && !writable) {
            fail(&mut *c); return invalid();
        }
        path = field_path(&mut *c, binding);
        if c.error != 0 || !is_slice_field(&*c, path.ty, expected, exclusive) {
            fail(&mut *c); return invalid();
        }
    } else if !slice_owner_matches(&*c, binding, expected, reborrow) {
        fail(&mut *c); return invalid();
    }
    let projected = kind(&*c) == 51;
    if local_binding && projected && path.depth != 0 { fail(&mut *c); return invalid(); }
    let mut start = invalid();
    let mut end = invalid();
    if projected {
        expect(&mut *c, 51);
        start = expression(&mut *c, 1, depth + 1);
        expect(&mut *c, 57);
        end = expression(&mut *c, 1, depth + 1);
        expect(&mut *c, 52);
        if start.ty != 1 || end.ty != 1 { fail(&mut *c); return invalid(); }
    }
    let target = c.vars[position];
    if c.error != 0 || !target.available || !access_allowed(&*c, position, path.code, path.depth, exclusive) {
        fail(&mut *c); return invalid();
    }
    if !grown(try_push(&mut *c.loans, Loan { binding: position, path: path.code, depth: path.depth, exclusive: exclusive })) {
        c.error = 68; return invalid();
    }
    let view = slice_owner_view(&mut *c, binding, path, expected);
    if projected { return crate::emit::project_slice(&mut *c, view, start, end); }
    return view;
}
fn record_argument_type(c: &mut Compiler, expected: i32, needs_exclusive: bool) -> Value {
    expect(&mut *c, 65);
    let exclusive = kind(&*c) == 5;
    if exclusive { expect(&mut *c, 5); }
    if exclusive != needs_exclusive { fail(&mut *c); return invalid(); }
    let reborrow = kind(&*c) == 31;
    if reborrow { expect(&mut *c, 31); }
    let position = local(&*c, c.cursor);
    expect(&mut *c, 1);
    if position < 0 || c.error != 0 { fail(&mut *c); return invalid(); }
    let binding = c.vars[position];
    let root = record_value_type(binding.ty);
    let reference = is_record_reference(binding.ty);
    let mut writable = binding.writable;
    if reference { writable = is_mutable_record_reference(binding.ty); }
    if !is_record(root) || reborrow != reference || (exclusive && !writable) {
        fail(&mut *c); return invalid();
    }
    let mut path = FieldPath { code: 1i64, depth: 0, ty: root, pointer: -1 };
    if kind(&*c) == 43 { path = field_path(&mut *c, binding); }
    let mut correct_type = path.ty == expected;
    if expected == 0 { correct_type = vector_element(&*c, path.ty) > 0; }
    if c.error != 0 || !correct_type || !binding.available
        || !access_allowed(&*c, position, path.code, path.depth, exclusive) {
        fail(&mut *c); return invalid();
    }
    if !grown(try_push(&mut *c.loans, Loan { binding: position, path: path.code, depth: path.depth, exclusive: exclusive })) {
        c.error = 68; return invalid();
    }
    let borrow_type = record_reference(path.ty, exclusive);
    if path.depth > 0 { return Value { ty: borrow_type, id: path.pointer }; }
    return borrow_record(&mut *c, binding, borrow_type);
}
fn record_argument(c: &mut Compiler, expected: i32) -> Value {
    return record_argument_type(&mut *c, referent_record(expected), is_mutable_record_reference(expected));
}
fn vector_constructor(c: &mut Compiler) -> Value {
    expect(&mut *c, 45);
    let owner = c.functions[c.current];
    let ty = vector_type_argument(&mut *c, owner.source_module);
    expect(&mut *c, 20); expect(&mut *c, 21);
    if c.error != 0 { return invalid(); }
    return Value { ty: ty, id: -1 };
}
fn vector_call(c: &mut Compiler, operation: i32, depth: i32) -> Value {
    if operation == 0 { fail(&mut *c); return invalid(); }
    expect(&mut *c, 20);
    let outer_loans = len(&*c.loans);
    let buffer = record_argument_type(&mut *c, 0, operation >= 3);
    if c.error != 0 { return invalid(); }
    let element = vector_element(&*c, referent_record(buffer.ty));
    let mut count = invalid();
    let mut item = invalid();
    let mut view = invalid();
    if operation == 3 || operation == 6 || operation == 7 {
        expect(&mut *c, 26);
        count = expression(&mut *c, 1, depth + 1);
        if count.ty != 1 { fail(&mut *c); return invalid(); }
    }
    if operation == 4 || operation == 6 {
        expect(&mut *c, 26);
        item = expression(&mut *c, 1, depth + 1);
        if item.ty != element { fail(&mut *c); return invalid(); }
    }
    if operation == 5 {
        expect(&mut *c, 26);
        view = slice_argument(&mut *c, slice_type(element, false), depth);
    }
    expect(&mut *c, 21);
    truncate(&mut *c.loans, outer_loans);
    if c.error != 0 { return invalid(); }
    return crate::emit::vector_operation(&mut *c, operation, buffer, count, item, view);
}
fn byte_buffer_call(c: &mut Compiler, operation: i32, depth: i32) -> Value {
    expect(&mut *c, 20);
    let ty = record_type(c.byte_buffer);
    if operation == 0 {
        expect(&mut *c, 21);
        return Value { ty: ty, id: -1 };
    }
    let outer_loans = len(&*c.loans);
    let borrow_type = record_reference(ty, operation >= 3 && operation != 12);
    let buffer = record_argument(&mut *c, borrow_type);
    let mut size = invalid();
    let mut fill = invalid();
    let mut view = invalid();
    if operation == 3 || operation == 6 || operation == 7 {
        expect(&mut *c, 26);
        size = expression(&mut *c, 1, depth + 1);
        if size.ty != 1 { fail(&mut *c); return invalid(); }
    }
    if operation == 4 || operation == 6 {
        expect(&mut *c, 26);
        fill = expression(&mut *c, 1, depth + 1);
        if fill.ty != 4 { fail(&mut *c); return invalid(); }
    }
    if operation == 5 {
        expect(&mut *c, 26);
        view = slice_argument(&mut *c, slice_type(4, false), depth);
    }
    expect(&mut *c, 21);
    truncate(&mut *c.loans, outer_loans);
    if c.error != 0 { return invalid(); }
    return crate::emit::byte_buffer_operation(&mut *c, operation, buffer, size, fill, view);
}
fn file_call(c: &mut Compiler, target: i32, depth: i32) -> Value {
    let outer_loans = len(&*c.loans);
    expect(&mut *c, 20);
    let opening = file_open_operation(target);
    if opening >= 0 {
        let path = slice_argument(&mut *c, slice_type(4, false), depth);
        expect(&mut *c, 21);
        truncate(&mut *c.loans, outer_loans);
        if c.error != 0 { return invalid(); }
        return crate::emit::file_open(&mut *c, opening, path);
    }
    let file_type = record_reference(record_type(c.file_owner), true);
    let file = record_argument(&mut *c, file_type);
    if target == file_seek_binding() {
        expect(&mut *c, 26);
        let offset = expression(&mut *c, 1, depth + 1);
        expect(&mut *c, 21);
        truncate(&mut *c.loans, outer_loans);
        if c.error != 0 || offset.ty != 5 { fail(&mut *c); return invalid(); }
        return crate::emit::file_seek(&mut *c, file, offset);
    }
    let operation = file_transfer_operation(target);
    let mut destination = invalid();
    if operation == 2 || operation == 3 {
        expect(&mut *c, 26);
        destination = slice_argument(&mut *c, slice_type(4, operation == 2), depth);
    }
    expect(&mut *c, 21);
    truncate(&mut *c.loans, outer_loans);
    if c.error != 0 { return invalid(); }
    return crate::emit::file_io(&mut *c, operation, file, destination);
}
fn time_call(c: &mut Compiler, target: i32, depth: i32) -> Value {
    expect(&mut *c, 20);
    if target == sleep_millis_binding() {
        let duration = expression(&mut *c, 1, depth + 1);
        if duration.ty != 1 { fail(&mut *c); return invalid(); }
        expect(&mut *c, 21);
        if c.error != 0 { return invalid(); }
        return crate::emit::sleep_millis(&mut *c, duration);
    }
    expect(&mut *c, 21);
    if c.error != 0 { return invalid(); }
    return crate::emit::clock_millis(&mut *c, target == unix_millis_binding());
}

fn termination_call(c: &mut Compiler, target: i32, depth: i32) -> Value {
    expect(&mut *c, 20);
    if target <= wait_for_termination_binding() {
        let duration = expression(&mut *c, 1, depth + 1);
        if duration.ty != 1 { fail(&mut *c); return invalid(); }
        expect(&mut *c, 21);
        if c.error != 0 { return invalid(); }
        return crate::emit::termination_wait(&mut *c, duration, target == wait_for_stdin_binding());
    }
    expect(&mut *c, 21);
    if c.error != 0 { return invalid(); }
    return crate::emit::termination_flag(&mut *c, target == enable_termination_binding());
}

fn called(c: &mut Compiler, target: i32, depth: i32) -> Value {
    if is_vector_operation(target) {
        return vector_call(&mut *c, vector_operation_binding(0) - target, depth);
    }
    if is_file_operation(target) {
        return file_call(&mut *c, target, depth);
    }
    if is_byte_operation(target) {
        return byte_buffer_call(&mut *c, byte_operation_code(target), depth);
    }
    if is_time_operation(target) { return time_call(&mut *c, target, depth); }
    if target == random_u32_binding() {
        expect(&mut *c, 20); expect(&mut *c, 21);
        if c.error != 0 { return invalid(); }
        return crate::emit::random_u32(&mut *c);
    }
    if is_termination_operation(target) { return termination_call(&mut *c, target, depth); }
    if target == argument_count_binding() {
        expect(&mut *c, 20); expect(&mut *c, 21);
        if c.error != 0 { return invalid(); }
        return crate::emit::argument_count(&mut *c);
    }
    if target == argument_bytes_binding() {
        let outer_loans = len(&*c.loans);
        expect(&mut *c, 20);
        let index = expression(&mut *c, 1, depth + 1);
        if index.ty != 1 { fail(&mut *c); return invalid(); }
        expect(&mut *c, 26);
        let view = slice_argument(&mut *c, slice_type(4, true), depth);
        expect(&mut *c, 21);
        truncate(&mut *c.loans, outer_loans);
        if c.error != 0 { return invalid(); }
        return crate::emit::argument_bytes(&mut *c, index, view);
    }
    if target == environment_binding() {
        let outer_loans = len(&*c.loans);
        expect(&mut *c, 20);
        let name = slice_argument(&mut *c, slice_type(4, false), depth);
        expect(&mut *c, 26);
        let output = slice_argument(&mut *c, slice_type(4, true), depth);
        expect(&mut *c, 21);
        truncate(&mut *c.loans, outer_loans);
        if c.error != 0 { return invalid(); }
        return crate::emit::environment_bytes(&mut *c, name, output);
    }
    if is_binary_io_binding(target) {
        let reading = target == read_some_binding() || target == read_stdin_binding();
        let mut element = 4;
        if target == read_stdin_binding() || target == write_stdout_binding() { element = 1; }
        let outer_loans = len(&*c.loans);
        expect(&mut *c, 20);
        let view = slice_argument(&mut *c, slice_type(element, reading), depth);
        expect(&mut *c, 21);
        truncate(&mut *c.loans, outer_loans);
        if c.error != 0 { return invalid(); }
        let mut status = c.write_status;
        if reading { status = c.read_status; }
        if target == read_stdin_binding() { status = c.stdin_status; }
        if target == write_stdout_binding() { status = c.stdout_status; }
        return crate::emit::binary_io(&mut *c, target, view, status);
    }
    if target < 0 { fail(&mut *c); return invalid(); }
    let f = c.functions[target];
    let mut args = new::<Value>();
    let outer_loans = len(&*c.loans);
    expect(&mut *c, 20);
    let mut count = 0;
    while kind(&*c) != 21 && c.error == 0 {
        if count >= f.count { fail(&mut *c); return invalid(); }
        let expected = c.params[f.params + count];
        let mut value = invalid();
        if is_slice(expected.ty) {
            value = slice_argument(&mut *c, expected.ty, depth);
        } else if is_record_reference(expected.ty) {
            value = record_argument(&mut *c, expected.ty);
        } else {
            value = expression(&mut *c, 1, depth + 1);
        }
        if value.ty != expected.ty { fail(&mut *c); return invalid(); }
        if !grown(try_push(&mut args, value)) { c.error = 68; return invalid(); }
        count = count + 1;
        if kind(&*c) != 21 { expect(&mut *c, 26); }
    }
    expect(&mut *c, 21);
    if count != f.count { fail(&mut *c); return invalid(); }
    // Nested calls keep the loans of their enclosing argument list.
    truncate(&mut *c.loans, outer_loans);
    if c.call_sites >= 16384 { c.error = 68; return invalid(); }
    c.call_sites = c.call_sites + 1;
    return crate::emit::call(&mut *c, target, &args, f.result);
}
fn qualified_enum(c: &Compiler, first: i32, last: i32, requester: i32) -> i32 {
    if last < first + 2 { return -1; }
    let type_name = last - 2;
    let owner_module = path_module(&*c, first, type_name, requester);
    if owner_module < 0 { return -1; }
    let index = record(&*c, owner_module, type_name);
    if !record_visible(&*c, requester, index) { return -1; }
    let row = c.records[index];
    if !row.tagged { return -1; }
    return index;
}
fn qualified_value(c: &mut Compiler, depth: i32) -> Value {
    let path_start = c.cursor + 2;
    let name = path_name(&mut *c);
    if c.error != 0 { return invalid(); }
    let caller = c.functions[c.current];
    let enumeration = qualified_enum(&*c, path_start, name, caller.source_module);
    if enumeration >= 0 { return enum_value(&mut *c, enumeration, name, depth); }
    let source_module = path_module(&*c, path_start, name, caller.source_module);
    if source_module < 0 { fail(&mut *c); return invalid(); }
    if kind(&*c) == 22 {
        let record_id = record(&*c, source_module, name);
        if !record_visible(&*c, caller.source_module, record_id) { fail(&mut *c); return invalid(); }
        return record_literal(&mut *c, record_id, depth);
    }
    let target = function(&*c, source_module, name);
    if !function_visible(&*c, caller.source_module, target) { fail(&mut *c); return invalid(); }
    return called(&mut *c, target, depth);
}
fn as_long(c: &mut Compiler, value: Value) -> Value {
    if value.ty == 5 || value.ty == 8 { return value; }
    return widen(&mut *c, value, 5);
}
fn extended_conversion(c: &mut Compiler, value: Value, method: Token) -> Value {
    let to_char = b"to_char_checked";
    let code_point = b"to_u32";
    let to_unsigned = b"to_u32_checked";
    let to_long = b"to_i64_checked";
    let to_ulong = b"to_u64_checked";
    if value.ty == 6 && word(&*c.source, method.start, method.end, &code_point) {
        return Value { ty: 7, id: value.id };
    }
    if integer_type(value.ty) {
        let signed_byte = b"to_i8_checked";
        let signed_short = b"to_i16_checked";
        let unsigned_short = b"to_u16_checked";
        let mut target = 0;
        if word(&*c.source, method.start, method.end, &signed_byte) { target = 9; }
        if word(&*c.source, method.start, method.end, &signed_short) { target = 10; }
        if word(&*c.source, method.start, method.end, &unsigned_short) { target = 11; }
        if target != 0 {
            if target == value.ty { return value; }
            let wide = as_long(&mut *c, value);
            return crate::emit::narrow_small(&mut *c, wide, target);
        }
        if word(&*c.source, method.start, method.end, &to_char) {
            let number = as_long(&mut *c, value);
            return crate::emit::checked_character(&mut *c, number);
        }
        if word(&*c.source, method.start, method.end, &to_unsigned) {
            if value.ty == 7 { return value; }
            let number = as_long(&mut *c, value);
            return crate::emit::narrow_unsigned(&mut *c, number, false);
        }
        if word(&*c.source, method.start, method.end, &to_long) {
            if value.ty == 8 { return crate::emit::check_long_sign(&mut *c, value, 5); }
            return as_long(&mut *c, value);
        }
        if word(&*c.source, method.start, method.end, &to_ulong) {
            let wide = as_long(&mut *c, value);
            if signed_integer(value.ty) { return crate::emit::check_long_sign(&mut *c, wide, 8); }
            return Value { ty: 8, id: wide.id };
        }
    }
    fail(&mut *c); return invalid();
}
fn convert_value(c: &mut Compiler, value: Value, named: bool) -> Value {
    let narrow_byte = b"to_u8_checked";
    let byte_to_int = b"to_i32";
    let to_long = b"to_i64";
    let to_int = b"to_i32_checked";
    expect(&mut *c, 43);
    let method = token(&*c, c.cursor);
    expect(&mut *c, 1);
    expect(&mut *c, 20);
    expect(&mut *c, 21);
    if c.error != 0 { return invalid(); }
    let to_single = b"to_f32";
    let to_double = b"to_f64";
    let to_bits = b"to_bits";
    let square_root = b"sqrt";
    if floating(value.ty) {
        if word(&*c.source, method.start, method.end, &to_bits) {
            return Value { ty: value.ty - 5, id: value.id };
        }
        if word(&*c.source, method.start, method.end, &square_root) {
            return crate::emit::float_root(&mut *c, value);
        }
    }
    if integer_type(value.ty) || floating(value.ty) {
        let mut destination = 0;
        if word(&*c.source, method.start, method.end, &to_single) { destination = 12; }
        if word(&*c.source, method.start, method.end, &to_double) { destination = 13; }
        if destination != 0 {
            return crate::emit::float_cast(&mut *c, value, destination, signed_integer(value.ty));
        }
    }
    // Integer conversions require a named binding. Only float methods
    // can be chained after a call, field, index, group or conversion.
    if !named { fail(&mut *c); return invalid(); }
    if value.ty == 4 && word(&*c.source, method.start, method.end, &byte_to_int) {
        return widen(&mut *c, value, 1);
    }
    if word(&*c.source, method.start, method.end, &to_long) {
        if value.ty == 1 || value.ty == 4 { return widen(&mut *c, value, 5); }
    }
    if word(&*c.source, method.start, method.end, &to_int) {
        if value.ty == 1 { return value; }
        if value.ty == 4 || value.ty >= 9 && value.ty <= 11 { return widen(&mut *c, value, 1); }
        if value.ty == 5 || value.ty == 8 { return narrow_long(&mut *c, value, 1); }
        if value.ty == 7 {
            let number = as_long(&mut *c, value);
            return narrow_long(&mut *c, number, 1);
        }
    }
    if word(&*c.source, method.start, method.end, &narrow_byte) {
        if value.ty == 4 { return value; }
        if value.ty == 1 { return crate::emit::narrow_byte(&mut *c, value, false); }
        if value.ty == 5 || value.ty == 8 { return narrow_long(&mut *c, value, 4); }
        if value.ty == 7 || value.ty >= 9 && value.ty <= 11 {
            let number = as_long(&mut *c, value);
            return narrow_long(&mut *c, number, 4);
        }
    }
    return extended_conversion(&mut *c, value, method);
}
fn expect_length_call(c: &mut Compiler) -> () {
    let len_name = b"len";
    expect(&mut *c, 43);
    let method = token(&*c, c.cursor);
    expect(&mut *c, 1); expect(&mut *c, 20); expect(&mut *c, 21);
    if !word(&*c.source, method.start, method.end, &len_name) { fail(&mut *c); }
    return;
}
fn region_length(c: &mut Compiler, binding: Binding) -> Value {
    expect_length_call(&mut *c);
    if c.error != 0 { return invalid(); }
    if is_slice(binding.ty) {
        let view = load(&mut *c, binding.slot, binding.ty);
        return extract_field(&mut *c, view, 1, 1);
    }
    let length = array_count(binding.ty);
    return constant(&mut *c, 1, length.to_i64());
}
fn enum_literal(c: &mut Compiler, index: i32, depth: i32) -> Value {
    if index < 0 { fail(&mut *c); return invalid(); }
    let row = c.records[index];
    if !row.tagged { fail(&mut *c); return invalid(); }
    expect(&mut *c, 45);
    let name = c.cursor;
    expect(&mut *c, 1);
    return enum_value(&mut *c, index, name, depth);
}
fn enum_value(c: &mut Compiler, index: i32, name: i32, depth: i32) -> Value {
    let row = c.records[index];
    let variant = record_field(&*c, row, name);
    if variant < 0 { fail(&mut *c); return invalid(); }
    let field = c.fields[row.first_field + variant];
    let tag = constant(&mut *c, 1, variant.to_i64());
    let tagged = insert_field(
        &mut *c, Value { ty: record_type(index), id: -1 }, tag, 0
    );
    if field.ty == 3 { return tagged; }
    expect(&mut *c, 20);
    let payload = expression(&mut *c, 1, depth + 1);
    expect(&mut *c, 21);
    if payload.ty != field.ty { fail(&mut *c); return invalid(); }
    return insert_field(&mut *c, tagged, payload, variant + 1);
}
fn record_literal(c: &mut Compiler, index: i32, depth: i32) -> Value {
    let row = c.records[index];
    let owner = c.functions[c.current];
    if row.tagged || row.vector_element != 0 || index == c.byte_buffer || index == c.file_owner {
        fail(&mut *c); return invalid();
    }
    let mut seen = new::<bool>();
    while len(&seen) < row.field_count {
        if !grown(try_push(&mut seen, false)) { c.error = 68; return invalid(); }
    }
    expect(&mut *c, 22);
    let mut count = 0;
    let mut aggregate = Value { ty: record_type(index), id: -1 };
    while kind(&*c) != 23 && c.error == 0 {
        let field = visible_field(&*c, owner.source_module, row, c.cursor);
        expect(&mut *c, 1); expect(&mut *c, 24);
        if field < 0 || seen[field] { fail(&mut *c); return invalid(); }
        let descriptor = c.fields[row.first_field + field];
        let value = expression(&mut *c, 1, depth + 1);
        if value.ty != descriptor.ty { fail(&mut *c); return invalid(); }
        seen[field] = true;
        aggregate = insert_field(&mut *c, aggregate, value, field);
        count = count + 1;
        if kind(&*c) != 23 { expect(&mut *c, 26); }
    }
    expect(&mut *c, 23);
    if count != row.field_count { fail(&mut *c); return invalid(); }
    return aggregate;
}

fn field_path(c: &mut Compiler, binding: Binding) -> FieldPath {
    let owner = c.functions[c.current];
    let mut path = FieldPath { code: 1i64, depth: 0, ty: record_value_type(binding.ty), pointer: -1 };
    while kind(&*c) == 43 && c.error == 0 {
        if is_array(path.ty) || is_value_scalar(path.ty) { return path; }
        if !is_record(path.ty) { fail(&mut *c); return path; }
        let row = c.records[record_index(path.ty)];
        if row.vector_element != 0 { return path; }
        if path.depth >= 8 { c.error = 68; return path; }
        if row.tagged { fail(&mut *c); return path; }
        expect(&mut *c, 43);
        let field = visible_field(&*c, owner.source_module, row, c.cursor);
        expect(&mut *c, 1);
        if field < 0 || c.error != 0 { fail(&mut *c); return path; }
        if path.depth == 0 {
            path.pointer = crate::emit::record_field_address(&mut *c, binding, field);
        } else {
            let parent = path.ty;
            let pointer = path.pointer;
            path.pointer = crate::emit::field_address(&mut *c, parent, pointer, false, field);
        }
        let descriptor = c.fields[row.first_field + field];
        path.ty = descriptor.ty;
        path.code = path.code * 64i64 + field.to_i64();
        path.depth = path.depth + 1;
    }
    return path;
}

fn vector_field_reference(c: &mut Compiler, binding: Binding, path: FieldPath) -> Value {
    let pointer_type = record_reference(path.ty, false);
    if path.depth > 0 { return Value { ty: pointer_type, id: path.pointer }; }
    return borrow_record(&mut *c, binding, pointer_type);
}

fn indexed_field_value(c: &mut Compiler, binding: Binding, position: i32,
    path: FieldPath, element: i32, depth: i32) -> Value {
    if kind(&*c) == 43 {
        expect_length_call(&mut *c);
        if c.error != 0 { return invalid(); }
        if is_array(path.ty) {
            let count = array_count(path.ty);
            return constant(&mut *c, 1, count.to_i64());
        }
        let buffer = vector_field_reference(&mut *c, binding, path);
        return crate::emit::vector_operation(&mut *c, 1, buffer, invalid(), invalid(), invalid());
    }
    expect(&mut *c, 51);
    let index = expression(&mut *c, 1, depth + 1);
    expect(&mut *c, 52);
    let target = c.vars[position];
    if c.error != 0 || index.ty != 1 || !target.available
        || !access_allowed(&*c, position, path.code, path.depth, false) {
        fail(&mut *c); return invalid();
    }
    if is_array(path.ty) {
        let address = crate::emit::array_address(&mut *c, path.ty, path.pointer, false, index);
        return crate::emit::load_element(&mut *c, address, element);
    }
    let buffer = vector_field_reference(&mut *c, binding, path);
    let pointer = vector_index(&mut *c, buffer, index, element);
    return crate::emit::vector_load(&mut *c, pointer, element);
}

fn field_value(c: &mut Compiler, binding: Binding, position: i32, depth: i32) -> Value {
    let path = field_path(&mut *c, binding);
    if c.error != 0 || !access_allowed(&*c, position, path.code, path.depth, false) {
        fail(&mut *c); return invalid();
    }
    let mut element = vector_element(&*c, path.ty);
    if is_array(path.ty) { element = array_element(path.ty); }
    if element != 0 { return indexed_field_value(&mut *c, binding, position, path, element, depth); }
    if !is_value_scalar(path.ty) { fail(&mut *c); return invalid(); }
    return crate::emit::load_element(&mut *c, path.pointer, path.ty);
}

fn moves_on_read(c: &Compiler, ty: i32) -> bool {
    if is_array(ty) { return true; }
    if is_record(ty) {
        let row = c.records[record_index(ty)];
        return !row.copy;
    }
    return false;
}
fn vector_binding_index(c: &mut Compiler, binding: Binding, index: Value, element: i32) -> i32 {
    let pointer_type = record_reference(record_value_type(binding.ty), false);
    let buffer = borrow_record(&mut *c, binding, pointer_type);
    return vector_index(&mut *c, buffer, index, element);
}
fn named_value(c: &mut Compiler, depth: i32) -> Value {
    let name = c.cursor;
    c.cursor = c.cursor + 1;
    let owner = c.functions[c.current];
    if kind(&*c) == 45 {
        let function_id = function_binding(&*c, owner.source_module, name);
        if function_id == vector_operation_binding(0) { return vector_constructor(&mut *c); }
        let index = record_binding(&*c, owner.source_module, name);
        return enum_literal(&mut *c, index, depth);
    }
    if kind(&*c) == 20 {
        let target = function_binding(&*c, owner.source_module, name);
        return called(&mut *c, target, depth);
    }
    let position = local(&*c, name);
    if kind(&*c) == 22 {
        let separator = token(&*c, c.cursor + 2);
        if position < 0 || separator.kind == 24 {
        let index = record_binding(&*c, owner.source_module, name);
            if index >= 0 { return record_literal(&mut *c, index, depth); }
        }
    }
    if position < 0 { fail(&mut *c); return invalid(); }
    let binding = c.vars[position];
    if !binding.available { fail(&mut *c); return invalid(); }
    if (is_record(binding.ty) || is_record_reference(binding.ty)) && kind(&*c) == 43 {
        return field_value(&mut *c, binding, position, depth);
    }
    if !access_allowed(&*c, position, 1i64, 0, false) { fail(&mut *c); return invalid(); }
    if kind(&*c) == 51 {
        let vector_item = vector_element(&*c, record_value_type(binding.ty));
        if vector_item == 0 && !is_array(binding.ty) && !is_slice(binding.ty) {
            fail(&mut *c); return invalid();
        }
        expect(&mut *c, 51);
        let index = expression(&mut *c, 1, depth + 1);
        expect(&mut *c, 52);
        let target = c.vars[position];
        if index.ty != 1 || !target.available { fail(&mut *c); return invalid(); }
        if vector_item != 0 {
            let selected = vector_binding_index(&mut *c, binding, index, vector_item);
            return crate::emit::vector_load(&mut *c, selected, vector_item);
        }
        if is_slice(binding.ty) { return crate::emit::slice_index(&mut *c, binding, index); }
        return crate::emit::array_index(&mut *c, binding, index);
    }
    if (is_array(binding.ty) || is_slice(binding.ty)) && kind(&*c) == 43 {
        return region_length(&mut *c, binding);
    }
    if is_slice(binding.ty) { fail(&mut *c); return invalid(); }
    if is_record_reference(binding.ty) { fail(&mut *c); return invalid(); }
    if moves_on_read(&*c, binding.ty) {
        // An outer binding must remain available for the next loop iteration.
        if position < c.loop_move_floor || !access_allowed(&*c, position, 1i64, 0, true) {
            fail(&mut *c); return invalid();
        }
        set_available(&mut *c, position, false);
    }
    let value = load(&mut *c, binding.slot, binding.ty);
    if needs_drop(&*c, binding.ty) {
        emit_store(&mut *c, binding.slot, Value { ty: binding.ty, id: -1 });
    }
    return value;
}
fn array_literal(c: &mut Compiler, depth: i32) -> Value {
    expect(&mut *c, 51);
    let mut element = 0;
    let mut values = new::<Value>();
    while kind(&*c) != 52 && c.error == 0 {
        if len(&values) >= 1024 { c.error = 68; return invalid(); }
        let value = expression(&mut *c, 1, depth + 1);
        if element == 0 { element = value.ty; }
        if !is_value_scalar(element) || value.ty != element { fail(&mut *c); return invalid(); }
        if !grown(try_push(&mut values, value)) { c.error = 68; return invalid(); }
        if kind(&*c) != 52 { expect(&mut *c, 26); }
    }
    expect(&mut *c, 52);
    let count = len(&values);
    if count == 0 { fail(&mut *c); return invalid(); }
    let mut array = Value { ty: array_type(element, count), id: -1 };
    let mut index = 0;
    while index < count && c.error == 0 {
        array = insert_field(&mut *c, array, values[index], index);
        index = index + 1;
    }
    return array;
}
fn prefix(c: &mut Compiler, depth: i32) -> Value {
    if c.error != 0 { return invalid(); }
    let start = c.cursor;
    let first = kind(&*c);
    let mut value = primary(&mut *c, depth);
    if first != 1 && first != 20 && first != 44 { return value; }
    let mut steps = depth;
    while c.error == 0 && kind(&*c) == 43 {
        if steps >= 64 { c.error = 68; return invalid(); }
        let named = first == 1 && c.cursor == start + 1;
        value = convert_value(&mut *c, value, named);
        steps = steps + 1;
    }
    return value;
}
fn primary(c: &mut Compiler, depth: i32) -> Value {
    if c.error != 0 { return invalid(); }
    if depth > 64 { c.error = 68; return invalid(); }
    let t = token(&*c, c.cursor);
    if t.kind == 30 {
        c.cursor = c.cursor + 1;
        let next = token(&*c, c.cursor);
        if next.kind == 2 || next.kind == 49 || next.kind == 74 || next.kind == 76 {
            c.cursor = c.cursor + 1;
            let mut ty = 1;
            if next.kind == 49 { ty = 5; }
            if next.kind == 74 { ty = 9; }
            if next.kind == 76 { ty = 10; }
            return constant(&mut *c, ty, next.value);
        }
        let negative_operand = prefix(&mut *c, depth + 1);
        if floating(negative_operand.ty) { return crate::emit::float_negate(&mut *c, negative_operand); }
        if !signed_integer(negative_operand.ty) { fail(&mut *c); return invalid(); }
        let zero = constant(&mut *c, negative_operand.ty, 0i64);
        return binary(&mut *c, 30, zero, negative_operand);
    }
    if t.kind == 34 {
        c.cursor = c.cursor + 1;
        let not_operand = prefix(&mut *c, depth + 1);
        if not_operand.ty != 2 { fail(&mut *c); return invalid(); }
        return crate::emit::negate_bool(&mut *c, not_operand);
    }
    if t.kind == 68 {
        c.cursor = c.cursor + 1;
        let inverted = prefix(&mut *c, depth + 1);
        if !integer_type(inverted.ty) { fail(&mut *c); return invalid(); }
        let all_bits = constant(&mut *c, inverted.ty, -1i64);
        return binary(&mut *c, 67, inverted, all_bits);
    }
    if t.kind == 80 || t.kind == 82 {
        c.cursor = c.cursor + 1;
        if t.kind == 80 { return constant(&mut *c, 12, t.value); }
        return constant(&mut *c, 13, t.value);
    }
    let next_token = token(&*c, c.cursor + 1);
    if t.kind == 1 && (t.value == 12i64 || t.value == 13i64) && next_token.kind == 45 {
        let from_bits = b"from_bits";
        let scalar = t.value;
        let ty = scalar.to_i32_checked();
        c.cursor = c.cursor + 1;
        expect(&mut *c, 45);
        let constructor = token(&*c, c.cursor);
        expect(&mut *c, 1);
        if c.error != 0 || !word(&*c.source, constructor.start, constructor.end, &from_bits) {
            fail(&mut *c); return invalid();
        }
        expect(&mut *c, 20);
        let value = expression(&mut *c, 1, depth + 1);
        expect(&mut *c, 21);
        if value.ty != ty - 5 { fail(&mut *c); return invalid(); }
        return Value { ty: ty, id: value.id };
    }
    if t.kind == 74 || t.kind == 76 || t.kind == 78 {
        if (t.kind == 74 && t.value == -128i64) || (t.kind == 76 && t.value == -32768i64) {
            fail(&mut *c); return invalid();
        }
        c.cursor = c.cursor + 1;
        let small_type = 9 + (t.kind - 74) / 2;
        return constant(&mut *c, small_type, 0i64 - t.value);
    }
    if t.kind == 2 || t.kind == 49 {
        let mut ty = 1;
        if t.kind == 49 { ty = 5; }
        if (ty == 1 && t.value == -2147483648i64) || t.value == -9223372036854775808i64 {
            fail(&mut *c); return invalid();
        }
        c.cursor = c.cursor + 1;
        return constant(&mut *c, ty, 0i64 - t.value);
    }
    if t.kind == 17 {
        c.cursor = c.cursor + 1;
        return constant(&mut *c, 4, t.value);
    }
    if t.kind == 59 {
        c.cursor = c.cursor + 1;
        return constant(&mut *c, 6, t.value);
    }
    if t.kind == 72 {
        c.cursor = c.cursor + 1;
        return constant(&mut *c, 8, t.value);
    }
    if t.kind == 61 {
        c.cursor = c.cursor + 1;
        return constant(&mut *c, 7, t.value);
    }
    if t.kind == 50 {
        let index = c.cursor;
        c.cursor = c.cursor + 1;
        return crate::emit::byte_literal(index, t.decoded_length);
    }
    if t.kind == 12 || t.kind == 13 {
        c.cursor = c.cursor + 1;
        let mut boolean_literal = 0i64;
        if t.kind == 12 { boolean_literal = 1i64; }
        return constant(&mut *c, 2, boolean_literal);
    }
    if t.kind == 20 {
        c.cursor = c.cursor + 1;
        if kind(&*c) == 21 {
            c.cursor = c.cursor + 1;
            return Value { ty: 3, id: -1 };
        }
        let parenthesized = expression(&mut *c, 1, depth + 1);
        expect(&mut *c, 21);
        return parenthesized;
    }
    if t.kind == 51 { return array_literal(&mut *c, depth); }
    if t.kind == 44 { return qualified_value(&mut *c, depth); }
    if t.kind == 1 { return named_value(&mut *c, depth); }
    fail(&mut *c); return invalid();
}
fn short_circuit(c: &mut Compiler, op: i32, left: Value, rank: i32, depth: i32) -> Value {
    if left.ty != 2 { fail(&mut *c); return invalid(); }
    let slot = emit_slot(&mut *c, 2);
    let rhs = new_label(&mut *c);
    let shortcut = new_label(&mut *c);
    let merge = new_label(&mut *c);
    if op == 41 { conditional(&mut *c, left, rhs, shortcut); }
    else { conditional(&mut *c, left, shortcut, rhs); }
    emit_label(&mut *c, shortcut);
    let mut bit = 0i64;
    if op == 42 { bit = 1i64; }
    let value = constant(&mut *c, 2, bit);
    emit_store(&mut *c, slot, value);
    emit_branch(&mut *c, merge);
    emit_label(&mut *c, rhs);
    let right = expression(&mut *c, rank + 1, depth + 1);
    if right.ty != 2 { fail(&mut *c); return invalid(); }
    emit_store(&mut *c, slot, right);
    emit_branch(&mut *c, merge);
    emit_label(&mut *c, merge);
    return load(&mut *c, slot, 2);
}
pub fn expression(c: &mut Compiler, minimum: i32, depth: i32) -> Value {
    if depth > 64 { c.error = 68; return invalid(); }
    let mut left = prefix(&mut *c, depth);
    while c.error == 0 {
        let op = infix(&*c);
        let rank = precedence(op);
        if rank < minimum || rank == 0 { return left; }
        c.cursor = c.cursor + 1;
        if op == 41 || op == 42 {
            left = short_circuit(&mut *c, op, left, rank, depth);
            continue;
        }
        let shifting = op == 69 || op == 70;
        if shifting { c.cursor = c.cursor + 1; }
        let right = expression(&mut *c, rank + 1, depth + 1);
        if shifting {
            if !integer_type(left.ty) || !integer_type(right.ty) { fail(&mut *c); return invalid(); }
            left = crate::emit::shift(&mut *c, op, left, right);
            continue;
        }
        if left.ty != right.ty || left.ty == 3 || left.ty == 0
            || is_array(left.ty) || is_record(left.ty) { fail(&mut *c); return invalid(); }
        if floating(left.ty) {
            if op < 29 || op > 40 || op == 34 { fail(&mut *c); return invalid(); }
            left = crate::emit::float_operation(&mut *c, op, left, right);
            continue;
        }
        if left.ty == 6 && ((op >= 29 && op <= 33) || (op >= 65 && op <= 67)) {
            fail(&mut *c); return invalid();
        }
        if op != 35 && op != 36 && !integer_type(left.ty) && left.ty != 6 {
            fail(&mut *c); return invalid();
        }
        left = binary(&mut *c, op, left, right);
    }
    return invalid();
}
fn destructure(c: &mut Compiler) -> () {
    let owner = c.functions[c.current];
    let index = record_binding(&*c, owner.source_module, c.cursor);
    if index < 0 { fail(&mut *c); return; }
    let row = c.records[index];
    if row.tagged || row.vector_element != 0 || index == c.byte_buffer || index == c.file_owner {
        fail(&mut *c); return;
    }
    expect(&mut *c, 1);
    expect(&mut *c, 22);
    let mut destinations = new::<i32>();
    while len(&destinations) < row.field_count {
        if !grown(try_push(&mut destinations, -1)) { c.error = 68; return; }
    }
    let mut count = 0;
    while kind(&*c) != 23 && c.error == 0 {
        let field_name = c.cursor;
        let field = visible_field(&*c, owner.source_module, row, field_name);
        expect(&mut *c, 1);
        if field < 0 || destinations[field] >= 0 { fail(&mut *c); return; }
        expect(&mut *c, 24);
        let name = c.cursor;
        expect(&mut *c, 1);
        destinations[field] = name;
        count = count + 1;
        if kind(&*c) != 23 { expect(&mut *c, 26); }
    }
    expect(&mut *c, 23);
    expect(&mut *c, 28);
    if count != row.field_count { fail(&mut *c); return; }
    let aggregate = expression(&mut *c, 1, 0);
    expect(&mut *c, 25);
    if c.error != 0 || aggregate.ty != record_type(index) { fail(&mut *c); return; }
    for field in 0..row.field_count {
        let descriptor = c.fields[row.first_field + field];
        let value = extract_field(&mut *c, aggregate, field, descriptor.ty);
        let slot = emit_slot(&mut *c, value.ty);
        bind(&mut *c, destinations[field], value.ty, false, slot);
        emit_store(&mut *c, slot, value);
    }
    return;
}
fn declared(c: &mut Compiler) -> () {
    expect(&mut *c, 4);
    let next = token(&*c, c.cursor + 1);
    if kind(&*c) == 1 && next.kind == 22 { destructure(&mut *c); return; }
    let mut writable = false;
    if kind(&*c) == 5 { writable = true; c.cursor = c.cursor + 1; }
    let name = c.cursor;
    expect(&mut *c, 1);
    let mut expected = 0;
    if kind(&*c) == 24 {
        c.cursor = c.cursor + 1;
        let owner = c.functions[c.current];
        expected = parse_type(&mut *c, owner.source_module);
    }
    expect(&mut *c, 28);
    let initializer = c.cursor;
    let mut value = invalid();
    let after = token(&*c, initializer + 1);
    if is_array(expected) && array_count(expected) == 0 && kind(&*c) == 51 && after.kind == 52 {
        c.cursor = c.cursor + 2;
        value = Value { ty: expected, id: -1 };
    } else if kind(&*c) == 65 {
        if writable { fail(&mut *c); return; }
        value = borrow_slice(&mut *c, expected, 0, true);
        if c.error != 0 { return; }
    } else {
        value = expression(&mut *c, 1, 0);
    }
    if expected != 0 && value.ty != expected {
        if c.error == 0 { c.cursor = initializer; }
        fail(&mut *c); return;
    }
    expect(&mut *c, 25);
    let slot = emit_slot(&mut *c, value.ty);
    bind(&mut *c, name, value.ty, writable, slot);
    emit_store(&mut *c, slot, value);
    return;
}
fn assigned(c: &mut Compiler) -> () {
    let name = c.cursor;
    let position = local(&*c, name);
    if position < 0 { fail(&mut *c); return; }
    let binding = c.vars[position];
    if !binding.writable || !access_allowed(&*c, position, 1i64, 0, true) { fail(&mut *c); return; }
    c.cursor = c.cursor + 2;
    let initializer = c.cursor;
    let value = expression(&mut *c, 1, 0);
    if value.ty != binding.ty {
        if c.error == 0 { c.cursor = initializer; }
        fail(&mut *c); return;
    }
    expect(&mut *c, 25);
    drop_owner(&mut *c, binding.ty, binding.slot);
    set_available(&mut *c, position, true);
    emit_store(&mut *c, binding.slot, value);
    return;
}
fn assign_field(c: &mut Compiler) -> () {
    let position = local(&*c, c.cursor);
    if position < 0 { fail(&mut *c); return; }
    let binding = c.vars[position];
    let borrowed = is_mutable_record_reference(binding.ty);
    if !borrowed && (!binding.writable || !is_record(binding.ty)) { fail(&mut *c); return; }
    c.cursor = c.cursor + 1;
    let path = field_path(&mut *c, binding);
    expect(&mut *c, 28);
    if c.error != 0 || !is_value_scalar(path.ty) { fail(&mut *c); return; }
    let value = expression(&mut *c, 1, 0);
    if value.ty != path.ty { fail(&mut *c); return; }
    expect(&mut *c, 25);
    let target = c.vars[position];
    if !target.available || !access_allowed(&*c, position, path.code, path.depth, true) { fail(&mut *c); return; }
    crate::emit::store_element(&mut *c, path.pointer, value);
    return;
}
fn field_assignment_position(c: &Compiler) -> i32 {
    let mut index = c.cursor + 1;
    let mut depth = 0;
    while depth < 8 {
        let mark = token(&*c, index);
        if mark.kind == 28 || mark.kind == 51 { return index; }
        if mark.kind != 43 { return -1; }
        let name = token(&*c, index + 1);
        if name.kind != 1 { return -1; }
        index = index + 2;
        depth = depth + 1;
    }
    let mark = token(&*c, index);
    if mark.kind == 28 || mark.kind == 51 { return index; }
    return -1;
}
fn index_assignment_end(c: &Compiler, open: i32) -> i32 {
    let mut at = open + 1;
    let mut depth = 1;
    while depth > 0 {
        let current = token(&*c, at);
        if current.kind == 0 || current.kind == 23 || current.kind == 25 { return -1; }
        if current.kind == 51 { depth = depth + 1; }
        if current.kind == 52 { depth = depth - 1; }
        at = at + 1;
    }
    let following = token(&*c, at);
    if following.kind == 28 { return at - 1; }
    return -1;
}
fn parse_indexed_assignment(c: &mut Compiler, open: i32, end: i32, element: i32) -> IndexedAssignment {
    let rejected = IndexedAssignment { index: invalid(), item: invalid() };
    // Oxid evaluates the replacement value before the index.
    c.cursor = end + 2;
    let item = expression(&mut *c, 1, 0);
    if item.ty != element { fail(&mut *c); return rejected; }
    expect(&mut *c, 25);
    if c.error != 0 { return rejected; }
    let continuation = c.cursor;
    c.cursor = open + 1;
    let index = expression(&mut *c, 1, 0);
    if index.ty != 1 || c.cursor != end { fail(&mut *c); return rejected; }
    c.cursor = continuation;
    return IndexedAssignment { index: index, item: item };
}
fn index_assignment(c: &mut Compiler, end: i32) -> () {
    let position = local(&*c, c.cursor);
    if position < 0 { fail(&mut *c); return; }
    let binding = c.vars[position];
    let view = is_mutable_slice(binding.ty);
    let vector_item = vector_element(&*c, record_value_type(binding.ty));
    let mut element = 0;
    if view { element = slice_element(binding.ty); }
    else if vector_item != 0 {
        let mut writable = binding.writable;
        if is_record_reference(binding.ty) { writable = is_mutable_record_reference(binding.ty); }
        if !writable { fail(&mut *c); return; }
        element = vector_item;
    }
    else {
        if !binding.writable || !is_array(binding.ty) { fail(&mut *c); return; }
        element = array_element(binding.ty);
    }
    let open = c.cursor + 1;
    let pair = parse_indexed_assignment(&mut *c, open, end, element);
    if c.error != 0 { return; }
    let IndexedAssignment { index: index, item: item } = pair;
    let target = c.vars[position];
    if !target.available || !access_allowed(&*c, position, 1i64, 0, true) { fail(&mut *c); return; }
    if vector_item != 0 {
        let pointer = vector_binding_index(&mut *c, binding, index, vector_item);
        crate::emit::vector_store(&mut *c, pointer, item);
    } else if view { crate::emit::slice_store(&mut *c, binding, index, item); }
    else { crate::emit::array_store(&mut *c, binding, index, item); }
    return;
}
fn indexed_field_assignment(c: &mut Compiler, open: i32, end: i32) -> () {
    let position = local(&*c, c.cursor);
    if position < 0 { fail(&mut *c); return; }
    let binding = c.vars[position];
    let borrowed = is_mutable_record_reference(binding.ty);
    if !borrowed && (!binding.writable || !is_record(binding.ty)) { fail(&mut *c); return; }
    c.cursor = c.cursor + 1;
    let path = field_path(&mut *c, binding);
    let mut element = vector_element(&*c, path.ty);
    if is_array(path.ty) { element = array_element(path.ty); }
    if c.error != 0 || element == 0 || c.cursor != open { fail(&mut *c); return; }
    let pair = parse_indexed_assignment(&mut *c, open, end, element);
    let target = c.vars[position];
    if c.error != 0 || !target.available || !access_allowed(&*c, position, path.code, path.depth, true) {
        fail(&mut *c); return;
    }
    let IndexedAssignment { index: index, item: item } = pair;
    if is_array(path.ty) {
        let address = crate::emit::array_address(&mut *c, path.ty, path.pointer, false, index);
        crate::emit::store_element(&mut *c, address, item);
        return;
    }
    let buffer = vector_field_reference(&mut *c, binding, path);
    let pointer = vector_index(&mut *c, buffer, index, element);
    crate::emit::vector_store(&mut *c, pointer, item);
    return;
}
fn if_statement(c: &mut Compiler, break_to: i32, continue_to: i32, depth: i32) -> () {
    if depth > 64 { c.error = 68; return; }
    expect(&mut *c, 7);
    let before = c.live;
    let condition = expression(&mut *c, 1, 0);
    if condition.ty != 2 { fail(&mut *c); return; }
    let initial = availability(&mut *c);
    let yes = new_label(&mut *c);
    let no = new_label(&mut *c);
    let merge = new_label(&mut *c);
    conditional(&mut *c, condition, yes, no);
    emit_label(&mut *c, yes); c.live = before;
    block(&mut *c, break_to, continue_to, depth + 1);
    let left_falls = c.live;
    let left = availability(&mut *c);
    restore_availability(&mut *c, &initial);
    emit_branch(&mut *c, merge);
    emit_label(&mut *c, no); c.live = before;
    if kind(&*c) == 8 {
        c.cursor = c.cursor + 1;
        if kind(&*c) == 7 { if_statement(&mut *c, break_to, continue_to, depth + 1); }
        else { block(&mut *c, break_to, continue_to, depth + 1); }
    }
    let right_falls = c.live;
    if left_falls && c.error == 0 {
        if right_falls { intersect_availability(&mut *c, &left); }
        else { restore_availability(&mut *c, &left); }
    }
    emit_branch(&mut *c, merge);
    emit_label(&mut *c, merge);
    c.live = left_falls || right_falls;
    return;
}
fn match_variant(c: &mut Compiler, row: Record, type_index: i32) -> i32 {
    let owner = c.functions[c.current];
    let mut arm_type = -1;
    let mut name = c.cursor;
    if kind(&*c) == 44 {
        let first = c.cursor + 2;
        name = path_name(&mut *c);
        arm_type = qualified_enum(&*c, first, name, owner.source_module);
    } else {
        arm_type = record_binding(&*c, owner.source_module, c.cursor);
        expect(&mut *c, 1); expect(&mut *c, 45);
        name = c.cursor;
        expect(&mut *c, 1);
    }
    let variant = record_field(&*c, row, name);
    if arm_type != type_index || variant < 0 { fail(&mut *c); return -1; }
    return variant;
}
fn match_payload(c: &mut Compiler, aggregate: Value, variant: i32, ty: i32) -> () {
    if ty == 3 { return; }
    expect(&mut *c, 20);
    let binding = c.cursor;
    expect(&mut *c, 1);
    expect(&mut *c, 21);
    if c.error != 0 { return; }
    let name = token(&*c, binding);
    let discard = b"_";
    if word(&*c.source, name.start, name.end, &discard) { fail(&mut *c); return; }
    let payload = extract_field(&mut *c, aggregate, variant + 1, ty);
    let slot = emit_slot(&mut *c, ty);
    bind(&mut *c, binding, ty, false, slot);
    emit_store(&mut *c, slot, payload);
    return;
}
fn match_statement(c: &mut Compiler, break_to: i32, continue_to: i32, depth: i32) -> () {
    let unreachable = b"  unreachable\n";
    expect(&mut *c, 63);
    let was_live = c.live;
    // Finish the move or call before recording the shared state of all arms.
    let aggregate = expression(&mut *c, 1, 0);
    if c.error != 0 { return; }
    if !is_record(aggregate.ty) { fail(&mut *c); return; }
    let type_index = record_index(aggregate.ty);
    let row = c.records[type_index];
    if !row.tagged { fail(&mut *c); return; }
    expect(&mut *c, 22);

    let mut labels = new::<i32>();
    let mut seen = new::<bool>();
    for variant in 0..row.field_count {
        let label = new_label(&mut *c);
        if !grown(try_push(&mut labels, label)) || !grown(try_push(&mut seen, false)) {
            c.error = 68; return;
        }
    }
    let tag = extract_field(&mut *c, aggregate, 0, 1);
    let bad_tag = new_label(&mut *c);
    let merge = new_label(&mut *c);
    crate::emit::enum_switch(&mut *c, tag, &labels, bad_tag);

    let incoming = availability(&mut *c);
    let locals = len(&incoming);
    let mut outgoing = new::<bool>();
    let mut falls_through = false;
    let mut count = 0;
    while kind(&*c) != 23 && c.error == 0 {
        let variant = match_variant(&mut *c, row, type_index);
        if variant < 0 || seen[variant] { fail(&mut *c); return; }
        seen[variant] = true;
        count = count + 1;
        restore_availability(&mut *c, &incoming);
        emit_label(&mut *c, labels[variant]);
        c.live = was_live;
        let payload = c.fields[row.first_field + variant];
        match_payload(&mut *c, aggregate, variant, payload.ty);
        expect(&mut *c, 64);
        block(&mut *c, break_to, continue_to, depth + 1);
        drop_locals(&mut *c, locals);
        truncate(&mut *c.vars, locals);
        if c.live && c.error == 0 {
            if falls_through { intersect_availability(&mut *c, &outgoing); }
            outgoing = availability(&mut *c);
            falls_through = true;
        }
        emit_branch(&mut *c, merge);
        if kind(&*c) != 23 { expect(&mut *c, 26); }
    }
    expect(&mut *c, 23);
    if count != row.field_count { fail(&mut *c); return; }
    emit_label(&mut *c, bad_tag);
    append(&mut *c, 2, &unreachable);
    emit_label(&mut *c, merge);
    if falls_through { restore_availability(&mut *c, &outgoing); }
    c.live = falls_through;
    return;
}
fn while_statement(c: &mut Compiler, depth: i32) -> () {
    expect(&mut *c, 9);
    let before = c.live;
    let initial = availability(&mut *c);
    let previous_floor = c.loop_move_floor;
    c.loop_move_floor = len(&*c.vars);
    let condition_label = new_label(&mut *c);
    let body_label = new_label(&mut *c);
    let end = new_label(&mut *c);
    emit_branch(&mut *c, condition_label);
    emit_label(&mut *c, condition_label);
    let condition = expression(&mut *c, 1, 0);
    if condition.ty != 2 { fail(&mut *c); return; }
    conditional(&mut *c, condition, body_label, end);
    emit_label(&mut *c, body_label); c.live = before;
    block(&mut *c, end, condition_label, depth + 1);
    emit_branch(&mut *c, condition_label);
    emit_label(&mut *c, end); c.live = before;
    restore_availability(&mut *c, &initial);
    c.loop_move_floor = previous_floor;
    return;
}
fn for_statement(c: &mut Compiler, depth: i32) -> () {
    expect(&mut *c, 55);
    let name = c.cursor;
    expect(&mut *c, 1); expect(&mut *c, 56);
    let first = expression(&mut *c, 1, 0);
    expect(&mut *c, 57);
    let limit = expression(&mut *c, 1, 0);
    let ty = first.ty;
    if ty != limit.ty || !integer_type(ty) { fail(&mut *c); return; }

    let before = c.live;
    let slot = emit_slot(&mut *c, ty);
    emit_store(&mut *c, slot, first);
    let test = new_label(&mut *c);
    let body = new_label(&mut *c);
    let advance = new_label(&mut *c);
    let end = new_label(&mut *c);
    emit_branch(&mut *c, test);
    emit_label(&mut *c, test);
    let index = load(&mut *c, slot, ty);
    let has_next = binary(&mut *c, 37, index, limit);
    conditional(&mut *c, has_next, body, end);

    emit_label(&mut *c, body); c.live = before;
    let initial = availability(&mut *c);
    let saved = len(&*c.vars);
    let previous_floor = c.loop_move_floor;
    c.loop_move_floor = saved;
    bind(&mut *c, name, ty, false, slot);
    block(&mut *c, end, advance, depth + 1);
    truncate(&mut *c.vars, saved);
    emit_branch(&mut *c, advance);

    emit_label(&mut *c, advance);
    let one = constant(&mut *c, ty, 1i64);
    let next = binary(&mut *c, 29, index, one);
    emit_store(&mut *c, slot, next);
    emit_branch(&mut *c, test);
    emit_label(&mut *c, end); c.live = before;
    restore_availability(&mut *c, &initial);
    c.loop_move_floor = previous_floor;
    return;
}
fn drop_locals(c: &mut Compiler, floor: i32) -> () {
    if !uses_heap(&*c) || !c.live { return; }
    let mut index = len(&*c.vars);
    while index > floor {
        index = index - 1;
        let binding = c.vars[index];
        // A moved slot holds zeroed fields even at a branch join where
        // the same slot can still own an allocation on the other path.
        drop_owner(&mut *c, binding.ty, binding.slot);
    }
    return;
}

fn statement(c: &mut Compiler, break_to: i32, continue_to: i32, depth: i32) -> () {
    crate::emit::ensure(&mut *c);
    let k = kind(&*c);
    if k == 4 { declared(&mut *c); return; }
    if k == 7 { if_statement(&mut *c, break_to, continue_to, depth); return; }
    if k == 63 { match_statement(&mut *c, break_to, continue_to, depth); return; }
    if k == 9 { while_statement(&mut *c, depth); return; }
    if k == 55 { for_statement(&mut *c, depth); return; }
    if k == 22 { block(&mut *c, break_to, continue_to, depth + 1); return; }
    if k == 10 || k == 11 {
        if break_to < 0 || continue_to < 0 { fail(&mut *c); return; }
        c.cursor = c.cursor + 1; expect(&mut *c, 25);
        let floor = c.loop_move_floor;
        drop_locals(&mut *c, floor);
        if k == 10 { emit_branch(&mut *c, break_to); }
        else { emit_branch(&mut *c, continue_to); }
        c.live = false; return;
    }
    if k == 6 {
        c.cursor = c.cursor + 1;
        let value_start = c.cursor;
        let mut value = Value { ty: 3, id: -1 };
        // A return cannot carry a moved owner into another loop iteration.
        let return_floor = c.loop_move_floor;
        c.loop_move_floor = 0;
        if kind(&*c) != 25 { value = expression(&mut *c, 1, 0); }
        c.loop_move_floor = return_floor;
        expect(&mut *c, 25);
        let f = c.functions[c.current];
        if value.ty != f.result {
            if c.error == 0 { c.cursor = value_start; }
            fail(&mut *c); return;
        }
        drop_locals(&mut *c, 0);
        crate::emit::returned(&mut *c, value); return;
    }
    let next = token(&*c, c.cursor + 1);
    if k == 1 && next.kind == 28 { assigned(&mut *c); return; }
    if k == 1 && next.kind == 43 {
        let terminal = field_assignment_position(&*c);
        if terminal >= 0 {
            let mark = token(&*c, terminal);
            if mark.kind == 28 { assign_field(&mut *c); return; }
            let end = index_assignment_end(&*c, terminal);
            if end >= 0 { indexed_field_assignment(&mut *c, terminal, end); return; }
        }
    }
    if k == 1 && next.kind == 51 {
        let end = index_assignment_end(&*c, c.cursor + 1);
        if end >= 0 { index_assignment(&mut *c, end); return; }
    }
    let value = expression(&mut *c, 1, 0);
    expect(&mut *c, 25);
    if needs_drop(&*c, value.ty) {
        let temporary = emit_slot(&mut *c, value.ty);
        emit_store(&mut *c, temporary, value);
        drop_owner(&mut *c, value.ty, temporary);
    }
    return;
}
pub fn block(c: &mut Compiler, break_to: i32, continue_to: i32, depth: i32) -> () {
    if depth > 64 { c.error = 68; return; }
    expect(&mut *c, 22);
    let saved = len(&*c.vars);
    let saved_loans = len(&*c.loans);
    while kind(&*c) != 23 && c.error == 0 {
        if kind(&*c) == 0 { fail(&mut *c); return; }
        statement(&mut *c, break_to, continue_to, depth);
    }
    expect(&mut *c, 23);
    truncate(&mut *c.loans, saved_loans);
    drop_locals(&mut *c, saved);
    truncate(&mut *c.vars, saved);
    return;
}
pub fn bodies(c: &mut Compiler) -> () {
    let literal_bytes_0 = b"  store ";
    let literal_bytes_1 = b" %a";
    let literal_bytes_2 = b", ptr %s";
    let literal_bytes_3 = b"\n";
    let literal_bytes_4 = b"  unreachable\n";

    let mut i = 0;
    while i < len(&*c.functions) && c.error == 0 {
        let f = c.functions[i];
        c.error_module = f.source_module;
        c.current = i; c.cursor = f.begin; c.next_value = 0; c.next_label = 0;
        c.next_slot = 0; c.loop_move_floor = 0; c.live = true; c.terminated = false;
        truncate(&mut *c.vars, 0);
        let mut p = 0;
        while p < f.count && c.error == 0 {
            let parameter = c.params[f.params + p];
            let slot = emit_slot(&mut *c, parameter.ty);
            bind(&mut *c, parameter.name, parameter.ty, false, slot);
            if parameter.ty != 3 {
                append(&mut *c, 2, &literal_bytes_0); crate::emit::write_type(&mut *c, 2, parameter.ty, false);
                append(&mut *c, 2, &literal_bytes_1); crate::emit::number(&mut *c, 2, p);
                append(&mut *c, 2, &literal_bytes_2); crate::emit::number(&mut *c, 2, slot);
                append(&mut *c, 2, &literal_bytes_3);
            }
            p = p + 1;
        }
        block(&mut *c, -1, -1, 0);
        if c.cursor != f.end { fail(&mut *c); return; }
        if c.live {
            if f.result != 3 { fail(&mut *c); return; }
            drop_locals(&mut *c, 0);
            crate::emit::returned(&mut *c, Value { ty: 3, id: -1 });
        } else {
            if !c.terminated { append(&mut *c, 2, &literal_bytes_4); c.terminated = true; }
        }
        crate::emit::finish_function(&mut *c, i);
        i = i + 1;
    }
    return;
}
