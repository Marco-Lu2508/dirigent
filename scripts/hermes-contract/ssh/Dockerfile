FROM ubuntu:24.04

# HM-H10: the Hermes side of the SSH pair. Pinned Hermes in a venv (linked into PATH for non-interactive ssh),
# the fake LLM, and sshd with key authentication only. Ubuntu matches the glibc of the CI runner, so the host-built
# fake LLM binary runs unchanged. run-ssh.sh copies this file and the other pair files into a scratch build context.
# HERMES_VERSION is the label `hermes --version` must print. HERMES_REF is the upstream git commit that is installed:
# PyPI's hermes-agent is a different release line, so the pin is the commit, not a PyPI version.
ARG HERMES_VERSION=0.23.3
ARG HERMES_REF=caafe5389ae585ef77387a962aee05b1bcf17029

RUN apt-get update \
    && DEBIAN_FRONTEND=noninteractive apt-get install -y --no-install-recommends \
        openssh-server python3 python3-venv ca-certificates git \
    && rm -rf /var/lib/apt/lists/* \
    && python3 -m venv /opt/hermes-venv \
    && /opt/hermes-venv/bin/pip install --no-cache-dir "git+https://github.com/NousResearch/hermes-agent.git@${HERMES_REF}" \
    && ln -s /opt/hermes-venv/bin/hermes /usr/local/bin/hermes \
    && short_ref="$(printf '%s' "${HERMES_REF}" | cut -c1-8)" \
    && actual="$(hermes --version)" \
    && echo "hermes: ${actual}" \
    && case "${actual}" in *"Hermes Agent v${HERMES_VERSION} "*"${short_ref}"*) ;; \
         *) echo "Dockerfile: installed Hermes is not v${HERMES_VERSION} (commit ${short_ref}); got: ${actual}" >&2; exit 1 ;; esac \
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
