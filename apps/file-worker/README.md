# File worker

Count the bytes in files sent to a background process, one path per line.

```sh
cd apps/file-worker
oxid build --profile release
printf '%s\n' oxid.toml README.md | .oxid/bin/file-worker
```

Send regular file paths relative to the worker's current directory, or use
absolute paths. The worker accepts LF and CRLF line endings and reads a final
line without a newline. Spaces in paths are preserved. Each path can contain
up to 4,095 bytes. Paths to directories and named pipes produce an error.
On Windows x64, redirect the list of paths from a file or pipe.

The worker processes jobs in order and writes one line per finished job.

- `OK 241 1` means it read 241 bytes on its first attempt.
- `ERR io:2 3` means the file was still missing after three attempts. The
  worker waits 250 milliseconds before retrying a missing file.
- `ERR invalid-path 0` or `ERR path-too-long 0` means it rejected the path
  before opening a file.

Close the input to finish after the queued jobs. On Linux and macOS, press
Ctrl+C or send SIGTERM to stop the worker. It exits with status 130 and may
leave jobs without responses. A failed job still allows later jobs to run.
A stream failure ends the worker with status 74.

## Limit time spent reading each file

Pass `--timeout-ms` with a whole number of milliseconds from 0 to 2147483647.

```sh
printf '%s\n' data.bin README.md | .oxid/bin/file-worker --timeout-ms 2000
```

The time limit starts after a file opens. If reading it takes too long,
the worker reports `ERR timeout 1` on the first attempt and moves on to the
next path. Zero expires immediately. Omit the option to read without a time
limit. Opening, retry delays and closing are outside this limit. Closing
waits for any operating system read already in progress.
