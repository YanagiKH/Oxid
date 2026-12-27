# Benchmarks

`oxid bench` measures four toolchain paths with bounded repeat counts:

- cold start: launch the current executable and run `--version`;
- parser throughput: parse a generated source corpus and report bytes per second;
- packaging: compile the project entry and encode its OXBC artifact in memory;
- runtime operations: execute a fixed loop-heavy Oxid program.

```bash
oxid bench
oxid bench --iterations 50
oxid bench --iterations 50 --json target/oxid-benchmark.json
```

Iterations must be between 1 and 10,000. Human output reports minimum, median, and maximum nanoseconds. JSON uses schema version 1 and includes the Oxid version, sample counts, nanosecond statistics, parser source size, and parser throughput. JSON output is published atomically.

## Comparing results

- use an optimized build;
- keep CPU, operating system, power settings, and repository revision fixed;
- warm filesystem caches before recording a baseline when cold disk behavior is not the subject;
- compare medians across several complete runs, not a single minimum;
- retain the JSON report with hardware and revision metadata in the surrounding benchmark system.

The harness measures regressions in Oxid itself. It does not establish a universal speed comparison with Rust or another language; fair cross-language claims require equivalent workloads, build modes, dependencies, and environments.


## Build and debug a large project

On Linux, install GDB and LLVM 19.1.7 with Clang, LLD and `llvm-dwarfdump`.
Run this command with a new output directory, replacing both paths with
your local installations.

```sh
python3 -B scripts/verify_project_scale.py /path/to/oxid \
  --llvm-bin /path/to/llvm/bin --output target/tariff-check
```

The check generates 89 modules and 33,440 distinct parcel prices. It runs
every price calculation and checks the total before and after a one-line
change. GDB stops at the original and updated prices and inspects the local
variables and call stack. Restoring the source must reproduce the first
executable byte for byte. A separate release build checks the same total.

Open `result.json` in the output directory for build times, compiler peak
memory, cache reuse, file hashes and debugger logs. The first build uses
a fresh cache. Subsequent development builds share a single running compiler.
