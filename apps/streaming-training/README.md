# Streaming training

Train a small neural network from a binary dataset without loading the whole file into memory. Oxid reads one batch at a time and repeats the file for each epoch.

```sh
cd apps/streaming-training
oxid run -- data/sample.oxds 30 4
```

The sample has eight rows. Thirty epochs with batches of four produce 60 updates and reduce mean squared error from about 3.68 to 0.0121.

Build a native executable on Linux or macOS:

```sh
oxid build --profile release
.oxid/bin/streaming-training data/sample.oxds 30 4
```

Use `--help` for usage. Epochs must be between 1 and 1,000,000; batch size must be a positive integer. The program uses a deterministic two-layer ReLU network with eight hidden units and SGD at a learning rate of 0.05. It reports row, epoch and batch counts plus initial and final mean squared error. Failed training exits with status 1; invalid arguments exit with status 2.

An optional fourth argument selects a zero-based starting row:

```sh
oxid run -- data/sample.oxds 30 4 3
.oxid/bin/streaming-training data/sample.oxds 30 4 3
```

These commands train on rows 3 through 7 of the eight-row sample. The default is row 0. Every epoch and both loss measurements use the selected suffix; reported row and batch counts describe that suffix. A starting row must be smaller than the dataset's row count. Use a regular dataset file when the start is greater than zero.

The reader validates the header, selected rows and exact file ending. Skipped rows are outside that validation, even when prefetched while reading the header.

## Your dataset

The file starts with this 24-byte header. Every number uses little-endian byte order.

| Offset | Size | Value |
| --- | --- | --- |
| 0 | 8 bytes | ASCII `OXDS0001` |
| 8 | 4 bytes | Unsigned row count |
| 12 | 4 bytes | Unsigned input column count |
| 16 | 4 bytes | Unsigned target column count |
| 20 | 4 bytes | Zero |

After the header, each row contains its input values followed by its target values, all as finite IEEE 754 binary64 numbers. There is no padding or checksum. Missing selected bytes, extra bytes, invalid dimensions, NaN and infinity in selected rows cause an error. Finite data changes require an application-level integrity check if one is needed.

Rows must be between 1 and 2,147,483,647. Input and target column counts must both be positive, with a combined maximum of 268,435,455. Actual batch allocation must fit the execution heap and tensor size limits; these format limits do not guarantee allocation.

For example, export two input columns and one target column from Python:

```python
import struct

rows = [(0.0, 1.0, 0.5), (1.0, 0.0, 3.0)]
with open("training.oxds", "wb") as output:
    output.write(b"OXDS0001" + struct.pack("<IIII", len(rows), 2, 1, 0))
    for row in rows:
        output.write(struct.pack("<ddd", *row))
```

```sh
.oxid/bin/streaming-training training.oxds 30 4
```

Each epoch reads selected rows in file order. Pass a seed to shuffle them for training.

```sh
.oxid/bin/streaming-training training.oxds 30 4 --shuffle 42
```

The seed is an integer from 0 to 4,294,967,295. The trainer reads up to eight batches at a time and shuffles rows within that group. Memory use depends on the batch size and row width. Use the same seed, dataset and batch size to repeat the row order. If you pass a starting row, put it before `--shuffle`.

## Read ahead during training

Add `--prefetch` to overlap reading a regular file with processing a batch.

```sh
.oxid/bin/streaming-training training.oxds 30 4 --shuffle 42 --prefetch
```

Put the flag after the starting row and shuffle options, before `--target-loss`,
`--checkpoint` or `--resume`. The trainer keeps two 16 KiB buffers and reads
in order. You can switch this option on or off when resuming a checkpoint.
For a late starting row, the default reader can be faster because it seeks
directly to that row. The background reader reads and discards the prefix.

## Train from two files

Use `--interleave` when you store even-numbered rows in one file and
odd-numbered rows in another. Each file needs its own dataset header and
a positive row count. Both files must have the same input and target widths.
The first file can contain one extra row.

```sh
.oxid/bin/streaming-training even.oxds 30 4 --shuffle 42 --interleave odd.oxds --checkpoint run
.oxid/bin/streaming-training --evaluate run even.oxds 4 --interleave odd.oxds
```

Two background readers each read a regular file. The trainer takes one row
from each in turn, beginning with the first file. The start row, batch size
and shuffle apply to the combined sequence. The two readers use 64 KiB of
data buffers in total, plus their stacks and control data. Use either
`--interleave FILE` or `--prefetch`. To resume from a single file, store the
same rows in the same combined order and omit `--interleave`.

## Stop at a target loss

Use `--target-loss` to stop when the mean squared error on the training dataset
reaches a target. Write the target as a nonnegative decimal, such as `0.02`.

```sh
.oxid/bin/streaming-training data/sample.oxds 100 4 --target-loss 0.02
```

The trainer checks the loss before training and after each epoch. It stops
after at most the number of epochs you specify. Put this option after
`--shuffle` and before `--checkpoint` or `--resume` when using them.

## Resume training

Version 0.2.0 uses the same checkpoint format as 0.1.0. Keep both files
when switching versions. The network processes one row at a time and
updates its weights once per batch. The batch still needs to fit in memory.

Add `--checkpoint` with a new filename prefix to save the initial model and each completed epoch. Use `--resume` with the same prefix, dataset, batch size, starting row and shuffle settings. The epoch argument on resume specifies how many additional epochs to run.

```sh
.oxid/bin/streaming-training training.oxds 10 4 --shuffle 42 --checkpoint run
.oxid/bin/streaming-training training.oxds 20 4 --shuffle 42 --resume run
```

Keep both `run.a` and `run.b`. They alternate between saves. If the newest file is incomplete or corrupt, training resumes from the latest valid file. Each save includes the model, completed epoch count, shuffle state and a checksum of the selected rows. Use one trainer per prefix and keep the dataset unchanged. The summary reports cumulative epochs and batches, with initial loss measured at the start of that invocation.

Press Ctrl+C to stop between training batches. On Linux and macOS, SIGTERM
also requests a stop. In a Windows console, Ctrl+Break also works.
The program exits with status 130. To continue, run the same
`--resume` command with the number of additional epochs you want. Resume starts
from the most recent valid checkpoint.

## Evaluate a saved model

```sh
.oxid/bin/streaming-training --evaluate run validation.oxds 4
```

This reads the latest valid checkpoint and reports the row count and mean squared error without updating the model. The evaluation dataset may have different rows and use a different batch size. Match the input and target column counts used for training. Add a zero-based starting row after the batch size to evaluate a suffix of the dataset.

## Build on another machine

Create a source archive from the project directory.

```sh
oxid lock --offline
oxid package --frozen --output streaming-training.oxpkg.tar
```

Copy the archive and record the SHA-256 printed by `oxid package`. On the
destination machine, use that checksum to extract and build the project offline.

```sh
oxid package --extract streaming-training.oxpkg.tar --sha256 "$checksum" --output unpacked
cd unpacked/source/streaming-training
oxid test --frozen
oxid build --frozen --profile release
.oxid/bin/streaming-training data/sample.oxds 30 4
```

Set `checksum` to the recorded SHA-256 before running these commands. To resume
an existing run, transfer your dataset and both checkpoint files separately.

## Use the reader in Oxid

Add the [reader package](reader/README.md) and [tensor package](../cpu-training/tensor/README.md) as path dependencies. `reader::open(path, batch_size)` returns a reader; `next(&mut reader)` returns owned input and target tensors for the next batch. The final batch may contain fewer rows.

`reader::open_at(path, batch_size, start_row)` starts at an absolute row without parsing the earlier rows. `position` remains an absolute row number; `remaining` reports the unread suffix. The byte offset uses checked signed 64-bit arithmetic, so a selected row can begin beyond 4 GiB without loading the prefix.

`row_count`, `feature_count`, `target_count`, `position` and `remaining` report dimensions and progress. A reader uses a 4 KiB input buffer plus its current batch. Keeping previously returned batches also keeps their memory allocated.

A failed batch does not advance `position`. It closes the file and leaves the reader poisoned; later calls return `Error::Poisoned`. The final batch checks end-of-file and closes the file before it is returned. Further calls return `Error::End`. Dropping a reader also closes its file.

Run the reader test with `oxid test`.

## Check an upgrade and rollback

On Linux, use the two output directories from successful single-compiler
runs of `scripts/verify_streaming_training.py`. Only use trusted builds.
The check runs both packaged trainers, switches versions between epochs
and compares both checkpoint files with uninterrupted training.

```sh
python3 -B scripts/verify_streaming_upgrade.py previous-build current-build --output upgrade.json
```

## Compare training performance

From the repository root on Linux or macOS, build and time the Oxid and Rust
trainers on the same datasets and loss targets.

```sh
python3 scripts/benchmark_streaming_training.py --oxid "$(command -v oxid)" \
  --llvm-bin "$OXID_LLVM_BIN" --output training-benchmark.json
```

The report includes epochs to target, final loss, elapsed time and peak memory.
Pass `--prefetch` to benchmark the background reader. Use a different output
filename for each run. Add `--check-budget` to measure both time and memory
for at least 30 rounds. The command saves all samples and exits with a failure
if the geometric mean of the time ratios exceeds 1.25, an individual median
time ratio exceeds 2, or a peak memory ratio exceeds 1.5.
Use `--time-bin` if the system's `time` utility is outside `/usr/bin/time`.
