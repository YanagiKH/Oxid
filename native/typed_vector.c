/* Private generated-program vector adapter. Included after the real vector
 * core and execution_heap. Scalar arguments are initialized typed byte extents;
 * no i128 or floating-point scalar crosses this C ABI by value. */
typedef struct {
    uint64_t remaining;
    oxid_vector transferred;
    uint64_t scalar;
    int32_t status;
    size_t result_bytes;
} oxid_vector_delivery;
_Static_assert(sizeof(oxid_vector_delivery) == 48, "vector delivery control");

#ifdef OXID_INDEXED_HEAP
static int vector_outside_allocations(const void *address, size_t bytes) {
    uintptr_t start = (uintptr_t)address;
    return !bytes || start > execution_index.last ||
        (start < execution_index.first && execution_index.first - start >= bytes);
}
#endif

/* Check both view outputs against every allocation in one traversal. The
 * second extent is empty for operations that publish only one result. */
static int vector_outputs_overlap_heap(const void *first, size_t first_size,
    const void *second, size_t second_size) {
    if (vector_overlaps(first, first_size, &execution_heap, sizeof execution_heap)
        || vector_overlaps(second, second_size, &execution_heap, sizeof execution_heap)) return 1;
#ifdef OXID_INDEXED_HEAP
    if (vector_overlaps(first, first_size, &execution_index, sizeof execution_index)
        || vector_overlaps(second, second_size, &execution_index, sizeof execution_index)) return 1;
    if (vector_outside_allocations(first, first_size)
        && vector_outside_allocations(second, second_size)) return 0;
#endif
    for (oxid_allocation *node = execution_heap.head; node; node = node->next) {
        uint64_t charge = node->capacity == OXID_VECTOR_NODE ? oxid_vector_node_charge(node)
#ifdef OXID_OWNED_VECTOR_RUNTIME
            : node->capacity == OXID_OWNED_VECTOR_NODE ? oxid_owned_vector_node_charge(node)
#endif
            : OXID_BYTEBUF_HEADER + oxid_payload_size(node->capacity);
        if (charge > SIZE_MAX || vector_overlaps(first, first_size, node, (size_t)charge)
            || vector_overlaps(second, second_size, node, (size_t)charge)) return 1;
    }
    return 0;
}
static int vector_heap_overlap(const void *pointer, size_t length) {
    return vector_outputs_overlap_heap(pointer, length, NULL, 0);
}
static int vector_output(const void *output, size_t bytes, const oxid_vector *value) {
    return output && !vector_heap_overlap(output, bytes)
        && (!value || !vector_overlaps(output, bytes, value, sizeof *value));
}
static size_t vector_result_bytes(int32_t operation) {
    if (operation < 0 || operation > 8) return 0;
    return operation == 0 || operation == 8 ? 16
        : operation == 1 || operation == 2 || operation == 7 ? 8 : 4;
}

/* Operation numbers are closed emitter facts: new/len/capacity/reserve/push/
 * extend/resize/truncate/take = 0..8. All result locations are preadmitted by
 * the compiler; these overlap checks additionally refuse malformed private
 * C caller roles before a return prepayment can modify initialized storage. */
int32_t __oxid_vector_operation(int32_t operation, uint32_t element,
    oxid_vector *value, int32_t count, const uint8_t *scalar,
    const uint8_t *source, int32_t source_count, uint64_t *fuel,
    void *result, uint64_t return_cost) {
    oxid_vector_delivery delivery;
    size_t width = vector_element_size(element), scalar_bytes = 0, source_bytes = 0;
    if (operation < 0 || operation > 8 || !width || !fuel
        || (uintptr_t)fuel % _Alignof(uint64_t)) return OXID_BUFFER_DESCRIPTOR;
    delivery.result_bytes = vector_result_bytes(operation);
    if (operation != 0 && (!value || (uintptr_t)value % _Alignof(oxid_vector))) return OXID_BUFFER_DESCRIPTOR;
    if (!vector_output(result, delivery.result_bytes, operation == 0 ? NULL : value)
        || vector_heap_overlap(fuel, sizeof *fuel)
        || vector_overlaps(result, delivery.result_bytes, fuel, sizeof *fuel)
        || (operation != 0 && vector_overlaps(value, sizeof *value, fuel, sizeof *fuel))) return OXID_BUFFER_DESCRIPTOR;
    if (operation == 4 || operation == 6) scalar_bytes = width;
    if (operation == 5 && source_count >= 0) {
        if ((size_t)source_count > SIZE_MAX / width) return OXID_BUFFER_BOUNDS;
        source_bytes = (size_t)source_count * width;
    }
    if ((scalar_bytes && !scalar) || (source_bytes && !source)
        || vector_overlaps(result, delivery.result_bytes, scalar, scalar_bytes)
        || vector_overlaps(result, delivery.result_bytes, source, source_bytes)
        || vector_overlaps(fuel, sizeof *fuel, scalar, scalar_bytes)
        || vector_overlaps(fuel, sizeof *fuel, source, source_bytes)) return OXID_BUFFER_DESCRIPTOR;
    if (operation != 0) {
        delivery.status = oxid_vector_validate(&execution_heap, value, element);
        if (delivery.status) return delivery.status;
    }
    if (*fuel < return_cost) return OXID_BUFFER_FUEL;
    delivery.remaining = *fuel - return_cost;
    *fuel = delivery.remaining;
    switch (operation) {
    case 0:
        delivery.transferred = (oxid_vector){0, 0, 0};
        memcpy(result, &delivery.transferred, 16);
        return 0;
    case 1: case 2:
        delivery.scalar = (uint32_t)(operation == 1 ? value->length : value->capacity);
        memcpy(result, &delivery.scalar, 8);
        return 0;
    case 3: delivery.status = oxid_vector_reserve(&execution_heap, value, element, count, fuel); break;
    case 4: delivery.status = oxid_vector_push(&execution_heap, value, element, scalar, fuel); break;
    case 5: delivery.status = oxid_vector_extend(&execution_heap, value, element, source, source_count, fuel); break;
    case 6: delivery.status = oxid_vector_resize(&execution_heap, value, element, count, scalar, fuel); break;
    case 7:
        delivery.status = oxid_vector_truncate(&execution_heap, value, element, count);
        if (delivery.status) return delivery.status;
        delivery.scalar = 0;
        memcpy(result, &delivery.scalar, 8);
        return 0;
    case 8:
        delivery.status = oxid_vector_take(&execution_heap, value, element, &delivery.transferred);
        if (delivery.status) return delivery.status;
        memcpy(result, &delivery.transferred, 16);
        return 0;
    default: return OXID_BUFFER_DESCRIPTOR;
    }
    if (delivery.status < 0) return delivery.status;
    /* Heap transaction/return admission has finished. Publishing the closed
     * status cannot allocate, fail, charge fuel, or inspect caller metadata. */
    memcpy(result, &delivery.status, 4);
    return 0;
}
int32_t __oxid_vector_operation_hosted(int32_t operation, uint32_t element,
    oxid_vector *value, int32_t count, const uint8_t *scalar,
    const uint8_t *source, int32_t source_count, uint64_t *fuel,
    void *result, uint64_t return_cost) {
    if (!fuel || (uintptr_t)fuel % _Alignof(uint64_t)
        || vector_heap_overlap(fuel, sizeof *fuel)) return OXID_BUFFER_DESCRIPTOR;
    size_t output_bytes=vector_result_bytes(operation), width=vector_element_size(element);
    if (!output_bytes || !width) return OXID_BUFFER_DESCRIPTOR;
    size_t scalar_bytes=operation==4 || operation==6 ? width : 0;
    size_t source_bytes=0;
    if (operation==5 && source_count>=0) {
        if ((size_t)source_count>SIZE_MAX/width) return OXID_BUFFER_BOUNDS;
        source_bytes=(size_t)source_count*width;
    }
    /* The fresh hosted budget must not erase the original caller-role checks:
     * it is still invalid to publish into or read operands from the fuel word. */
    if (vector_overlaps(fuel,sizeof *fuel,result,output_bytes)
        || (operation!=0 && vector_overlaps(fuel,sizeof *fuel,value,sizeof *value))
        || vector_overlaps(fuel,sizeof *fuel,scalar,scalar_bytes)
        || vector_overlaps(fuel,sizeof *fuel,source,source_bytes)) return OXID_BUFFER_DESCRIPTOR;
    uint64_t operation_budget = UINT64_MAX;
    return __oxid_vector_operation(operation, element, value, count, scalar, source,
        source_count, &operation_budget, result, return_cost);
}

/* These output extents are the existing paid native scalar/loan slots or the
 * one separately admitted reusable pointer scratch. Counts remain elements. */
int32_t __oxid_vector_view(const oxid_vector *value, uint32_t element,
    int32_t start, int32_t end, int32_t subrange, uint8_t **pointer, int32_t *length) {
    if (!value || (uintptr_t)value % _Alignof(oxid_vector) || !pointer || !length
        || vector_overlaps(pointer, sizeof *pointer, value, sizeof *value)
        || vector_overlaps(length, sizeof *length, value, sizeof *value)
        || vector_overlaps(pointer, sizeof *pointer, length, sizeof *length)
        || vector_outputs_overlap_heap(pointer, sizeof *pointer, length, sizeof *length))
        return OXID_BUFFER_DESCRIPTOR;
    /* Range lookup authenticates the descriptor before testing the bounds. */
    if (!subrange) { start = 0; end = value->length; }
    uint8_t *bytes;
    int32_t status = oxid_vector_range(&execution_heap, value, element, start, end, &bytes);
    if (status) return status;
    int32_t count = end - start;
    memcpy(pointer, &bytes, sizeof bytes);
    memcpy(length, &count, sizeof count);
    return 0;
}
int32_t __oxid_vector_index(const oxid_vector *value, uint32_t element,
    int32_t ordinal, uint8_t **pointer) {
    if (!value || (uintptr_t)value % _Alignof(oxid_vector)
        || !vector_output(pointer, sizeof *pointer, value)) return OXID_BUFFER_DESCRIPTOR;
    /* INT32_MAX cannot name an element. Pass an invalid range in that case
     * to retain descriptor-error priority without overflowing ordinal + 1. */
    int32_t end = ordinal == INT32_MAX ? -1 : ordinal + 1;
    uint8_t *bytes;
    int32_t status = oxid_vector_range(&execution_heap, value, element, ordinal, end, &bytes);
    if (status) return status;
    memcpy(pointer, &bytes, sizeof bytes);
    return 0;
}
int32_t __oxid_vector_length(const oxid_vector *value, uint32_t element, void *result) {
    if (!value || (uintptr_t)value % _Alignof(oxid_vector)
        || !vector_output(result, 8, value)) return OXID_BUFFER_DESCRIPTOR;
    int32_t status = oxid_vector_validate(&execution_heap, value, element);
    if (status) return status;
    uint64_t length = (uint32_t)value->length;
    memcpy(result, &length, sizeof length);
    return 0;
}

/* Record activations keep their nominal padded layout. Heap elements contain
 * only dense initialized scalar leaves. The immutable catalog owns both maps. */
static int vector_record_cell(const uint8_t *pointer, uint32_t element) {
    size_t width = vector_element_size(element);
    if (!width || !(element & OXID_VECTOR_RECORD_BIT) || !pointer) return 0;
    for (oxid_allocation *node = execution_heap.head; node; node = node->next) {
        if (node->capacity != OXID_VECTOR_NODE) continue;
        const oxid_vector_header *header = (const oxid_vector_header *)node;
        if (header->element != element || header->capacity > INT32_MAX || node->initialized > header->capacity)
            continue;
        oxid_vector descriptor = {node->identity, (int32_t)node->initialized, (int32_t)header->capacity};
        if (oxid_vector_validate(&execution_heap, &descriptor, element)) continue;
        uintptr_t first = (uintptr_t)vector_data(node), selected = (uintptr_t)pointer;
        if (selected >= first && selected - first < (size_t)node->initialized * width &&
            !((selected - first) % width)) return 1;
    }
    return 0;
}
static int32_t vector_record_transfer(uint32_t element, const uint8_t *source,
    uint8_t *destination, int pack) {
    const oxid_vector_record_schema *schema = vector_record_schema(element);
    if (!schema || !vector_record_layout_valid(schema) || !source || !destination)
        return OXID_BUFFER_DESCRIPTOR;
    size_t input_bytes = pack ? schema->owner_bytes : schema->stride;
    size_t output_bytes = pack ? schema->stride : schema->owner_bytes;
    if (vector_overlaps(source, input_bytes, destination, output_bytes) ||
        vector_heap_overlap(destination, output_bytes) ||
        (pack ? vector_heap_overlap(source, input_bytes) : !vector_record_cell(source, element)))
        return OXID_BUFFER_DESCRIPTOR;
    for (uint32_t i = 0; i < schema->leaf_count; ++i) {
        const oxid_vector_record_leaf *leaf = &schema->leaves[i];
        size_t offset = pack ? leaf->owner_offset : leaf->dense_offset;
        if (!vector_scalar_canonical(leaf->element, source + offset,
                vector_scalar_size(leaf->element))) return OXID_BUFFER_DESCRIPTOR;
    }
    /* Complete source and catalog admission precedes every destination write. */
    for (uint32_t i = 0; i < schema->leaf_count; ++i) {
        const oxid_vector_record_leaf *leaf = &schema->leaves[i];
        size_t from = pack ? leaf->owner_offset : leaf->dense_offset;
        size_t to = pack ? leaf->dense_offset : leaf->owner_offset;
        memcpy(destination + to, source + from, vector_scalar_size(leaf->element));
    }
    return 0;
}
int32_t __oxid_record_vector_pack(uint32_t element, const uint8_t *source, uint8_t *packed) {
    return vector_record_transfer(element, source, packed, 1);
}
int32_t __oxid_record_vector_unpack(uint32_t element, const uint8_t *packed, uint8_t *destination) {
    return vector_record_transfer(element, packed, destination, 0);
}
int32_t __oxid_record_vector_write(uint32_t element, const uint8_t *packed, uint8_t *destination) {
    const oxid_vector_record_schema *schema = vector_record_schema(element);
    if (!schema || !packed || !vector_record_cell(destination, element) ||
        vector_heap_overlap(packed, schema->stride) ||
        !vector_canonical(element, packed, schema->stride)) return OXID_BUFFER_DESCRIPTOR;
    memcpy(destination, packed, schema->stride);
    return 0;
}
int32_t __oxid_record_vector_index_slice(const uint8_t *source, uint32_t element,
    int32_t length, int32_t ordinal, uint8_t **pointer) {
    const oxid_vector_record_schema *schema = vector_record_schema(element);
    if (!schema || length < 0) return OXID_BUFFER_DESCRIPTOR;
    if (ordinal < 0 || ordinal >= length) return OXID_BUFFER_BOUNDS;
    if ((size_t)length > SIZE_MAX / schema->stride ||
        !vector_record_cell(source, element) ||
        !vector_record_source(&execution_heap, element, source, (size_t)length * schema->stride) ||
        !vector_output(pointer, sizeof *pointer, NULL)) return OXID_BUFFER_DESCRIPTOR;
    uint8_t *selected = (uint8_t *)source + (size_t)ordinal * schema->stride;
    memcpy(pointer, &selected, sizeof selected);
    return 0;
}
