# Streaming statistics and logging

Live web statistics are refreshed by the acquisition loop every five seconds.
Periodic console and systemd journal statistics are emitted every 60 seconds
by default, with the mean acquisition rate over that reporting interval.
Startup, shutdown and errors are not subject to this interval.

To restore the five-second diagnostic reporting cadence on a development host:

```sh
ZWO_LOG_INTERVAL_SECONDS=5 cargo run --release -- serve
```

The optional environment variable accepts integer seconds from 5 to 3600.
For systemd, it can also be set with an Environment= directive in a service
drop-in and applied on the next service restart. No setting is required for
normal one-minute reporting. This does not change MediaMTX or FFmpeg logging.
