# Tensor operations

Checked CPU matrices and reverse-mode automatic differentiation, written in Oxid. Values use row-major `f64` storage. Operations return `TensorResult<T>` with `Ok(T)` or an explicit `Error`.

## Matrices

`from_slice(rows, columns, values)` checks the shape and copies a borrowed slice. `filled` initializes a matrix; `get` and `set` check coordinates; `copy_values` exports into a matching slice. `row_count` and `column_count` inspect the shape.

Use `from_strided_slice(rows, columns, values, offset, row_stride, column_stride)` to copy a rectangular region into an independent row-major matrix. Count offsets and strides in elements. A negative stride reverses an axis and zero repeats a value. For example, `from_strided_slice(2, 2, &values, 1, 2, -1)` reads indices `1, 0, 3, 2`. The entire region must fit the slice. Empty matrices allow an offset at the end of the slice.

Run `oxid test --doc -p tensor` from the CPU training workspace to try the example.

`reshape(&mut matrix, rows, columns)` changes the shape in place and keeps the values in row-major order. The element count must stay the same. If the shape is invalid, the original matrix stays intact. `transpose(&matrix)` returns a new matrix with its rows and columns exchanged.

`broadcast_to(&matrix, rows, columns)` returns a new matrix. Each input dimension must match the requested dimension or have length 1. For example, a `1 × 3` matrix broadcasts to `5 × 3` by repeating its row five times.

`sum_axis(&matrix, 0)` adds rows into a single row. `sum_axis(&matrix, 1)` adds columns into a single column. An empty sum is zero.

`matmul` performs matrix multiplication. `add` and `multiply` require equal shapes. `add_rows` broadcasts a single bias row across a matrix. `relu`, `mean` and `mean_squared_error` provide activation and reduction. Empty means and empty mean squared errors return `EmptyReduction`. A matrix product with a zero inner dimension contains zeros.

The storage fields are private. Shape errors, size overflow and allocation failure return errors. Matrix operations use contiguous `f64` values.

Use `tensor::slice_rows(&matrix, start, end)` to copy rows from the inclusive
start to the exclusive end. Use `tensor::concat_rows(&first, &second)` to
join two matrices with the same number of columns.

`set_row_from_le_bytes(&mut tensor, row, &bytes)` loads one row of finite
little-endian f64 values. The input must contain eight bytes per column. The
row updates after every value passes validation.

Use `data::set_batch_rows(&mut inputs, &mut targets, start, count, &bytes)`
to load complete rows into two matrices with the same height. Each row stores
its input values followed by its targets as little-endian f64 values. If the
range, length or a value is invalid, both matrices stay unchanged.

## Read a tensor without copying it

Use `tensor::view` to change how you read a tensor. A `Layout` owns just the
dimensions, strides, starting position and storage length. Pass the layout
and the tensor to each operation. Later changes to the tensor are visible
through the layout. You can reuse it with another tensor of the same
storage length, even if that tensor has different row and column counts.

For example, start with the values `[1, 2, 3, 4, 5, 6]`. A shape of
`[2, 3]`, strides of `[3, -1]` and an offset of `2` read the rows
`[3, 2, 1]` and `[6, 5, 4]`. The first value stays at position 0 in the
original tensor. A zero stride repeats one element along that axis.

| Operation in `tensor::view` | Result |
| --- | --- |
| `contiguous(&tensor, &shape)` | Read the entire tensor in row-major order with the given dimensions. |
| `strided(&tensor, &shape, &strides, offset)` | Read a region using signed strides measured in elements. |
| `rank(&layout)` and `count(&layout)` | Number of axes and number of logical elements. |
| `extent(&layout, axis)` and `stride(&layout, axis)` | Length and step of one axis. Axes start at zero. |
| `swap_axes(&mut layout, a, b)` and `reverse(&mut layout, axis)` | Change the traversal order in place. |
| `narrow(&mut layout, axis, start, end)` | Keep positions from `start` up to but excluding `end`. |
| `broadcast(&layout, &shape)` | Create a new layout. Trailing dimensions must match or have input length one. |
| `read(&layout, &tensor, &indices)` and `read_flat(&layout, &tensor, index)` | Read a checked coordinate or a flat row-major position. |
| `storage_len(&layout)` and `storage_index(&layout, index)` | Required storage length and the source position for a flat index. An invalid index gives -1. |
| `sum(&layout, &tensor)` | Add the logical elements in row-major order, counting repetitions. |
| `matmul(&a, &x, &b, &y)` | Multiply two rank-two views, allocating only the output matrix. |
| `materialize(&layout, &tensor, rows, columns)` | Copy the logical elements into an independent matrix. |

A shape with no axes selects one scalar. A zero-length axis gives an empty
view whose sum is positive zero. Nonempty views must fit the backing
storage at every coordinate. Logical counts and indices must fit in
`i32`. A rejected axis change leaves the layout unchanged.

## Automatic differentiation

Create a graph with `graph::create`, copy tensors into it with `graph::input`, and connect variables using `matmul`, `add`, `add_rows`, `multiply`, `relu`, `sum_axis`, `mean` or `mse`. Variables belong to the graph that created them. Using a variable with a different graph returns `InvalidNode`.

Use `graph::linear(&mut graph, &input, &weights, &bias)` for a fully connected layer.
For example, 32 rows of 4 inputs, a 4 × 8 weight matrix and a 1 × 8 bias row
produce 32 rows of 8 outputs. Use `graph::linear_relu` with the same arguments
to set negative outputs to zero. Each call adds one node and propagates
gradients to all three inputs. The ReLU derivative at zero is zero.

Use `graph::gather(&mut graph, &input, layout, rows, columns)` to read a
view into a new matrix in the graph. The graph takes ownership of the layout.
The input must have the same element count as the original storage, and the
output shape must match the number of logical elements. Backpropagation adds
the gradients of all repeated positions. Unselected input positions receive
zero from this operation.

The `graph::slice_rows` and `graph::concat_rows` operations send gradients
back to the selected or joined input rows.

`backward` accepts a scalar loss. It resets previous gradients, visits only nodes that contribute to the loss, and accumulates contributions when an operand is shared. ReLU uses a derivative of zero at zero. `gradient` copies a variable's gradient into a tensor; `gradient_at` reads one gradient value; `values` copies forward values.

Use `backward_with(&mut graph, &output, &seed)` to differentiate an output of any shape. The seed must have the same rows and columns as the output. Each seed value weights the gradient contribution from that output position. A rejected seed leaves previous gradients intact.

Use `detach(&mut graph, &variable)` to copy the forward values into a new leaf. The leaf can receive gradients from later operations. Those gradients stop at the leaf.

For inference, start with `let mut tape = crate::tensor::graph::no_grad();`.
Use the same forward operations and read results with `values` or `value_at`.
The graph stores the forward values without gradient buffers, saved derivatives
or backward edges. Gradient reads, backward passes and SGD updates on this
graph return `Error::InvalidNode`. Use `create()` for training.

### Custom gradients

To differentiate a function you wrote, compute its output and derivative at
the current input. For an elementwise function, call
`custom_elementwise(&mut tape, &input, &output, &derivative)`. All three
shapes must match. For example, for $f(x) = x^3$ supply $x^3$ and $3x^2$
at each position. Storage and backward work are linear in the element count.

When an output depends on several inputs, call
`custom(&mut tape, &input, &output, &jacobian)`. Flatten the input and
output in row-major order. Row `i` of the Jacobian contains the derivatives
of output element `i` with respect to each input element. For
$(x,y) \mapsto (xy,x+y,x-y)$ the three rows are `[y, x]`, `[1, 1]`
and `[1, -1]`. The backward pass multiplies the transposed Jacobian by the
upstream gradient and adds this contribution to the input gradient.

Both functions check shapes and require finite values before adding a node.
A training graph copies the output and derivative, so editing the caller's
tensors afterward is safe. A dense Jacobian costs one `f64` per pair of input
and output elements. The caller is responsible for the derivative formula.

`sgd_update` checks the learning rate, shape and every candidate value before changing a tensor. Non-finite candidates leave the tensor unchanged. The model API validates all four parameter tensors before committing any update.

## Model

`model::initialize(inputs, hidden, outputs, seed)` creates a two-layer ReLU network with deterministic initialization. `predict`, `loss` and `train_step` run inference, compute mean squared error and perform one full-batch SGD update. `parameter` exports a parameter tensor and `update_count` reports successful updates.

For large batches, call `model::streaming_loss(&model, &inputs, &targets)` or
`model::train_streaming_step(&mut model, &inputs, &targets, rate)`. Both work
one row at a time. The training step stores one gradient per parameter and
two rows of hidden values. It applies a single SGD update after checking all
the candidate parameters. The input and target tensors still hold the batch.

`model::checkpoint::encode` and `decode` preserve parameter bits, RNG state and the update count. The decoder checks the format, exact size, dimensions, checksum and finite parameters before allocating a model. File I/O lives in the separate `checkpoint` package.

## Optimizers

`optimizer::sgd`, `adam` and `adamw` create configurations. Pass a configuration and the parameter shape to `optimizer::initialize`, then call `optimizer::step` with mutable parameters and a matching gradient tensor. AdamW applies weight decay separately from the gradient update.

`set_clip_norm` limits the global gradient norm; zero disables clipping. `set_step_decay` multiplies the base learning rate by a factor after each configured number of successful updates. `learning_rate` reports the rate for the next update; `set_base_learning_rate` changes its base. Invalid settings return an error.

An update checks every candidate parameter and moment before committing any change. Rejected shapes, non-finite values and counter overflow preserve parameters and optimizer history. A failed update does not advance the schedule. `step_count`, `first_moment` and `second_moment` inspect progress; plain SGD has no moment tensors.

`model::parameters` exports all model parameters in layer order. `set_parameters` validates an entire replacement before changing the model. `train_with_optimizer` computes the full model gradient and applies the selected optimizer while preserving the same failure guarantees.

`optimizer::checkpoint::encode` and `decode` preserve settings, moments, powers, schedule and counter. `model::session::encode` stores a model with its optimizer; `decode` accepts complete sessions and existing fixed-rate SGD model checkpoints. Model and optimizer counters are independent, so importing or resetting an optimizer does not change the model's update history.

`checkpoint::training::save`, `load` and `load_latest` provide file I/O and two-file recovery for complete sessions. Save each updated session to the other slot, preserving the previous valid file until the write completes.

## Data and batches

`data::create(inputs, targets)` takes ownership of two finite matrices with equal nonzero row counts and nonzero column counts. `row_count`, `feature_count`, `target_count`, `input_at` and `target_at` provide read access.

`data::initialize_sampler(dataset, batch_size, shuffle, seed)` prepares an epoch order. Every row appears once per epoch, including the final partial batch. A batch size larger than the row count selects the whole dataset. A zero seed selects a fixed nonzero default; the same inputs and seed reproduce the same order.

`prepare` copies the next pair of batches without advancing the sampler. `next_batch` advances only after both matrices are copied successfully. `train_next` advances model, optimizer and sampler only after the complete training update succeeds. Rejected shapes, non-finite calculations, allocation failures and counter overflow preserve their previous states. Epoch shuffling allocates no additional memory.

`batch_count`, `epoch`, `position`, `next_size` and `row_index` inspect the next batch. The batch counter records consumed batches, independently of model and optimizer update counters. Shuffle uses xorshift32 and rejection sampling over its nonzero output range, followed by Fisher–Yates from an identity order at each epoch.

`data::checkpoint` encodes paired matrices; `data::sampler_checkpoint` preserves permutation, RNG and progress. Sampler decoding checks dimensions, reserved fields, exact lengths, checksum, unique in-range row indices and consistent epoch/cursor/counter values. Unshuffled states require identity order.

`data::session` stores the model, optimizer, dataset and sampler together. It validates their dimensions and embedded formats. `checkpoint::pipeline` adds dataset and session files plus two-slot recovery. See [minibatch training](../../minibatch-training/README.md) for commands and data export.

## Streaming datasets

The separate [reader package](../../streaming-training/reader/README.md) reads finite input/target batches with a fixed 4 KiB buffer and returns owned tensors. See [streaming training](../../streaming-training/README.md) for the file format and a runnable example.
