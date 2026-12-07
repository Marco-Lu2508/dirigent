# Computer use (virtual desktop)

Computer use gives an agent a virtual screen it can see. The server runs an `Xvfb` display, captures it as JPEG frames
and publishes them on the event socket as `GlobalEvent::Desktop(DesktopEvent::Frame { .. })`. Input (keys, pointer) has
a route, but no input sink is built, so every input request is refused (see Input below).

## Settings

The `desktop` section of the settings. This example is the real default; a test compares it with the code
(`crates/dirigent-desktop/tests/doc_golden.rs`).

```json
{
  "enabled": false,
  "fps": 5,
  "quality": 60
}
```

- `enabled`: computer use may be started. Default `false`.
- `fps`: frames per second. The supervisor clamps it to 1 to 15.
- `quality`: JPEG quality. The settings range is given by the `DESKTOP_QUALITY_*` constants in
  `crates/dirigent-types/src/media.rs`.

## The sandbox gate

The desktop starts only when all of this holds, checked in this order inside `Supervisor::start`, before any process,
file or directory is touched:

1. `DIRIGENT_SANDBOX` is exactly `1` AND `/.dockerenv` exists (`dirigent_desktop::is_sandboxed`). Otherwise the start
   answers `409` with code `not_sandboxed`. A host install never passes, whatever the settings say. The gate is described
   in [the sandbox gate](../security/sandbox-gate.md).
2. `desktop.enabled` is `true` in the settings (default `false`). Otherwise `409` with code `disabled`.
3. The size is 64 to 4096 pixels per side (`400 bad_size`) and no desktop runs yet (`409 already_running`).

Error bodies are a stable `code` and a fixed sentence; they never contain a path, a command line or X server output.

## Routes

| Route | Meaning |
| --- | --- |
| `GET /api/v1/desktop/status` | `enabled`, `sandboxed`, `running`, `width`, `height` |
| `POST /api/v1/desktop/start` | body `{ "width", "height" }`; answers the status |
| `POST /api/v1/desktop/stop` | stops the desktop; `204` |
| `POST /api/v1/desktop/input` | input request; always `501` `unsupported` in this build (see Input) |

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
  server also stops the desktop when it stops.
- Capture is `GetImage` on the root window through the pure-Rust `x11rb` connection, encoded to JPEG at `desktop.quality`
  and emitted at `desktop.fps`. The shared-memory extension (`MIT-SHM`) needs unsafe code, which the workspace forbids,
  so only the plain request is used. A tick is skipped when an encode runs long.
- Frames are live-only: while no connection listens nothing is published, and the replay ring keeps a frame without its
  picture, so old pictures never sit in memory. A client that lags is told to resync by the socket loop.

## Input

`POST /api/v1/desktop/input` runs the checks, then answers `501` `unsupported`. No XTEST sink exists: the workspace
`x11rb` pin has no `xtest` feature, and unsafe code is forbidden. The UI hides the input control on this answer. Input
does not work in any build of this tree until a sink is added.

## Image

The repository `Dockerfile` has one runtime stage and no sandbox stage. Nothing in this tree sets `DIRIGENT_SANDBOX=1`
or installs `xvfb` and `x11-utils` into an image. A sandbox image with both is a follow-up. Until it exists, the desktop
cannot start from any image built from this repository.

## Benchmark

`cargo run -p dirigent-bench -- desktop_frame_encode` times the JPEG encode of one 320x240 frame at the default quality.
The budget is p95 under 16 ms. It is new in P5, so it is recorded and not gated: the command prints the measured numbers
and exits 0. No measured number is written in this document.

## What is verified

- The gate's decision is tested with injected lookups (`crates/dirigent-desktop/tests/gate.rs`). The input keysym and
  rate-limit logic is tested with a recording sink (`crates/dirigent-desktop/tests/input.rs`). The routes are tested
  with a fake `Xvfb` script in `crates/dirigent-server/tests/desktop_routes.rs` and `desktop_input_route.rs`.
- The settings example above equals `DesktopSettings::default()` (`crates/dirigent-desktop/tests/doc_golden.rs`).
- The JPEG encode is tested on a synthetic frame (`crates/dirigent-desktop/tests/capture.rs`).

## What is not verified

- Capture against a real `Xvfb` is not verified on the build host. The test in `capture.rs` is skipped with a printed
  reason when `Xvfb` is not on `PATH` and `DIRIGENT_REQUIRE_XVFB` is unset. CI must set the variable so it cannot be
  skipped.
- No input is ever sent: the input route answers `501` in every build.
- No `MIT-SHM` path. Capture is plain `GetImage` only.
- No sandbox image has been built or run.

## Tests

`cargo test -p dirigent-desktop` runs the gate, capture, JPEG and doc golden tests. The route tests for the desktop run
with `cargo test -p dirigent-desktop -p dirigent-server --test desktop_routes`.
