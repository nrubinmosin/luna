FROM debian:trixie-slim@sha256:8aa5a7bf5a1955bddbe7d74fcdd0b91ab30e74362a8b73af672b0481b35b44a0

RUN sed -i \
    -e 's|http://deb.debian.org/debian-security|http://snapshot.debian.org/archive/debian-security/20261209T000000Z/|' \
    -e 's|http://deb.debian.org/debian|http://snapshot.debian.org/archive/debian/20261209T000000Z/|' \
    /etc/apt/sources.list.d/debian.sources \
    && apt-get -o Acquire::Check-Valid-Until=false update && apt-get install -y --no-install-recommends \
    git curl ca-certificates ripgrep procps tini docker-cli docker-compose libgtk-3-0t64 \
    && rm -rf /var/lib/apt/lists/* \
    && groupadd -g 1000 agent && useradd -u 1000 -g 1000 -M -s /bin/bash agent \
    && mkdir /luna-seed

COPY --chmod=0755 entrypoint.sh init-volume.sh install-core.sh /usr/local/bin/
USER agent
ENTRYPOINT ["/usr/bin/tini", "--", "/usr/local/bin/entrypoint.sh"]
