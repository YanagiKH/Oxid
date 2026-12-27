"""Read grams, zone and express flag from stdin and write one price per line."""
import ctypes as c
from pathlib import Path
import re
import sys

FINISH = c.CFUNCTYPE(None, c.c_void_p, c.c_int32, c.c_uint64)
INT = re.compile(rb'[+-]?[0-9]+')


def load(directory):
    name = {'darwin': 'liboxid_library.dylib', 'win32': 'oxid_library.dll'}.get(
        sys.platform, 'liboxid_library.so')
    library = c.CDLL(str((directory / name).resolve(strict=True)))
    if library.oxid_library_abi_version() != 1:
        raise RuntimeError('Unsupported Oxid library version')
    library.oxid_library_batch_v1.argtypes = [
        c.POINTER(c.c_int32), c.c_uint64, c.c_uint64, c.POINTER(c.c_int32),
        FINISH, c.c_void_p]
    library.oxid_library_batch_v1.restype = c.c_int32
    return library


def quote(library, rows):
    values = (c.c_int32 * (3 * len(rows)))(*(v for row in rows for v in row))
    prices = (c.c_int32 * len(rows))()
    results = []

    @FINISH
    def finish(context, status, completed):
        results.append((status, completed))

    status = library.oxid_library_batch_v1(
        values, len(values), len(rows), prices, finish, None)
    if status or results != [(0, len(rows))]:
        raise RuntimeError(f'Batch failed with status {status}')
    return prices


def main(directory):
    library = load(directory)
    rows = []
    number = 0
    while True:
        line = sys.stdin.buffer.readline(129)
        if line:
            number += 1
            data = line.removesuffix(b'\n')
            fields = re.split(rb'[ \t\r]+', data.strip(b' \t\r'))
            if (len(data) > 128 or len(fields) != 3
                    or not all(INT.fullmatch(field) for field in fields)
                    or not all(-(2**31) <= int(field) < 2**31 for field in fields)):
                print(f'Invalid input on line {number}', file=sys.stderr)
                return 2
            rows.append(tuple(map(int, fields)))
        if rows and (not line or len(rows) == 128):
            for price in quote(library, rows):
                print(price)
            rows.clear()
        if not line:
            return 0


if __name__ == '__main__':
    if len(sys.argv) != 2:
        sys.exit('Usage: python3 quote.py LIBRARY_DIRECTORY')
    try:
        sys.exit(main(Path(sys.argv[1])))
    except (OSError, RuntimeError, AttributeError) as error:
        sys.exit(str(error))
