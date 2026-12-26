# Counter service

Read or update a shared number over HTTP. The service starts at zero and saves
each change in `counter.db` in the working directory.

On Linux or macOS, open this directory and run these commands with Oxid and
[LLVM 19.1.7](../../docs/TYPED_PROJECTS.md) installed.

```sh
oxid test
oxid build --profile release
.oxid/bin/counter-service 7878
```

In a second terminal, read the current value and change it from 0 to 37.

```sh
curl http://127.0.0.1:7878/counter
curl -X PUT -H 'Content-Type: application/json' \
  --data '{"expected":0,"value":37}' http://127.0.0.1:7878/counter
```

The first request returns `{"value":0}` on a new database. The update returns
`{"value":37}`. Repeat the update and the service returns HTTP 409 with the
current value. Check that value before retrying. Both numbers must be integers
from 0 to 2147483647.

## Use SQLite on Linux

Install the SQLite development headers before building the server. On Debian
and Ubuntu install `libsqlite3-dev`. Run the server with `--sqlite` to store
the counter in `counter.sqlite3` in the working directory.

```sh
.oxid/bin/counter-service 7878 --sqlite
```

You can start another instance on a different port in the same directory.
Each instance shares the same row. It uses three read-only connections and
one writer. When the writer is ready to commit, existing reads finish
and new reads wait for the commit. If another process briefly holds a
read lock, the service retries the commit without repeating the update.
Each update checks the current value and saves the new value
in one transaction. HTTP 409 means another update changed the
value. HTTP 503 means the database is busy. Wait briefly, read the current
value and decide whether to retry.

The SQLite and default file stores are independent. Switching stores leaves
the other file unchanged. Use SQLite's backup tools for a live database.
Keep the database in place while the service is running. Stop all instances
before replacing the file or restoring a backup.

## Use HTTPS on Linux

Build with the OpenSSL 3 development headers installed. On Debian and Ubuntu,
install `libssl-dev` and `openssl`. The server also needs `libssl.so.3` at runtime.

Use a certificate valid for `127.0.0.1`. Put its PEM certificate chain and
matching unencrypted private key in a single file outside the project.
Allow only the service account to read it. Pass the file as the final
argument (up to 256 bytes).

```sh
.oxid/bin/counter-service 8443 --tls "$HOME/certs/server.pem"
```

In another terminal, use the public CA certificate to verify the server.

```sh
curl --cacert "$HOME/certs/ca.pem" https://127.0.0.1:8443/counter
```

To combine HTTPS and SQLite, put `--sqlite` before `--tls`.

```sh
.oxid/bin/counter-service 8443 --sqlite --tls "$HOME/certs/server.pem"
```

The server accepts TLS 1.2 and 1.3. If it cannot load the identity, it exits
without serving requests. HTTPS does not restrict which local users can update
the counter.

## Running the service

- Use a trusted machine. Anyone who can reach the local port can read and
  change the counter. The service listens on IPv4 loopback. Plain HTTP is the default.
- Send one HTTP/1.1 request per connection. Include `Host` and, for updates,
  `Content-Length`. Keep the JSON body within 512 bytes and the entire
  request within 4096 bytes. Chunked uploads are unsupported.
- Up to eight requests can be in progress. Each connection has five seconds
  after acceptance to complete. The service requests cancellation of overdue
  SQLite work and releases the connection after cleanup. An update that
  already committed remains saved. Press Ctrl+C to stop accepting new
  requests and finish pending transactions.
- Only one process can open `counter.db` for updates. A successful write
  syncs the new record before replying. If a connection drops, read the
  counter again to see whether the update took effect.
- Stop the service before copying `counter.db` for backup. On restart it uses
  the newest intact record of the last two. If both records are unreadable,
  restore a backup before restarting. An empty file starts a new counter.

## Inspect activity

```sh
curl http://127.0.0.1:7878/metrics
```

Each process reports its own JSON counters. They reset on restart.
Reading this endpoint leaves the stored counter unchanged.

| Field | What it counts |
|---|---|
| `reads` | Successful reads of `/counter` |
| `updates` | Changes saved before sending the response |
| `conflicts` | Updates refused because the expected value was stale |
| `busy` | Requests refused because SQLite was busy or locked |
| `timeouts` | Connections closed at the five-second deadline |
| `active` | Connections in use, including this request |
| `peak` | Most client connections in use at the same time |
| `db_active` | SQLite connections currently assigned to requests |
| `db_peak` | Most SQLite connections assigned at once |
| `db_waits` | Requests that waited for a free SQLite connection |

The three database fields stay at zero with the default file store.

## Measure local HTTPS updates

With the Linux release binary built, run the following command from this
directory. It starts a temporary server and uses a separate database. It
requires Python 3.12 and the OpenSSL command-line tool.

```sh
python3 ../../scripts/load_counter_service.py .oxid/bin/counter-service \
  --clients 8 --seconds 60 --output /tmp/counter-results.json
```

Pass `--sqlite` to measure the SQLite store. Each successful update adds one.
The report records latency, reads, conflicts and successful updates. It checks
the responses against the server's metrics and verifies the saved value
after restarting the service. With SQLite it also checks the file for
corruption and reads the stored row directly after shutdown.

For a mix of reads and updates, use `--readers` to choose how many clients
only read. The remaining clients compete to update the counter. This example
runs for ten minutes at a target of 120 requests per second across all clients.

```sh
python3 ../../scripts/load_counter_service.py .oxid/bin/counter-service \
  --clients 8 --readers 3 --sqlite --seconds 600 --rate 120 \
  --sample-seconds 30 --output /tmp/counter-mixed.json
```

Omit `--rate` to run without a rate limit. Each sample includes service
counters, resident memory in KiB, thread count and open file descriptors on
Linux. The test prints samples as it runs and includes them in the final
report. Use a new output path for each run.

## Test interruption and recovery

On Linux, use the following command to build and test the service, interrupt
an SQLite transaction, restart the server and run a short HTTPS load test.
Set `OXID_LLVM_BIN` to the directory containing the LLVM 19.1.7 tools.
Choose an output directory that does not exist yet.

```sh
python3 ../../scripts/verify_counter_endurance.py "$(command -v oxid)" \
  --llvm-bin "$OXID_LLVM_BIN" --output /tmp/counter-check --sample
```

Omit `--sample` to run the full 48-hour test. Both modes use three readers
and five writers with a target of 120 requests per second. The tests use
temporary databases. The output includes the package, native executables,
failure tests in `result.json`, observations in `load.json` and a summary in
`endurance.json`. The summary includes the largest observed memory use,
thread count and file descriptor count. A short run always reports
`completed_48_hours` as false.
