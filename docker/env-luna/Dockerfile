FROM rust:1.100.0-slim-trixie@sha256:e9d95b74296f7126a83ae3d041aeaba1ff4c478f13abc5cc034fcf7c131c3d4a AS tls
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
    git curl ca-certificates ripgrep procps tini docker-cli docker-compose libgtk-3-0t64 \
    && rm -rf /var/lib/apt/lists/* \
    && groupadd -g 1000 agent && useradd -u 1000 -g 1000 -M -s /bin/bash agent \
    && mkdir /luna-seed

COPY --chmod=0755 entrypoint.sh init-volume.sh install-core.sh /usr/local/bin/
LABEL io.github.nrubinmosin.luna.installer-contract="1"
USER agent
ENTRYPOINT ["/usr/bin/tini", "--", "/usr/local/bin/entrypoint.sh"]
