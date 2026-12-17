#!/bin/sh
set -eu

# These are the upstream Linux x86-64 artifacts. See docs/releasing.md for
# their checksum sources. Verify each file before extracting or running it.
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
cd "$work"

fetch() {
    curl --fail --silent --show-error --location --retry 3 --proto '=https' --proto-redir '=https' \
        --output "$2" "$1"
    case "${#3}" in
        64) printf '%s  %s\n' "$3" "$2" | sha256sum --strict -c ;;
        128) printf '%s  %s\n' "$3" "$2" | sha512sum --strict -c ;;
        *) exit 1 ;;
    esac
}

node=v26.15.0
fetch "https://nodejs.org/dist/$node/node-$node-linux-x64.tar.xz" node.tar.xz \
    8cca2e7a67e8e7d21ba7929638b18c5ad1c77a3229c1105b687dd1522b7c3fc6
mkdir -p /opt/node
tar -xJf node.tar.xz --no-same-owner --strip-components=1 -C /opt/node

pnpm=12.29.0
fetch "https://github.com/pnpm/pnpm/releases/download/v$pnpm/pnpm-linux-x64.tar.gz" pnpm.tar.gz \
    a53b536f534d100d1b1d7e7409495910bd52b2014a73156ae1dd463db8b61eaf
mkdir -p /opt/pnpm
tar -xzf pnpm.tar.gz --no-same-owner -C /opt/pnpm
fetch "https://raw.githubusercontent.com/pnpm/pnpm/v$pnpm/LICENSE" pnpm-LICENSE \
    4b8e2a57502758b2d034ece9cabf19dd098c5609003ed8dbdafd085274f25bd9
install -D -m 644 pnpm-LICENSE /usr/local/share/doc/pnpm/LICENSE

# Keep the CPython minor stable across updates in this image line.
python=3.15.3
python_build=20261215
fetch "https://github.com/astral-sh/python-build-standalone/releases/download/$python_build/cpython-$python%2B$python_build-x86_64-unknown-linux-gnu-install_only_stripped.tar.gz" python.tar.gz \
    8b24d2ebd7326059c68fabc9101526523421fc54b3a56e89e77b113111677da5
mkdir -p /opt/python
tar -xzf python.tar.gz --no-same-owner --strip-components=1 -C /opt/python

go=1.27.5
fetch "https://go.dev/dl/go$go.linux-amd64.tar.gz" go.tar.gz \
    174b28eaedab04ef98bf14ee72d24122d14f66fcde618c76028b61d9f88fff91
tar -xzf go.tar.gz --no-same-owner -C /opt
# These trees are fixtures for checking Go's own compiler and API releases.
rm -rf /opt/go/test /opt/go/api

rust=1.100.1
rust_date=2026-11-27
rust_component() {
    archive="$1-$rust-x86_64-unknown-linux-gnu"
    fetch "https://static.rust-lang.org/dist/$rust_date/$archive.tar.xz" "$archive.tar.xz" "$2"
    tar -xJf "$archive.tar.xz" --no-same-owner
    "./$archive/install.sh" --prefix=/opt/rust --disable-ldconfig
    rm -rf "$archive" "$archive.tar.xz"
}
rust_component rustc e8e8f0a79da23a7526aea34f2da59e96ea8f51e4ef5e5a3831f71f41e63a495e
rust_component rust-std 27c6ff8ce7d6a968dc98c74e0c214a92a1e7b61d7c2b027189040bc649a4bdc1
rust_component cargo f0a81f7ea2e3238e85fadb3b9f5bc03111ed368697a04dd350567f6ed836d638
rust_component rustfmt 26c96dbf9253c9be9c340233d91ca9e385095335fd8a97a2698373e188620461
rust_component clippy b52b5e99cefde12a46f861c39f335a4fc441e5c56bddf1f4884536ebf29a6fd7

gh=2.107.0
fetch "https://github.com/cli/cli/releases/download/v$gh/gh_${gh}_linux_amd64.tar.gz" gh.tar.gz \
    3ff57ee1d323cf8ccb836f8fa4e59b9490aec0ebf596478e90f2ddd796bbb270
tar -xzf gh.tar.gz --no-same-owner
install -m 755 "gh_${gh}_linux_amd64/bin/gh" /usr/local/bin/
install -D -m 644 "gh_${gh}_linux_amd64/LICENSE" /usr/local/share/doc/gh/LICENSE

uv=0.13.16
fetch "https://github.com/astral-sh/uv/releases/download/$uv/uv-x86_64-unknown-linux-gnu.tar.gz" uv.tar.gz \
    26978cb79bfc8ce241cbe9d991003bd83a261c4e585d54c8a02901ee4783f806
tar -xzf uv.tar.gz --no-same-owner
mkdir -p /opt/uv/bin
install -m 755 uv-x86_64-unknown-linux-gnu/uv uv-x86_64-unknown-linux-gnu/uvx /opt/uv/bin/
fetch "https://raw.githubusercontent.com/astral-sh/uv/$uv/LICENSE-APACHE" LICENSE-APACHE \
    c71d239df91726fc519c6eb72d318ec65820627232b2f796219e87dcf35d0ab4
fetch "https://raw.githubusercontent.com/astral-sh/uv/$uv/LICENSE-MIT" LICENSE-MIT \
    1cc45f0d9906624c92d834f7890c75f1f6fc6e5216743a8a26cb089dd0ca72b3
mkdir -p /usr/local/share/doc/uv
install -m 644 LICENSE-APACHE LICENSE-MIT /usr/local/share/doc/uv/

mise=v2026.12.10
fetch "https://github.com/jdx/mise/releases/download/$mise/mise-$mise-linux-x64.tar.xz" mise.tar.xz \
    94728d42b194c504cb8e2fe613ad352bc8478404a67ea4bd1a2eefc734153402
tar -xJf mise.tar.xz --no-same-owner
install -m 755 mise/bin/mise /usr/local/bin/
install -D -m 644 mise/LICENSE /usr/local/share/doc/mise/LICENSE

# Some scanners cannot identify tools from an unpacked release binary.
# Preserve their versions in the image alongside the package databases.
mkdir -p /usr/local/share/doc/luna-env
printf '%s\t%s\n' \
    node "${node#v}" pnpm "$pnpm" python "$python" go "$go" rust "$rust" \
    gh "$gh" uv "$uv" mise "${mise#v}" > /usr/local/share/doc/luna-env/tool-versions.tsv
find /opt /usr/local -xdev -type f -perm /6000 -exec chmod a-s {} +
