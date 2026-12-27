"""Build the package and compare all three clients with the published rate table."""
import argparse
import hashlib
import itertools
import os
from pathlib import Path
import shutil
import subprocess
import sys
import tempfile


APP = Path(__file__).resolve().parent
WINDOWS = sys.platform == 'win32'
SUFFIX = '.exe' if WINDOWS else ''


def run(command, cwd, data=b'', status=0, env=None, quiet=False):
    result = subprocess.run(command, cwd=cwd, input=data, capture_output=True,
                            env=env, timeout=180)
    if result.returncode != status or (quiet and not status and result.stderr):
        message = (result.stdout[:500] + result.stderr[:1500]).decode(errors='replace')
        raise RuntimeError(f'{command[0]} exited with {result.returncode}\n{message}')
    return result


def build(options, work):
    project = work / 'package'
    project.mkdir()
    for name in ('oxid.lock', 'oxid.toml'):
        shutil.copyfile(APP / name, project / name)
    shutil.copytree(APP / 'src', project / 'src')
    archive = work / 'rates.oxpkg.tar'
    env = dict(os.environ, OXID_LLVM_BIN=str(options.llvm_bin), OXID_CACHE_DIR=str(work / 'cache'))

    def oxid(*args, cwd=project):
        run([options.oxid, *args], cwd, env=env)

    oxid('check', '--frozen')
    oxid('test', '--frozen')
    oxid('package', '--frozen', '--output', archive)
    checksum = hashlib.sha256(archive.read_bytes()).hexdigest()
    oxid('package', '--verify', archive, '--sha256', checksum)
    oxid('package', '--extract', archive, '--sha256', checksum, '--output', work / 'unpacked')
    source = work / 'unpacked' / 'source'
    oxid('test', '--frozen', cwd=source)
    dist = work / 'rates'
    oxid('library', '--frozen', '--batch', '--rust', '--export', 'crate::quote',
         '--output', dist, cwd=source)
    shutil.rmtree(project)
    shutil.rmtree(source)

    rpath = '@loader_path' if sys.platform == 'darwin' else '$ORIGIN'
    clang = options.llvm_bin / ('clang' + SUFFIX)
    c_link = ['oxid_library.lib'] if WINDOWS else ['-L.', '-loxid_library', f'-Wl,-rpath,{rpath}']
    rust_link = [] if WINDOWS else ['-C', f'link-arg=-Wl,-rpath,{rpath}']
    run([clang, '-std=c11', '-O2', '-Wall', '-Wextra', '-Werror', '-I.',
         APP / 'clients' / 'quote.c', *c_link, '-o', 'quote-c' + SUFFIX], dist)
    run([options.rustc, '--edition=2021', '-O', '-Dwarnings', '-Lnative=.',
         APP / 'clients' / 'quote.rs', *rust_link, '-o', 'quote-rust' + SUFFIX],
        dist, env=dict(env, OXID_BINDINGS=str(dist / 'oxid_library.rs')))
    shutil.copyfile(APP / 'clients' / 'quote.py', dist / 'quote.py')
    deployed = work / 'installed'
    dist.rename(deployed)
    return deployed


def compare(dist):
    data = bytearray()
    expected = []
    for grams, (zone, tariff), express in itertools.product(
            range(1, 30001), enumerate(((350, 65), (550, 100), (750, 135)), 1), (0, 1)):
        data.extend(f'{grams} {zone} {express}\n'.encode('ascii'))
        base, extra = tariff
        price = base + ((grams + 499) // 500 - 1) * extra
        expected.append(str(price + (price + 1) // 2 if express else price))
    data.extend(b'-2147483648 1 0\n2147483647 1 0\n0 1 0\n30001 3 0\n'
                b'500 0 0\n500 4 1\n501 1 -1\n501 3 2\n+501\t1 1\r\n1000 3 0')
    expected.extend(['-1'] * 4 + ['-2'] * 2 + ['-3'] * 2 + ['623', '885'])
    invalid = (b'100 1', b'100 1 1 2', b'100 1.0 0', b'0x10 3 0', b'1_0 1 1',
               b'1 2 2147483648', b'-2147483649 1 0', b'1 2 0\x00', b'\xff 1 1',
               b'\n', b'1 1 1' + b' ' * 124, b'1+1 2 1', b'1 1 1\x1a')
    for command in ([dist / ('quote-c' + SUFFIX)], [dist / ('quote-rust' + SUFFIX)],
                    [sys.executable, '-I', 'quote.py', '.']):
        result = run(command, dist, bytes(data), quiet=True)
        lines = result.stdout.decode('ascii').splitlines()
        if lines != expected:
            first = next(i for i, pair in enumerate(itertools.zip_longest(lines, expected), 1)
                         if pair[0] != pair[1])
            raise RuntimeError(f'{command[0]} returned the wrong result on line {first}')
        if run(command, dist, quiet=True).stdout:
            raise RuntimeError('Empty input produced output')
        longest = b'1 1 0' + b' ' * 123
        if run(command, dist, longest + b'\n' + longest, quiet=True).stdout.splitlines() != [b'350'] * 2:
            raise RuntimeError('A line of exactly 128 bytes was rejected')
        partial = run(command, dist, b'1 1 0\n' * 129 + b'bad', status=2)
        if (partial.stdout.splitlines() != [b'350'] * 128
                or partial.stderr.splitlines() != [b'Invalid input on line 130']):
            raise RuntimeError('The client failed to preserve completed batches')
        for line in invalid:
            bad = run(command, dist, b'501 1 1\n' + line, status=2)
            if bad.stdout or bad.stderr.splitlines() != [b'Invalid input on line 2']:
                raise RuntimeError(f'{command[0]} mishandled invalid input {line!r}')
        print(f'{Path(command[0]).name} passed {len(expected)} quotes, empty input and '
              f'{len(invalid)} invalid input cases')


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--oxid', default=os.environ.get('OXID', 'oxid'))
    parser.add_argument('--llvm-bin', type=Path, default=os.environ.get('OXID_LLVM_BIN'))
    parser.add_argument('--rustc', default=os.environ.get('RUSTC', 'rustc'))
    options = parser.parse_args()
    if not options.llvm_bin:
        parser.error('set OXID_LLVM_BIN or pass --llvm-bin')
    options.llvm_bin = options.llvm_bin.resolve(strict=True)
    for name in ('oxid', 'rustc'):
        program = getattr(options, name)
        if os.path.dirname(program):
            setattr(options, name, str(Path(program).absolute()))
    with tempfile.TemporaryDirectory(prefix='parcel-rates-') as temp:
        compare(build(options, Path(temp).resolve()))


if __name__ == '__main__':
    main()
