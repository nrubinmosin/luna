# Loader smoke test for the Debian 13 environment guest. These are runtime
# packages only, so the build image's development packages cannot mask a
# missing shared library.
FROM debian:trixie-slim@sha256:8aa5a7bf5a1955bddbe7d74fcdd0b91ab30e74362a8b73af672b0481b35b44a0
RUN apt-get update && apt-get install -y --no-install-recommends libgtk-3-0t64 \
    && rm -rf /var/lib/apt/lists/*
