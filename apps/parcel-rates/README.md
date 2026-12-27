# Parcel rates

Calculate postage from a stream of parcel weights. One [Oxid function](src/lib.ox)
sets the price for all three clients, written in [C](clients/quote.c),
[Rust](clients/quote.rs) and [Python](clients/quote.py).

## Get a quote

Run these commands here with Oxid on your PATH and `OXID_LLVM_BIN` set to the
LLVM 19.1.7 bin directory. The Python client needs Python 3.9 or newer.

```sh
oxid test --frozen
mkdir -p dist
oxid library --frozen --batch --rust --export crate::quote --output dist/v1
printf '500 1 0\n501 1 1\n1000 3 0\n0 2 0\n' | python3 -I clients/quote.py dist/v1
```

The output gives one price in cents or error code per line.

```text
350
623
885
-1
```

Each input line contains three decimal integers separated by spaces or tabs.
The function checks them in order.

| Field | Accepted values | Error |
| --- | --- | --- |
| Weight in grams | 1 through 30,000 | `-1` |
| Zone | 1, 2 or 3 | `-2` |
| Express delivery | 0 for standard or 1 for express | `-3` |

| Zone | First 500 g | Each additional 500 g or part thereof |
| --- | ---: | ---: |
| 1 | 350¢ | 65¢ |
| 2 | 550¢ | 100¢ |
| 3 | 750¢ | 135¢ |

Express delivery adds 50%, rounded up to the next cent. A 501 g parcel
in zone 1 costs 415¢ for standard delivery and 623¢ for express delivery.

The clients process batches of 128 rows. A malformed row, a number outside
the signed 32-bit range or a line over 128 bytes excluding LF stops the
client with exit code 2. It reports the line number on standard error and
discards the pending batch. Earlier batches keep their results. Check the
exit code before using the output of a whole file.

## Build the compiled clients on Linux

```sh
d="$PWD/dist/v1"
"$OXID_LLVM_BIN/clang" -std=c11 -O2 -I"$d" clients/quote.c -L"$d" \
  -loxid_library '-Wl,-rpath,$ORIGIN' -o "$d/quote-c"
OXID_BINDINGS="$d/oxid_library.rs" rustc --edition=2021 -O clients/quote.rs \
  -L "native=$d" -C 'link-arg=-Wl,-rpath,$ORIGIN' -o "$d/quote-rust"
printf '501 1 1\n' | "$d/quote-c"
printf '501 1 1\n' | "$d/quote-rust"
```

Both commands print `623`. On Linux, macOS or Windows, run
`python3 -I verify.py` with Rust, LLVM and Oxid installed to build a fresh
copy, move it and check all 180,000 valid combinations in all three clients.
See [native libraries](../../docs/NATIVE_LIBRARIES.md) for platform requirements.

To compare the library with a Rust implementation, run the
[parcel benchmark](../../docs/BENCHMARKS.md#compare-parcel-prices-with-rust)
from the repository root.

## Distribute a version

Create the source archive with
`oxid package --frozen --output dist/rates.oxpkg.tar`. Give the recipient the
SHA-256 digest through a trusted channel. On the receiving machine, set
`SHA256` to that digest and run the following commands alongside the archive.

```sh
oxid package --verify rates.oxpkg.tar --sha256 "$SHA256"
oxid package --extract rates.oxpkg.tar --sha256 "$SHA256" --output unpacked
cd unpacked/source
oxid test --frozen
oxid library --frozen --batch --rust --export crate::quote --output ../../rates-v1
```

Build for the target platform. Keep each compiled client with its matching
shared library. Pass the directory of that library to the Python client.
Build updates in a fresh directory, test the new clients and start new
processes from there. Keep the previous directory for rollback until all
processes using that version have exited.
