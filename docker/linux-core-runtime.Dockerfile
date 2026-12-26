# Loader smoke test for the Debian 13 environment guest. These are runtime
# packages only, so the build image's development packages cannot mask a
# missing shared library.
FROM debian:trixie-slim@sha256:faa19aad47c2bab02ff384beff2e98af8a452d6a089015a639b502e123d48979
RUN apt-get update && apt-get install -y --no-install-recommends libgtk-3-0t64 \
    && rm -rf /var/lib/apt/lists/*
