#!/bin/sh
# Container entrypoint of the SSH pair. Runs as root: starts the fake LLM as the dirigent user, writes the throwaway
# Hermes home, then runs sshd in the foreground so the container lives as long as the suite.
set -eu

HOME_DIR=/home/dirigent/hermes-home
CWD_DIR=/home/dirigent/cwd
mkdir -p "$HOME_DIR" "$CWD_DIR"
chown -R dirigent:dirigent /home/dirigent

# Fake LLM on loopback, serving the committed script. It never reaches a real provider.
PORT_FILE=/home/dirigent/fake-llm.port
rm -f "$PORT_FILE"
su -s /bin/sh dirigent -c "/usr/local/bin/dirigent-fake-llm --script /opt/dirigent/fake-llm-script.json --addr 127.0.0.1:0 --port-file $PORT_FILE" &
i=0
while [ ! -s "$PORT_FILE" ] && [ "$i" -lt 50 ]; do
    sleep 0.1
    i=$((i + 1))
done
[ -s "$PORT_FILE" ] || { echo "hermes-remote-setup: the fake LLM did not start" >&2; exit 1; }
FAKE_PORT="$(cat "$PORT_FILE")"

# Throwaway config.yaml: a custom OpenAI-compatible provider at the fake LLM, with the dummy key from the environment.
cat > "$HOME_DIR/config.yaml" <<EOF
model:
  provider: dirigent-fake
  default: fake-a
providers:
  dirigent-fake:
    api: http://127.0.0.1:${FAKE_PORT}/v1
    key_env: DIRIGENT_CONTRACT_KEY
    models:
      fake-a: {}
      fake-b: {}
platform_toolsets:
  acp: [hermes-acp, clarify]
EOF
chown dirigent:dirigent "$HOME_DIR/config.yaml"

# One synthetic memory entry for the admin test: Hermes edits and deletes memory entries through its API, but cannot
# create them.
mkdir -p "$HOME_DIR/memories"
printf '%s\n' 'contract-synthetic-memory entry' > "$HOME_DIR/memories/MEMORY.md"
chown -R dirigent:dirigent "$HOME_DIR"

exec /usr/sbin/sshd -D -e
