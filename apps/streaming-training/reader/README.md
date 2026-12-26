# Tensor dataset reader

Read a binary dataset one batch at a time using owned files and tensors.

Add local dependencies to your project:

```toml
[dependencies]
reader = "../Oxid/apps/streaming-training/reader"
tensor = "../Oxid/apps/cpu-training/tensor"
```

Adjust the paths to your checkout. `reader::open(path, batch_size)` returns `reader::Result<reader::Reader>`. Call `reader::next(&mut reader)` to receive a `tensor::data::Batch`; its input and target tensors belong to the caller.

Use `reader::open_at(path, batch_size, start_row)` to start at a zero-based row. It requires `0 <= start_row < row_count`; a negative or past-end start returns `Error::InvalidStartRow`. Start 0 reads sequentially and accepts streams such as named pipes. A positive start requires a regular file. Opening an unsupported file or failing to seek returns `Error::Io(code)` and releases the file.

After a successful seek, any header prefetch is discarded and `position` becomes `start_row`. `row_count` is still the full header count and `remaining` is `row_count - position`. Only the header, selected rows and exact file ending are validated. Skipped rows are not decoded or checked for finite values. Keep the dataset unchanged while using a reader.

Use `reader::open_prefetched_at(path, batch_size, start_row)` to read a regular
file in the background. The worker fills a 16 KiB buffer while the reader
processes the previous block. It reads skipped rows without decoding them.
This reader is sequential. Reopen the file to change the starting row.

For one or two files, use
`reader::open_batches(path, partner, batch_size, start_row, prefetch)` and
`reader::next_batch(&mut data)`. With an empty partner path, `prefetch`
selects ordinary or background reads. With a partner path the reader always
uses two background workers, alternating rows between the two regular files.
The first file contains rows 0, 2, 4 and so on. The second contains rows 1, 3,
5 and so on. Both headers must agree on the input and target widths.

`dataset_rows` and `dataset_remaining` refer to the combined row order.
Call `track_batches` before the first batch and `batch_checksum` after the
last batch to check the selected rows in that order. A read error closes
both files and later calls to `next_batch` return `Error::Poisoned`.
Dropping the dataset waits for outstanding reads and releases both workers.

Call `reader::seek_row(&mut reader, row)` to move an ordinary seekable reader forward or
backward. The next batch starts at that row. An invalid row leaves the reader
where it was. A failed seek closes the file and future reads return
`Error::Poisoned`. An exhausted reader returns `Error::End`.

`row_count`, `feature_count`, `target_count`, `position` and `remaining` describe dimensions and progress. A failed batch preserves its position, closes the file and poisons later reads. The final batch verifies EOF and closes the file; subsequent reads return `Error::End`. Dropping a reader releases its file and buffer.

The reader uses a fixed 4 KiB buffer plus the returned batch. Keeping older batches keeps their memory allocated. It computes the absolute offset as `24 + start_row * (features + targets) * 8` with checked `i64` arithmetic, then reads selected rows sequentially. See the [training example](../README.md) for the binary format and commands.
