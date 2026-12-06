#!/bin/sh
# Fake Office converter for the ED17 tests. It is started as `fake_converter.sh --to html -- <copy>`, so the copy is
# the last argument. Its behaviour comes from the first two lines of the copy: `mode=<name>` and `pid=<file>`.
# Only shell builtins are used, because the converter runs with an empty environment.
for last; do :; done
{ IFS= read -r mode_line; IFS= read -r pid_line; } < "$last"
mode="${mode_line#mode=}"
pidfile="${pid_line#pid=}"
case "$mode" in
  ok)
    printf '<p>ok</p>\n'
    ;;
  env)
    printf '<p>%s</p>\n' "${HOME:-unset}"
    ;;
  path)
    printf '<p>%s</p>\n' "$last"
    ;;
  sleep)
    printf '%s' "$$" > "$pidfile"
    exec sleep 60
    ;;
  exit3)
    printf '%2000s' '' | tr ' ' E >&2
    exit 3
    ;;
  script)
    printf '<script>x</script><p>y</p>\n'
    ;;
  *)
    exit 1
    ;;
esac
