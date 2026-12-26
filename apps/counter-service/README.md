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

## Running the service

- Use a trusted machine. Anyone who can reach the local port can read and
  change the counter. The service listens on IPv4 loopback and uses plain HTTP.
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
