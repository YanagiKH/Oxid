"""Check result prefixes, fuel accounting and context release through ctypes."""
import ctypes as c
import sys
import threading
from pathlib import Path

Finish = c.CFUNCTYPE(None, c.c_void_p, c.c_int32, c.c_uint64)
pending = {}
events = []


@Finish
def finish(context, status, completed):
    args, out = pending.pop(context)
    events.append((status, completed, list(out), threading.get_ident()))


def check(name, rows, values, status, completed, expected):
    lib = c.CDLL(str((Path(name) / sys.argv[1]).resolve()))
    assert not hasattr(lib, "oxid_library_visit_v1")
    batch = lib.oxid_library_batch_v1
    batch.argtypes = [c.c_void_p, c.c_uint64, c.c_uint64, c.c_void_p, Finish, c.c_void_p]
    batch.restype = c.c_int32
    args = (c.c_int32 * len(values))(*values) if values else None
    out = (c.c_int32 * rows)(*([91] * rows))
    pending[7] = (args, out)
    events.clear()
    assert batch(args, len(values), rows, out, finish, 7) == status
    assert not pending
    assert events == [(status, completed, expected, threading.get_ident())]
    if args is not None:
        for a, b in ((c.byref(args, 1), out), (args, c.byref(out, 1))):
            pending[7] = (args, out)
            events.clear()
            assert batch(a, len(values), rows, b, finish, 7) == 4
            assert not pending and events == [(4, 0, expected, threading.get_ident())]


check("batch", 3, [14, 2, 21, -2, 5, 0], 2, 2, [7, -10, 91])
check("flags", 3, [14, 2, 21, -2, 1, 3], 0, 3, [1, 0, 0])
check("empty_args", 3, [], 0, 3, [42, 42, 42])
check("limited", 2, [14, 2, 21, 2], 3, 1, [7, 91])
