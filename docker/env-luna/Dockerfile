FROM rust:1.100.0-slim-trixie@sha256:e9d95b74296f7126a83ae3d041aeaba1ff4c478f13abc5cc034fcf7c131c3d4a AS tls
FROM docker:cli@sha256:7033d6e9290fd5ef08d3844decb87257ec87670a62865d5be57f8fa10bbb3a08 AS plugins
FROM debian:trixie-slim@sha256:8aa5a7bf5a1955bddbe7d74fcdd0b91ab30e74362a8b73af672b0481b35b44a0

# The slim base has no CA bundle until APT installs it. Borrow the pinned
# toolchain image's bundle just for HTTPS bootstrap. APT verifies Debian's
# signatures and package hashes. Exact signed index hashes also prevent replay
# while snapshot timestamps are exempt from APT's Valid-Until check.
RUN --mount=type=bind,from=tls,source=/etc/ssl/certs/ca-certificates.crt,target=/tmp/bootstrap-ca.crt \
    --mount=type=bind,source=inrelease.sha256,target=/tmp/inrelease.sha256 \
    sed -i \
    -e 's|http://deb.debian.org/debian-security|https://snapshot.debian.org/archive/debian-security/20261209T000000Z/|' \
    -e 's|http://deb.debian.org/debian|https://snapshot.debian.org/archive/debian/20261209T000000Z/|' \
    /etc/apt/sources.list.d/debian.sources \
    && apt-get -o Acquire::https::CaInfo=/tmp/bootstrap-ca.crt -o Acquire::Check-Valid-Until=false update --error-on=any \
    && (cd /var/lib/apt/lists && sha256sum --strict -c /tmp/inrelease.sha256) \
    && apt-get -o Acquire::https::CaInfo=/tmp/bootstrap-ca.crt install -y --no-install-recommends \
    git git-lfs curl ca-certificates ripgrep procps tini docker-cli docker-compose libgtk-3-0t64 \
    gcc g++ make libc6-dev unzip xz-utils openssh-client \
    && rm -rf /var/lib/apt/lists/* \
    && groupadd -g 1000 agent && useradd -u 1000 -g 1000 -M -s /bin/bash agent \
    && mkdir /luna-seed \
    && find /usr -xdev -type f -perm /6000 -exec chmod a-s {} +

RUN --mount=type=bind,source=install-tools.sh,target=/tmp/install-tools.sh \
    /bin/sh /tmp/install-tools.sh

# System Git defaults, so a guest needs only `gh auth login`: Git over HTTPS
# to GitHub takes gh's token, and LFS filters work in every clone.
RUN git lfs install --system --skip-repo \
    && git config --system init.defaultBranch master \
    && git config --system credential.https://github.com.helper '!/usr/local/bin/gh auth git-credential' \
    && git config --system credential.https://gist.github.com.helper '!/usr/local/bin/gh auth git-credential'

# Keep /var/run -> /run. The driver mounts a read-only directory there.
COPY --from=plugins /usr/local/libexec/docker/cli-plugins/docker-buildx /usr/local/libexec/docker/cli-plugins/docker-buildx
COPY --from=plugins /usr/local/libexec/docker/cli-plugins/docker-compose /usr/local/libexec/docker/cli-plugins/docker-compose
RUN test "$(readlink -f /var/run)" = /run && docker buildx version && docker compose version

COPY --chmod=0755 entrypoint.sh init-volume.sh install-core.sh /usr/local/bin/
LABEL io.github.nrubinmosin.luna.installer-contract="1" io.github.nrubinmosin.luna.layout="3"

ENV HOME=/home/agent SHELL=/bin/bash
ENV NPM_CONFIG_PREFIX=/home/agent/.local/share/npm \
    PNPM_HOME=/home/agent/.local/share/pnpm
# Keep system commands first and let project and user tools override the bundled languages.
ENV PATH=/usr/local/bin:/usr/bin:/bin:/home/agent/.local/share/mise/shims:/home/agent/.local/bin:/home/agent/.local/share/npm/bin:/home/agent/.local/share/pnpm/bin:/home/agent/.cargo/bin:/home/agent/go/bin:/opt/node/bin:/opt/python/bin:/opt/pnpm:/opt/uv/bin:/opt/go/bin:/opt/rust/bin
# Debian resets PATH before sourcing profile.d. Reuse the image PATH for login shells.
RUN printf 'export PATH=%s\n' "$PATH" > /etc/profile.d/luna-path.sh
USER agent
ENTRYPOINT ["/usr/bin/tini", "--", "/usr/local/bin/entrypoint.sh"]
