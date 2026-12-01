FROM ubuntu:24.04

# HM-H10: the Hermes side of the SSH pair. Pinned Hermes in a venv (linked into PATH for non-interactive ssh),
# the fake LLM, and sshd with key authentication only. Ubuntu matches the glibc of the CI runner, so the host-built
# fake LLM binary runs unchanged. run-ssh.sh copies this file and the other pair files into a scratch build context.
ARG HERMES_VERSION=0.23.3

RUN apt-get update \
    && DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends \
        openssh-server python3 python3-venv ca-certificates \
    && rm -rf /var/lib/apt/lists/* \
    && python3 -m venv /opt/hermes-venv \
    && /opt/hermes-venv/bin/pip install --no-cache-dir "hermes-agent==${HERMES_VERSION}" \
    && ln -s /opt/hermes-venv/bin/hermes /usr/local/bin/hermes \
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
