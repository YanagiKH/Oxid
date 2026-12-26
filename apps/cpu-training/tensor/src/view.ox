use alloc::vec::Vec;
use alloc::vec::new;
use alloc::vec::len;
use alloc::vec::try_resize;
use alloc::bytes::GrowStatus;
use crate::Tensor;
use crate::TensorResult;
use crate::Error;

#[derive(Copy)]
struct Axis { size: i32, step: i32 }

/// Indexing metadata. The tensor stays with its owner and is borrowed for each read.
pub struct Layout { axes: Vec<Axis>, offset: i32, elements: i32, storage: i32 }

pub fn rank(layout: &Layout) -> i32 { return len(&*layout.axes); }
pub fn count(layout: &Layout) -> i32 { return layout.elements; }
pub fn storage_len(layout: &Layout) -> i32 { return layout.storage; }

pub fn extent(layout: &Layout, axis: i32) -> TensorResult<i32> {
    if axis < 0 || axis >= rank(&*layout) { return TensorResult::<i32>::Err(Error::Bounds); }
    let entry = layout.axes[axis];
    return TensorResult::Ok(entry.size);
}

pub fn stride(layout: &Layout, axis: i32) -> TensorResult<i32> {
    if axis < 0 || axis >= rank(&*layout) { return TensorResult::<i32>::Err(Error::Bounds); }
    let entry = layout.axes[axis];
    return TensorResult::Ok(entry.step);
}

fn dimensions(shape: &[i32], offset: i32, storage: i32) -> TensorResult<Layout> {
    let mut elements = 1;
    for axis in 0..shape.len() {
        if shape[axis] < 0 { return TensorResult::<Layout>::Err(Error::NegativeShape); }
        if shape[axis] == 0 { elements = 0; }
    }
    if elements > 0 {
        for axis in 0..shape.len() {
            if shape[axis] > 2147483647 / elements { return TensorResult::<Layout>::Err(Error::SizeOverflow); }
            elements = elements * shape[axis];
        }
    }
    if offset < 0 || offset > storage { return TensorResult::<Layout>::Err(Error::Bounds); }
    let mut axes = new::<Axis>();
    let allocation = try_resize(&mut axes, shape.len(), Axis { size: 0, step: 0 });
    match allocation {
        GrowStatus::Ok => {},
        GrowStatus::CapacityOverflow => { return TensorResult::<Layout>::Err(Error::SizeOverflow); },
        GrowStatus::AllocationFailed => { return TensorResult::<Layout>::Err(Error::AllocationFailed); },
        GrowStatus::MemoryLimit => { return TensorResult::<Layout>::Err(Error::MemoryLimit); },
    }
    return TensorResult::Ok(Layout { axes: axes, offset: offset, elements: elements, storage: storage });
}

/// Build a checked view. Offsets and signed strides are measured in elements.
pub fn strided(source: &Tensor, shape: &[i32], steps: &[i32], offset: i32) -> TensorResult<Layout> {
    if !crate::valid(&*source) { return TensorResult::<Layout>::Err(Error::InvalidStorage); }
    if shape.len() != steps.len() { return TensorResult::<Layout>::Err(Error::ShapeMismatch); }
    let storage = len(&*source.data);
    let made = dimensions(&*shape, offset, storage);
    match made {
        TensorResult::Err(error) => { return TensorResult::<Layout>::Err(error); },
        TensorResult::Ok(value) => {
            let mut layout = value;
            let mut low = offset.to_i64_checked();
            let mut high = low;
            let limit = storage.to_i64_checked();
            if layout.elements > 0 && high >= limit { return TensorResult::<Layout>::Err(Error::Bounds); }
            for axis in 0..shape.len() {
                let size = shape[axis];
                let step = steps[axis];
                // The extrema can only move outwards. Reject after each axis
                // so even arbitrarily many i32 strides cannot overflow i64.
                if layout.elements > 0 {
                    let span = (size.to_i64_checked() - 1i64) * step.to_i64_checked();
                    if span < 0i64 { low = low + span; } else { high = high + span; }
                    if low < 0i64 || high >= limit { return TensorResult::<Layout>::Err(Error::Bounds); }
                }
                layout.axes[axis] = Axis { size: size, step: step };
            }
            return TensorResult::Ok(layout);
        },
    }
}

pub fn contiguous(source: &Tensor, shape: &[i32]) -> TensorResult<Layout> {
    if !crate::valid(&*source) { return TensorResult::<Layout>::Err(Error::InvalidStorage); }
    let storage = len(&*source.data);
    let made = dimensions(&*shape, 0, storage);
    match made {
        TensorResult::Err(error) => { return TensorResult::<Layout>::Err(error); },
        TensorResult::Ok(value) => {
            let mut layout = value;
            if layout.elements != storage { return TensorResult::<Layout>::Err(Error::ShapeMismatch); }
            let mut step = 1;
            if storage == 0 { step = 0; }
            let mut axis = shape.len();
            while axis > 0 {
                axis = axis - 1;
                layout.axes[axis] = Axis { size: shape[axis], step: step };
                step = step * shape[axis];
            }
            return TensorResult::Ok(layout);
        },
    }
}

pub fn swap_axes(layout: &mut Layout, first: i32, second: i32) -> TensorResult<()> {
    let size = rank(&*layout);
    if first < 0 || second < 0 || first >= size || second >= size {
        return TensorResult::<()>::Err(Error::Bounds);
    }
    let a = layout.axes[first];
    let b = layout.axes[second];
    layout.axes[first] = b;
    layout.axes[second] = a;
    return TensorResult::Ok(());
}

pub fn reverse(layout: &mut Layout, axis: i32) -> TensorResult<()> {
    if axis < 0 || axis >= rank(&*layout) { return TensorResult::<()>::Err(Error::Bounds); }
    let entry = layout.axes[axis];
    // Do not negate an unused stride. It can be the minimum i32.
    if layout.elements > 0 && entry.size > 1 {
        layout.offset = layout.offset + (entry.size - 1) * entry.step;
        layout.axes[axis] = Axis { size: entry.size, step: 0 - entry.step };
    }
    return TensorResult::Ok(());
}

/// Keep the half-open interval [start, end) along one axis.
pub fn narrow(layout: &mut Layout, axis: i32, start: i32, end: i32) -> TensorResult<()> {
    if axis < 0 || axis >= rank(&*layout) { return TensorResult::<()>::Err(Error::Bounds); }
    let entry = layout.axes[axis];
    if start < 0 || start > end || end > entry.size { return TensorResult::<()>::Err(Error::Bounds); }
    if layout.elements > 0 {
        layout.elements = layout.elements / entry.size * (end - start);
        if start < end { layout.offset = layout.offset + start * entry.step; }
    }
    layout.axes[axis] = Axis { size: end - start, step: entry.step };
    return TensorResult::Ok(());
}

/// Align trailing axes. Singleton and new leading axes repeat the same data.
pub fn broadcast(layout: &Layout, shape: &[i32]) -> TensorResult<Layout> {
    let extra = shape.len() - rank(&*layout);
    if extra < 0 { return TensorResult::<Layout>::Err(Error::ShapeMismatch); }
    let made = dimensions(&*shape, layout.offset, layout.storage);
    match made {
        TensorResult::Err(error) => { return TensorResult::<Layout>::Err(error); },
        TensorResult::Ok(value) => {
            let mut output = value;
            for axis in 0..shape.len() {
                let mut step = 0;
                if axis >= extra {
                    let source = layout.axes[axis - extra];
                    if source.size == shape[axis] { step = source.step; }
                    else {
                        if source.size != 1 { return TensorResult::<Layout>::Err(Error::ShapeMismatch); }
                    }
                }
                output.axes[axis] = Axis { size: shape[axis], step: step };
            }
            return TensorResult::Ok(output);
        },
    }
}

fn compatible(layout: &Layout, source: &Tensor) -> bool {
    return crate::valid(&*source) && len(&*source.data) == layout.storage;
}

/// Read one coordinate without copying the backing tensor.
pub fn read(layout: &Layout, source: &Tensor, indices: &[i32]) -> TensorResult<f64> {
    if !compatible(&*layout, &*source) { return TensorResult::<f64>::Err(Error::InvalidStorage); }
    if indices.len() != rank(&*layout) { return TensorResult::<f64>::Err(Error::ShapeMismatch); }
    if layout.elements == 0 { return TensorResult::<f64>::Err(Error::Bounds); }
    let mut at = layout.offset;
    for axis in 0..indices.len() {
        let entry = layout.axes[axis];
        let index = indices[axis];
        if index < 0 || index >= entry.size { return TensorResult::<f64>::Err(Error::Bounds); }
        at = at + index * entry.step;
    }
    return TensorResult::Ok(source.data[at]);
}

// The caller has checked the flat index against the element count. Each
// partial sum is reachable by setting the remaining coordinates to zero.
fn position(layout: &Layout, index: i32) -> i32 {
    let mut axis = rank(&*layout);
    let mut at = layout.offset;
    let mut remaining = index;
    while axis > 0 {
        axis = axis - 1;
        let entry = layout.axes[axis];
        at = at + (remaining % entry.size) * entry.step;
        remaining = remaining / entry.size;
    }
    return at;
}

/// Map a flat logical index to storage. Out-of-range indices return -1.
pub fn storage_index(layout: &Layout, index: i32) -> i32 {
    if index < 0 || index >= layout.elements { return -1; }
    return position(&*layout, index);
}

pub fn read_flat(layout: &Layout, source: &Tensor, index: i32) -> TensorResult<f64> {
    if !compatible(&*layout, &*source) { return TensorResult::<f64>::Err(Error::InvalidStorage); }
    if index < 0 || index >= layout.elements { return TensorResult::<f64>::Err(Error::Bounds); }
    let at = position(&*layout, index);
    return TensorResult::Ok(source.data[at]);
}

pub fn sum(layout: &Layout, source: &Tensor) -> TensorResult<f64> {
    if !compatible(&*layout, &*source) { return TensorResult::<f64>::Err(Error::InvalidStorage); }
    let mut total = 0.0;
    for index in 0..layout.elements {
        let at = position(&*layout, index);
        total = total + source.data[at];
    }
    return TensorResult::Ok(total);
}

/// Make an independent row-major matrix with the requested shape.
pub fn materialize(layout: &Layout, source: &Tensor, rows: i32, columns: i32) -> TensorResult<Tensor> {
    if !compatible(&*layout, &*source) { return TensorResult::<Tensor>::Err(Error::InvalidStorage); }
    if rows < 0 || columns < 0 { return TensorResult::<Tensor>::Err(Error::NegativeShape); }
    let elements = layout.elements;
    if rows.to_i64_checked() * columns.to_i64_checked() != elements.to_i64_checked() {
        return TensorResult::<Tensor>::Err(Error::ShapeMismatch);
    }
    let made = crate::filled(rows, columns, 0.0);
    match made {
        TensorResult::Err(error) => { return TensorResult::<Tensor>::Err(error); },
        TensorResult::Ok(value) => {
            let mut output = value;
            for index in 0..elements {
                let at = position(&*layout, index);
                output.data[index] = source.data[at];
            }
            return TensorResult::Ok(output);
        },
    }
}

/// Multiply two rank-two views without copying either input matrix.
pub fn matmul(left: &Layout, lhs: &Tensor, right: &Layout, rhs: &Tensor) -> TensorResult<Tensor> {
    if !compatible(&*left, &*lhs) || !compatible(&*right, &*rhs) {
        return TensorResult::<Tensor>::Err(Error::InvalidStorage);
    }
    if rank(&*left) != 2 || rank(&*right) != 2 {
        return TensorResult::<Tensor>::Err(Error::ShapeMismatch);
    }
    let rows = left.axes[0];
    let inner = left.axes[1];
    let shared = right.axes[0];
    let columns = right.axes[1];
    if inner.size != shared.size { return TensorResult::<Tensor>::Err(Error::ShapeMismatch); }
    let made = crate::filled(rows.size, columns.size, 0.0);
    match made {
        TensorResult::Err(error) => { return TensorResult::<Tensor>::Err(error); },
        TensorResult::Ok(value) => {
            let mut output = value;
            // Empty views have no reachable offsets, even for very large strides.
            if inner.size == 0 || rows.size == 0 || columns.size == 0 { return TensorResult::Ok(output); }
            for row in 0..rows.size {
                let first = left.offset + row * rows.step;
                for column in 0..columns.size {
                    let second = right.offset + column * columns.step;
                    let mut total = 0.0;
                    for k in 0..inner.size {
                        let a = lhs.data[first + k * inner.step];
                        let b = rhs.data[second + k * shared.step];
                        total = total + a * b;
                    }
                    output.data[row * columns.size + column] = total;
                }
            }
            return TensorResult::Ok(output);
        },
    }
}
