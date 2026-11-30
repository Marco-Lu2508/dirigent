#!/bin/sh
# Stands in for the `hermes` command in the gateway tests. It is a fixed file on purpose: a script written by a test
# and executed at once can fail with "Text file busy" while another test thread forks. Per-test settings come from
# $HERMES_HOME/shim.env (shell assignments, written by tests/gateway/fake.rs):
#   FAKE_BIN    the dirigent-fake-hermes executable
#   ATTACH_LOG  file that receives one line per `gateway attach` call
#   PROXY_PORT  optional: names this port instead of the gateway's own in the attach verdict
#   ABSENT      optional: behaves like a Hermes whose gateway is absent and cannot be started (exit 5)
[ -f "$HERMES_HOME/shim.env" ] || { echo "hermes-shim: no shim.env in HERMES_HOME" >&2; exit 64; }
. "$HERMES_HOME/shim.env"
export DIRIGENT_FAKE_HERMES_LIFETIME_SECS=120
# The fake's CLI has no global -p option.
if [ "$1" = "-p" ] && [ "$3" = "gateway" ]; then shift 2; fi
if [ "$1" = "gateway" ] && [ "$2" = "attach" ]; then
  echo "$*" >> "$ATTACH_LOG"
  if [ -n "$ABSENT" ]; then
    echo '{"state":"absent"}'
    exit 5
  fi
  if [ -n "$PROXY_PORT" ]; then
    out=$("$FAKE_BIN" "$@")
    code=$?
    printf '%s\n' "$out" | sed "s#127.0.0.1:[0-9]*/#127.0.0.1:$PROXY_PORT/#"
    exit $code
  fi
fi
exec "$FAKE_BIN" "$@"
