# Retry a command

Run a program again if it exits with an error or takes too long. Use Linux
with glibc 2.34 or later.

```sh
cd apps/retry
oxid build --profile release
.oxid/bin/retry --attempts 3 --delay-ms 500 --timeout-ms 5000 -- /usr/bin/test -s report.csv
```

This example checks for a nonempty file up to three times, waiting half a
second between attempts. Each attempt has five seconds to finish. Use
retries only for work that is safe to repeat.

Put the absolute path to the program after `--`. Arguments are passed
directly, including spaces and empty strings. The program uses the current
directory, environment and standard streams.

| Option | Default | Meaning |
| --- | --- | --- |
| `--attempts N` | 1 | Maximum number of runs, including the first. |
| `--delay-ms N` | 250 | Wait between failed attempts, in milliseconds. |
| `--timeout-ms N` | 0 | Time allowed per run, in milliseconds. Zero disables the limit. |

The first success stops the retries. Otherwise the last exit code is
returned. A signal gives 128 plus the signal number. A timeout gives 124.
Invalid arguments give 64. A command that cannot start gives 126 or 127
and is never retried. A runtime failure gives 125.

Press Ctrl+C or send SIGTERM to stop the current attempt and cancel all
retries. The runner returns 130. On cancellation or timeout, it sends
SIGTERM to the direct child, allows about 250 milliseconds for shutdown,
then kills and reaps it if necessary. Programs that create their own
children must manage those children themselves.

To update, build and test the new copy in a separate directory. Run
`oxid test` and try `.oxid/bin/retry -- /bin/true` before replacing the
installed executable. Keep the previous binary to roll back.
