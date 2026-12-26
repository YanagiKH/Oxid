"""Check allocator lifetime across successful, failed and transferred calls."""
import ctypes as c
import sys
import threading
from concurrent.futures import ThreadPoolExecutor
from pathlib import Path

Allocate = c.CFUNCTYPE(c.c_void_p, c.c_void_p, c.c_uint64)
Deallocate = c.CFUNCTYPE(None, c.c_void_p, c.c_void_p, c.c_uint64)


class Results(c.Structure):
    _fields_ = [("data", c.POINTER(c.c_int32)), ("rows", c.c_uint64),
                ("context", c.c_void_p), ("deallocate", Deallocate)]


buffers = {}
events = []


@Allocate
def reserve(context, rows):
    block = (c.c_int32 * rows)()
    address = c.addressof(block)
    buffers[address] = block
    return address


@Deallocate
def discard(context, address, rows):
    block = buffers.pop(address)
    events.append((context, len(block), rows, threading.get_ident()))


def check(name, values, rows, status, expected):
    lib = c.CDLL(str((Path(name) / sys.argv[1]).resolve()))
    assert not hasattr(lib, "oxid_library_batch_v1")
    batch = lib.oxid_library_owned_batch_v1
    batch.argtypes = [c.c_void_p, c.c_uint64, c.c_uint64, c.POINTER(Results),
                      Allocate, Deallocate, c.c_void_p]
    batch.restype = c.c_int32
    release = lib.oxid_library_release_v1
    release.argtypes = [c.POINTER(Results)]
    release.restype = c.c_int32
    result = Results()
    args = (c.c_int32 * len(values))(*values) if values else None
    events.clear()
    assert batch(args, len(values), rows, c.byref(result), reserve, discard, 13) == status
    del args
    if status:
        assert not result.data and not result.rows
        assert events == [(13, rows, rows, threading.get_ident())]
    else:
        assert not events and len(buffers) == 1
        assert result.rows == rows and result.data[:rows] == expected
        with ThreadPoolExecutor(1) as worker:
            thread = worker.submit(threading.get_ident).result()
            assert worker.submit(release, c.byref(result)).result() == 0
        assert events == [(13, rows, rows, thread)] and thread != threading.get_ident()
    assert release(c.byref(result)) == 0 and len(events) == 1
    assert not buffers and not result.rows and not result.data


check("owned", [14, 2, -15, 3], 2, 0, [7, -5])
check("owned", [14, 2, -15, 0], 2, 2, None)
check("owned", [-2147483648, -1], 1, 1, None)
check("owned_limited", [4, 2], 1, 3, None)
check("owned_flags", [6, 3, -6, 3], 2, 0, [1, 0])
check("owned_constant", [], 2, 0, [42, 42])
