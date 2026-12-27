# utf8-normalize

Validate UTF-8 from standard input, convert CRLF and CR line endings to LF, and
write the result to standard output. The default mode returns status 65 and
produces no output for invalid UTF-8. All other characters, including NUL and a
byte order mark, are preserved. This tool does not perform Unicode normalization
such as NFC.

With `oxid` on `PATH`, run these commands from the repository root:

```sh
cd apps/utf8-normalize
oxid lock --offline
oxid check --workspace --frozen
oxid build -p app --profile=release --frozen
app/.oxid/bin/utf8-normalize < input.txt > output.txt
```

Native builds require Linux x86_64 or ARM64 and LLVM 19.1.7. Set `OXID_LLVM_BIN` to the
directory containing `clang`, `opt`, and `ld.lld` if needed. The executable can
be copied elsewhere and run without Oxid or the application sources.

To run directly through Oxid:

```sh
cd app
oxid run --frozen < input.txt > output.txt
```

By default, the application validates all input before writing. Memory use
grows with the input and is subject to the runtime memory limit.

Pass `--stream` to process a large file or pipe.

```sh
app/.oxid/bin/utf8-normalize --stream < input.txt > output.txt
```

Streaming uses a fixed 4 KiB buffer. UTF-8 characters and CRLF pairs can span
reads. Earlier valid text may already be written when a later read contains
invalid UTF-8. An output error can also leave a partial result. Check the exit
status before using the file.

| Exit status | Meaning |
| --- | --- |
| 0 | All normalized text was written, or `--help` printed usage. |
| 64 | An argument was unrecognized or extra arguments were supplied. |
| 65 | The input is not valid UTF-8. |
| 70 | Buffer capacity would overflow. |
| 71 | Allocation failed or the memory limit was reached. |
| 74 | Reading or writing failed, or a write made no progress. |

To send the workspace and its library for an offline rebuild, run this from
`apps/utf8-normalize` after creating the lock:

```sh
oxid package --workspace --frozen --output utf8-normalize.oxpkg.tar
```

Send the archive and the SHA-256 printed by Oxid. Use that checksum to unpack
into a new directory and build with the same LLVM version:

```sh
oxid package --extract utf8-normalize.oxpkg.tar --sha256 "$checksum" --output unpacked
cd unpacked/source/apps/utf8-normalize
oxid build -p app --profile=release --frozen
```

The reusable [`utf8-text` library](../../packages/utf8_text/README.md) provides
validation, owned text, Unicode scalar appends, and truncation at character
boundaries. To run its API checks after creating the workspace lock:

```sh
cd contracts
oxid test --frozen
```

From the repository root, compare the streaming build with an equivalent Rust
program on the same inputs. Both programs must agree with the expected output
and exit status for valid text, malformed UTF-8, and input or output failures.
The comparison then records timings and peak resident memory. It uses GNU
`time` on Linux and the system `time` utility on macOS. Use `--time-bin` if
the utility is installed outside `/usr/bin/time`.

```sh
python3 scripts/benchmark_utf8_application.py --oxid "$(command -v oxid)" \
  --llvm-bin "$OXID_LLVM_BIN" --output utf8-benchmark.json
```

Add `--check-budget` to compare the streaming program against Rust on the
same machine. Use an idle host. The command verifies the output and failure
cases before measuring the three inputs. It takes at least 30 timing samples
and 30 separate peak memory samples per implementation and input.

| Oxid measurement divided by the Rust measurement | Maximum |
| --- | ---: |
| Geometric mean of the three median time ratios | 1.25 |
| Median time for each input | 2.00 |
| Peak resident memory for each input | 1.50 |

The report includes raw samples, 95% confidence intervals for time ratios,
and the limits and results for this machine. The command saves the report
and exits with status 1 if a limit is exceeded.
