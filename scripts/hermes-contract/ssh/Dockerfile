FROM ubuntu:24.04

# HM-H10: the Hermes side of the SSH pair. Pinned Hermes in a venv (`hermes` and `python3`, which the state.db check runs, are linked into PATH for non-interactive ssh),
# the fake LLM, and sshd with key authentication only. Ubuntu matches the glibc of the CI runner, so the host-built
# fake LLM binary runs unchanged. run-ssh.sh copies this file and the other pair files into a scratch build context.
# HERMES_VERSION is the label `hermes --version` must print. HERMES_REF is the upstream git commit that is installed:
# PyPI's hermes-agent is a different release line, so the pin is the commit, not a PyPI version.
ARG HERMES_VERSION=0.23.3
ARG HERMES_REF=caafe5389ae585ef77387a962aee05b1bcf17029

# Ubuntu 24.04 ships Python 3.12, too old for Hermes' uv.lock (3.14). uv is fetched from the pinned release with a
# sha256 check, and it provides the 3.14 interpreter. UV_PYTHON_INSTALL_DIR keeps that interpreter under /opt, so the
# dirigent user can read it through the venv symlink.
ENV UV_PYTHON_INSTALL_DIR=/opt/uv-python

# Hermes is installed editable from the tagged checkout: Hermes refuses wheel builds (git+https installs cannot work),
# and its [tool.uv] Pillow override only applies to checkout installs. The override file is passed on the command line
# because browser-harness pins pillow 12.3.0. The checkout belongs to root and `hermes --version` runs git in it as the
# dirigent user (over ssh), so git needs the system-wide safe.directory entry, or the version reads `vunknown`.
RUN apt-get update \
    && DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends \
        openssh-server ca-certificates curl git \
    && rm -rf /var/lib/apt/lists/* \
    && curl -fsSL -o /tmp/uv.tar.gz "https://github.com/astral-sh/uv/releases/download/0.13.13/uv-x86_64-unknown-linux-gnu.tar.gz" \
    && echo "f5721ccf97321af0b405ca7d615a830a332848e3dfb293bcd93e95c829ab37a9  /tmp/uv.tar.gz" | sha256sum -c - \
    && tar -xzf /tmp/uv.tar.gz -C /tmp \
    && install -m 0755 /tmp/uv-x86_64-unknown-linux-gnu/uv /tmp/uv-x86_64-unknown-linux-gnu/uvx /usr/local/bin/ \
    && rm -rf /tmp/uv.tar.gz /tmp/uv-x86_64-unknown-linux-gnu \
    && git clone --quiet --depth 1 --branch "v${HERMES_VERSION}" https://github.com/NousResearch/hermes-agent.git /opt/hermes-src \
    && actual_ref="$(git -C /opt/hermes-src rev-parse HEAD)" \
    && if [ "${actual_ref}" != "${HERMES_REF}" ]; then \
         echo "Dockerfile: tag v${HERMES_VERSION} resolves to ${actual_ref}, expected HERMES_REF ${HERMES_REF}" >&2; exit 1; fi \
    && printf '%s\n' 'Pillow==13.0.0' > /opt/hermes-overrides.txt \
    && uv venv --quiet --python 3.14 /opt/hermes-venv \
    && uv pip install --quiet --python /opt/hermes-venv/bin/python --override /opt/hermes-overrides.txt -e "/opt/hermes-src[acp]" \
    && chmod -R a+rX /opt/uv-python /opt/hermes-venv /opt/hermes-src \
    && git config --system --add safe.directory /opt/hermes-src \
    && ln -s /opt/hermes-venv/bin/hermes /usr/local/bin/hermes \
    && ln -s /opt/hermes-venv/bin/python /usr/local/bin/python3 \
    && short_ref="$(printf '%s' "${HERMES_REF}" | cut -c1-12)" \
    && actual="$(hermes --version)" \
    && echo "hermes: ${actual}" \
    && case "${actual}" in *"Hermes Agent v${HERMES_VERSION} "*"local ${short_ref}"*) ;; \
         *) echo "Dockerfile: installed Hermes is not v${HERMES_VERSION} (commit ${short_ref}); got: ${actual}" >&2; exit 1 ;; esac \
    && rm -rf /root/.cache \
    && useradd --create-home --shell /bin/sh dirigent \
    && mkdir -p /run/sshd /home/dirigent/.ssh \
    && ssh-keygen -A

COPY dirigent-fake-llm /usr/local/bin/dirigent-fake-llm
COPY fake-llm-script.json /opt/dirigent/fake-llm-script.json
COPY sshd_config /etc/ssh/sshd_config.d/dirigent.conf
COPY setup.sh /usr/local/bin/hermes-remote-setup
COPY authorized_keys /home/dirigent/.ssh/authorized_keys

RUN chown -R dirigent:dirigent /home/dirigent/.ssh \
    && chmod 700 /home/dirigent/.ssh \
    && chmod 600 /home/dirigent/.ssh/authorized_keys \
    && chmod 755 /usr/local/bin/hermes-remote-setup /usr/local/bin/dirigent-fake-llm

EXPOSE 22
CMD ["/usr/local/bin/hermes-remote-setup"]
