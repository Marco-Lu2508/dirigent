# Computer use (virtual desktop)

Computer use gives an agent a virtual screen it can see. The server runs an `Xvfb` display, captures it as JPEG frames
and publishes them on the event socket as `GlobalEvent::Desktop(DesktopEvent::Frame { .. })`. Input (keys, pointer) is a
separate task (PFM2) and is not part of this feature yet.

## The sandbox gate

The desktop starts only when all of this holds, checked in this order inside `Supervisor::start`, before any process,
file or directory is touched:

1. `DIRIGENT_SANDBOX` is exactly `1` AND `/.dockerenv` exists (`dirigent_desktop::is_sandboxed`). Otherwise the start
   answers `409` with code `not_sandboxed`. A host install never passes, whatever the settings say.
2. `desktop.enabled` is `true` in the settings (default `false`). Otherwise `409` with code `disabled`.
3. The size is 64 to 4096 pixels per side (`400 bad_size`) and no desktop runs yet (`409 already_running`).

Error bodies are a stable `code` and a fixed sentence; they never contain a path, a command line or X server output.

## Routes

| Route | Meaning |
| --- | --- |
| `GET /api/v1/desktop/status` | `enabled`, `sandboxed`, `running`, `width`, `height` |
| `POST /api/v1/desktop/start` | body `{ "width", "height" }`; answers the status |
| `POST /api/v1/desktop/stop` | stops the desktop; `204` |

The routes add no authentication of their own. They sit behind the server's session cookie and CSRF check like every
other route, so they are network-exposed exactly as far as the server itself is. Do not publish the server's port
without its access token.

## How it runs

- `Xvfb :<n> -screen 0 <w>x<h>x24 -nolisten tcp`: the argument list is an array, no shell is involved, TCP is never
  open, the child gets only `PATH` in its environment and its own process group.
- The display number is the first of 99 to 199 whose `/tmp/.X<n>-lock` and `/tmp/.X11-unix/X<n>` do not exist.
- `/tmp/.X11-unix` is created with mode `0700`; an existing one must be a real directory of the server's user and is
  tightened to `0700`, otherwise the start fails with `socket_dir`.
- Stop sends `SIGTERM` to the process group, `SIGKILL` after 1.5 s, then removes the lock file and the socket. The
  binary also stops the desktop when the server stops.
- Capture is `GetImage` on the root window through the pure-Rust `x11rb` connection, encoded to JPEG at
  `desktop.quality` and emitted at `desktop.fps` (1 to 15). The shared-memory (`MIT-SHM`) path needs unsafe code and
  the workspace forbids it, so only the plain request is used. A tick is skipped when an encode runs long.
- Frames are live-only: while no connection listens nothing is published, and the replay ring keeps a frame without
  its picture, so ten thousand pictures never sit in memory. A client that lags is told to resync by the socket loop.

## Image

The sandbox image sets `ENV DIRIGENT_SANDBOX=1` and installs `xvfb` and `x11-utils`. The repository `Dockerfile` has one
runtime stage and no separate sandbox target, so it is unchanged here; a sandbox image build line is a follow-up.

## Tests

`cargo test -p dirigent-desktop -p dirigent-server --test desktop_routes` runs the gate, the routes with a fake `Xvfb`
script and the frame rate. The capture test against a real `Xvfb` is skipped with a printed reason when `Xvfb` is not on
`PATH` and `DIRIGENT_REQUIRE_XVFB` is unset; set the variable in CI so it cannot be skipped.
