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
  after acceptance to complete. Press Ctrl+C to stop the service.
- Only one process can open the database for updates. A successful write
  syncs the new record before replying. If a connection drops, read the
  counter again to see whether the update took effect.
- Stop the service before copying `counter.db` for backup. On restart it uses
  the newest intact record of the last two. If both records are unreadable,
  restore a backup before restarting. An empty file starts a new counter.

## Measure local HTTPS updates

With the Linux release binary built, run the following command from this
directory. It starts a temporary server and uses a separate database. It
requires Python 3.12 and the OpenSSL command-line tool.

```sh
python3 ../../scripts/load_counter_service.py .oxid/bin/counter-service \
  --clients 8 --seconds 60 --output /tmp/counter-results.json
```

Each successful request adds one. The report records request latency,
conflicts and successful updates. The test restarts the server and checks
that the saved value equals the number of successful updates.
