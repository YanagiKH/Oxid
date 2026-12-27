"""A fresh host callback and output cell for every invocation."""
import ctypes as c
import pathlib
import sys
import threading
from concurrent.futures import ThreadPoolExecutor

integer = c.c_int32
pointer = c.POINTER(integer)
host = c.CFUNCTYPE(integer, c.c_void_p, integer, pointer)


def load(name, arity):
    library = c.CDLL(str(pathlib.Path(name, sys.argv[1]).resolve()))
    call = library.oxid_library_host_v1
    call.argtypes = [integer] * arity + [host, c.c_void_p, pointer]
    call.restype = integer
    return call


quote = load("host", 2)
limited = load("host_limited", 2)
flag = load("host_flag", 0)


def worker(rate):
    calls = []
    thread = threading.get_ident()
    value = integer(-99)
    context = integer(rate)

    @host
    def price(ptr, index, out):
        calls.append((ptr, index, threading.get_ident()))
        out[0] = rate + index
        return 0

    assert limited(3, 1, price, c.byref(context), c.byref(value)) == 3
    assert value.value == -99 and not calls
    assert quote(5, 1, price, c.byref(context), c.byref(value)) == 0
    assert value.value == rate * 5 + 10
    assert calls == [(c.addressof(context), i, thread) for i in range(5)]
    assert flag(price, None, c.byref(value)) == 0
    assert value.value == int(rate + 12 > 10)
    assert calls[-1] == (None, 12, thread)


with ThreadPoolExecutor(max_workers=8) as pool:
    list(pool.map(worker, range(-64, 65)))

calls = []


@host
def reject(_, index, out):
    calls.append(index)
    out[0] = 42
    return 9 if index == 2 else 0


result = integer(73)
assert quote(100, 1, reject, None, c.byref(result)) == 5
assert calls == [0, 1, 2] and result.value == 73
