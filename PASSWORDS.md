# Web password management

The web control panel uses server-side sessions with username `admin`.
The password is stored as a salted Argon2id PHC hash in `auth.phc`, next to
`video.toml`, unless `ZWO_AUTH_CONFIG` selects another path. On Unix, new files
are mode 0600. Keep this file private and out of Git and release archives.

## First start and migration

If `auth.phc` is absent, `ZWO_WEB_PASSWORD` initializes it automatically.
Once the file exists, it takes precedence over the old environment variable.
Invalid or unreadable hashes fail closed. Loopback-only access without either
an initialized hash or the environment variable remains possible. To enable
password protection in that mode, stop the application and run
`zwo-camera-studio reset-password` from the same configuration environment.
The command prompts twice without echo and does not need a camera.

The legacy environment file is not automatically removed: the service account
cannot modify root-owned systemd configuration. For existing Linux installs,
verify the new application and hash first, then remove the old `EnvironmentFile`
reference from the systemd unit, reload systemd, restart, and verify login again
before securely removing the obsolete plaintext file. Do not copy the password
into the terminal history, Git, logs, or support messages.

## Change password

Open Security in the authenticated web panel. Enter the current password and
confirm the new one. The new password must be different and contain 8–128
printable ASCII characters without spaces. The server verifies the old password,
then atomically replaces the hash file before updating in-memory authentication.
The video acquisition and MediaMTX processes are not restarted. All existing sessions are invalidated immediately and the browser returns to
the sign-in page. The old password no longer works.

## Sessions and sign-out

The sign-in page is returned as HTTP 401 when no valid session exists, without
a `WWW-Authenticate` challenge. The unauthenticated 401 response is deliberately
retained for the existing installer/updater and rollback health checks. The
control APIs return 401 without a session. HTTP Basic clients must migrate to
`POST /api/security/login` with JSON `username` and `password`, and retain the
returned cookie. All state-changing requests require `X-ZWO-Request: 1`;
password changes additionally require `X-ZWO-Password-Change: 1`. No CORS
permissions are granted to other origins.

Sessions use 256-bit random tokens, live only in server memory, and expire after
12 hours (absolute lifetime, not extended by polling). The cookie is host-only,
HttpOnly, SameSite=Strict, and Secure when native HTTPS is enabled. Up to 32
sessions are retained; signing in beyond that limit evicts the oldest session.
Signing out revokes the current token on the server; changing the password or
restarting the service revokes all sessions. The separately served media paths
remain anonymous and are unaffected by sign-out.

Argon2 verification runs on a blocking worker, not the SDK thread. Only one
login can verify credentials at a time; failed attempts trigger a global
two-second cooldown. This is a basic mitigation, not a complete defense against
denial of service or distributed guessing. Measure performance on the Pi before
release. Existing password hash files and offline recovery are unchanged.

## Local recovery (service stopped)

On Linux, with the current installation layout:

```sh
sudo systemctl stop zwo-camera-studio
sudo -u zwo-studio env ZWO_AUTH_CONFIG=/var/lib/zwo-camera-studio/auth.phc \
  /opt/zwo-camera-studio/zwo-camera-studio reset-password
sudo systemctl start zwo-camera-studio
```

On a development machine, stop the running instance, then run `cargo run
--release -- reset-password` using the same configuration paths as `serve`.
Do not reset while a server using the same credentials file is running.

## Transport security

Credentials and session cookies can be read on an untrusted network unless TLS is used.
Configure the optional native TLS mode as documented in TLS.md. The separately
served RTSP, HLS and WebRTC video paths are not protected by this web password.
RTSP remains unencrypted. Do not expose these ports to the Internet.
