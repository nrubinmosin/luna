#Requires -Version 7.4
# A second label scopes cleanup to this invocation.
. "$PSScriptRoot/lib.ps1"
# The environment image's plugins source, with buildx 0.39.1 and Compose 5.8.1.
$client = 'docker:29.10.2-cli@sha256:cc8dfc3346c62e18fef4a763004e6a4a09edbe23c2796b5a531bc416fea27439'
$run = 'w13a2-' + [guid]::NewGuid().ToString('N')
$labels = @('--label', 'luna.test=w13a2', '--label', "luna.test.run=$run")
$filter = @('--filter', 'label=luna.test=w13a2', '--filter', "label=luna.test.run=$run")
$work = "$run-work"
$ipc = "$run-ipc"
$private = "$run-private"
$proxy = "$run-proxy"
$archives = "$run-archives"
$out = Join-Path $RepoRoot 'test-build'
$exe = Join-Path $out "$run-proxy"
$network = "luna-env-$run"
$pulled = $false
$source = $null

function Invoke-Engine {
    & docker @args
    if ($LASTEXITCODE) { throw "Docker returned $LASTEXITCODE" }
}

if ((Invoke-Engine info --format '{{.OperatingSystem}} {{.OSType}}') -ne 'Docker Desktop linux') {
    throw 'This test requires Docker Desktop in Linux container mode.'
}
New-Item -ItemType Directory -Force $out | Out-Null
$config = @{
    environment = $run
    gid = 1000
    control_uid = 1001
    default_network = $network
    guest_work = '/work'
    work_volume = $work
    socket_volume = $ipc
    private_volumes = @($private)
} | ConvertTo-Json -Compress

$toolchain = Use-BuildLock { Build-Image luna-linuxcheck linux-check.Dockerfile }
try {
    docker image inspect $client --format '{{.Id}}' 2>$null | Out-Null
    if ($LASTEXITCODE) {
        Invoke-Engine pull $client | Out-Host
        $pulled = $true
    }
    Use-BuildLock {
        $cpus = @(Get-BuildCpuArgs)
        Invoke-Engine run --rm @cpus @labels -v "${RepoRoot}:/app:ro" -v "${out}:/out" -v luna-linux-target:/target `
            -v luna-linux-cargo-registry:/usr/local/cargo/registry -e CARGO_TARGET_DIR=/target -w /app/src-tauri `
            -e "OUTPUT=/out/$run-proxy" $toolchain bash -c 'exec 9>/target/.linux-check.lock && flock 9 && cargo clean --locked -p luna-docker-proxy && cargo build --locked -p luna-docker-proxy && cp /target/debug/luna-docker-proxy "$OUTPUT"'
    }
    Invoke-Engine network create @labels --driver bridge $network | Out-Host
    foreach ($volume in @($work, $ipc, $private)) {
        Invoke-Engine volume create @labels $volume | Out-Host
    }
    Invoke-Engine run --rm @labels --network none --user 0:0 -v "${private}:/private" -v "${work}:/work" -v "${ipc}:/shared" `
        -e "CONFIG=$config" --entrypoint /bin/sh $client -ec 'chown 1001:1000 /work /shared /private; chmod 2770 /work; chmod 0755 /shared; chmod 0700 /private; echo "$CONFIG" >/private/config.json'
    Invoke-Engine run -d @labels --name $proxy --network none --read-only --cap-drop ALL --security-opt no-new-privileges `
        --user 1001:1000 --group-add 0 --tmpfs '/control:uid=1001,gid=1000,mode=0700' -v "${private}:/private" `
        -v "${ipc}:/shared" -v "${work}:/work" -v '/var/run/docker.sock:/var/run/docker.sock' `
        -v "${exe}:/proxy:ro" --entrypoint /proxy $toolchain | Out-Host
    $connection = @('-e', 'DOCKER_HOST=unix:///shared/docker.sock', '-v', "${ipc}:/shared:ro")
    $seed = Join-Path $out "$run.tar"
    try {
        # Two zero records form an empty tar archive.
        [IO.File]::WriteAllBytes($seed, [byte[]]::new(1024))
        $foreign = Invoke-Engine import --change "LABEL luna.test=w13a2 luna.test.run=$run" $seed "$run-foreign:latest"
    } finally { Remove-Item -LiteralPath $seed }
    # A disposable registry serves a distinct labeled image for this run.
    # No public repository, credentials or pre-existing tag is involved.
    $registry = ConvertTo-BashScript @'
import hashlib, http.server, json, os
def blob(value, kind):
    data = json.dumps(value).encode()
    return data, {"digest":"sha256:"+hashlib.sha256(data).hexdigest(),
                  "size":len(data),"mediaType":"application/vnd.oci.image."+kind}
config,c = blob({"architecture":os.environ["ARCH"],"os":"linux",
                 "config":{"Labels":{"luna.test":"w13a2","luna.test.run":os.environ["RUN"]}},
                 "rootfs":{"type":"layers","diff_ids":[]}}, "config.v1+json")
manifest,m = blob({"schemaVersion":2,"mediaType":"application/vnd.oci.image.manifest.v1+json",
                   "config":c,"layers":[]},"manifest.v1+json")
class Registry(http.server.BaseHTTPRequestHandler):
    def handle(self):
        if self.request.recv(1,2)==b"\x16":
            self.request.sendall(b"HTTP/1.1 400 Bad Request\r\nConnection: close\r\n\r\n")
        else:
            super().handle()
    def do_GET(self):
        if self.path == "/v2/":
            data,desc = b"{}", {}
        elif "/manifests/" in self.path:
            data,desc = manifest,m
        elif "/blobs/" in self.path:
            data,desc = config,c
        else:
            return self.send_error(404)
        self.send_response(200)
        self.send_header("Content-Length", str(len(data)))
        if desc:
            self.send_header("Content-Type", desc["mediaType"])
            self.send_header("Docker-Content-Digest",desc["digest"])
        self.end_headers()
        if self.command == "GET":
            self.wfile.write(data)
    do_HEAD = do_GET
server = http.server.HTTPServer(("127.0.0.1",0),Registry)
print(server.server_address[1], flush=True)
server.serve_forever()
'@
    $arch = Invoke-Engine version --format '{{.Server.Arch}}'
    # The graph store keeps a digest reference from every registry pull,
    # which the proxy then refuses to remove with the image.
    $store = if ((Invoke-Engine info --format '{{json .DriverStatus}}') -match 'io\.containerd\.snapshotter') { 'containerd' } else { 'graph' }
    $reg = Invoke-Engine run -d @labels --network host -e "RUN=$run" -e "ARCH=$arch" --entrypoint python3 $toolchain -c $registry
    # Wait for one valid port and format the integer ourselves. Do not
    # interpolate raw log lines into a Docker image reference.
    $port = 0
    for ($i = 0; $i -lt 30; $i++) {
        $line = Invoke-Engine logs $reg 2>$null | Select-Object -First 1
        if ([int]::TryParse([string]$line, [ref]$port) -and $port -gt 0 -and $port -le 65535) { break }
        Start-Sleep -Milliseconds 200
    }
    if ($port -lt 1 -or $port -gt 65535) { throw 'Test registry unavailable' }
    $source = "127.0.0.1:$port/${run}-pull:latest"
    $case = ConvertTo-BashScript @'
set -eu
cd /tmp
for i in $(seq 1 30); do
    if docker version >/dev/null 2>&1; then break; fi
    sleep .25
done
docker version
docker buildx version | grep 'v0.39\.'
docker compose version
echo "Pulling $PULL_IMAGE"
docker pull "$PULL_IMAGE"
pulled=$(docker image inspect "$PULL_IMAGE" --format '{{.Id}}')
short=${pulled#sha256:}
pin=$(docker image inspect "$PULL_IMAGE" --format '{{index .RepoDigests 0}}')
repo=${pin%@*}
digest=${pin#*@}
refused() {
    expected=$1
    shift
    if timeout 20 "$@" >/tmp/error 2>&1; then exit 1; fi
    cat /tmp/error
    grep -F "$expected" /tmp/error
}
mkdir pinned && cd pinned
if test "$STORE" = graph; then
# The pulled image stays, so the digest cases have no clean start.
refused 'pinned by digest' docker image rm "$(echo "$short" | cut -c1-12)"
echo 'Graph store: digest pull cases skipped'
else
docker image rm "$(echo "$short" | cut -c1-12)"
# Compose and create pull a pinned image on a miss.
cat > compose.yaml <<EOF
services:
  pinned:
    image: $PULL_IMAGE@$digest
    command: [/none]
EOF
docker compose -p "$RUN-pinned" create
docker compose -p "$RUN-pinned" down
docker create --pull always --name "$RUN-pinned" "$PULL_IMAGE@$digest" /none
docker rm "$RUN-pinned"
# A pull pinned by digest, with and without the tag, writes no tag.
docker pull "$PULL_IMAGE@$digest"
docker pull "$repo@$digest"
if docker image inspect "$PULL_IMAGE" >/dev/null 2>&1; then exit 1; fi
test "$(docker image inspect "$PULL_IMAGE@$digest" --format '{{.Id}}')" = "$pulled"
refused 'resource not found' docker image rm "$PULL_IMAGE@$digest"
refused 'resource not found' docker image tag "$repo@$digest" "$RUN-pinned:latest"
echo pinned >marker
printf 'FROM %s\nCOPY marker /marker\n' "$PULL_IMAGE@$digest" >Dockerfile
docker build -t "$RUN-pinned-kit:latest" .
DOCKER_BUILDKIT=0 docker build -t "$RUN-pinned-classic:latest" .
docker image rm "$RUN-pinned-kit:latest" "$RUN-pinned-classic:latest"
# The environment's own tag cannot take the pin with it. The harness
# removes both from outside the proxy.
docker pull "$PULL_IMAGE"
refused 'pinned by digest' docker image rm "$PULL_IMAGE"
refused 'pinned by digest' docker image rm "$(echo "$short" | cut -c1-12)"
docker image inspect "$repo@$digest" >/dev/null
fi
cd /tmp
mkdir context && cd context
echo hello >marker
cat > Dockerfile <<EOF
FROM scratch
LABEL luna.test=w13a2 luna.test.run=$RUN
COPY marker /marker
EOF
docker build -t "$RUN-app:latest" .
app=$(docker image inspect "$RUN-app:latest" --format '{{.Id}}')
docker image tag "$app" "$RUN-alias:latest"
docker image rm "$RUN-alias:latest"
docker build --output type=local,dest=/tmp/output .
grep -Fx hello /tmp/output/marker
echo compose >marker
cat > compose.yaml <<EOF
services:
  app:
    image: $RUN-compose:latest
    build: .
EOF
docker compose build
compose=$(docker image inspect "$RUN-compose:latest" --format '{{.Id}}')
refused 'image name unavailable' docker build -t "$RUN-foreign:latest" .
refused 'entitlements refused' docker build --network host -t "$RUN-host:latest" .
refused 'BuildKit method refused' docker buildx history ls
docker image rm "$compose"
# For the harness to move and to remove from outside the proxy, and to leave.
docker image tag "$app" "$RUN-kept:latest"
docker image tag "$app" "$RUN-moved:latest"
docker image tag "$app" "$RUN-removed:latest"
docker network create --label luna.test=w13a2 --label luna.test.run="$RUN" "$RUN-removed"
docker volume create --label luna.test=w13a2 --label luna.test.run="$RUN" "$RUN-removed"
'@
    Invoke-Engine run --rm @labels --network none @connection -e "RUN=$run" -e "PULL_IMAGE=$source" -e "STORE=$store" -e DOCKER_BUILDKIT=1 --entrypoint /bin/sh $client -c 'exec timeout 240 /bin/sh -c "$1"' test $case
    # Both uploads reject a foreign destination immediately, without a
    # question. Neither may install an unlabelled image as a side effect.
    $uploads = ConvertTo-BashScript @'
set -eu
cd /tmp
echo "[{\"RepoTags\":[\"$RUN-foreign:latest\"]}]" >manifest.json
tar cf input.tar manifest.json
for op in load import; do
    if test "$op" = load; then set -- load -i input.tar
    else set -- import input.tar "$RUN-foreign:latest"; fi
    if timeout 10 docker image "$@" >reply 2>&1; then exit 1; fi
    grep -F 'foreign image name' reply
done
'@
    Invoke-Engine run --rm @labels --network none @connection -e "RUN=$run" --entrypoint /bin/sh $client -c 'exec timeout 30 /bin/sh -c "$1"' test $uploads
    # Archives as docker save and buildx write them, made on the engine itself,
    # load through the proxy under their names and with their image IDs. The
    # graph store's save adds the repositories file, which the proxy refuses.
    if ($store -eq 'containerd') {
        Invoke-Engine volume create @labels $archives | Out-Host
        $make = ConvertTo-BashScript @'
set -eu
mkdir /tmp/context && cd /tmp/context
echo kit >marker
cat > Dockerfile <<EOF
FROM scratch
LABEL luna.test=w13a2 luna.test.run=$RUN
COPY marker /marker
EOF
docker buildx build --output type=docker,dest=/archives/kit.tar -t "$RUN-kit:latest" .
docker save -o /archives/app.tar "$RUN-app:latest"
docker image inspect "$RUN-app:latest" --format '{{.Id}}' >/archives/app.id
docker image rm "$RUN-app:latest"
gzip -c /archives/app.tar >/archives/app.tar.gz
for file in app kit; do tar tvf "/archives/$file.tar"; done
'@
        Invoke-Engine run --rm @labels --network none -v '/var/run/docker.sock:/var/run/docker.sock' -v "${archives}:/archives" `
            -e "RUN=$run" --entrypoint /bin/sh $client -c 'exec timeout 60 /bin/sh -c "$1"' test $make
        $load = ConvertTo-BashScript @'
set -eu
if docker load -i /archives/app.tar.gz >/tmp/reply 2>&1; then exit 1; fi
grep -F 'invalid image archive' /tmp/reply
for name in app kit; do
    if docker image inspect "$RUN-$name:latest" >/dev/null 2>&1; then exit 1; fi
    docker load -i "/archives/$name.tar" | grep -F "Loaded image: $RUN-$name:latest"
done
test "$(docker image inspect "$RUN-app:latest" --format '{{.Id}}')" = "$(cat /archives/app.id)"
docker image inspect "$RUN-kit:latest" --format '{{index .Config.Labels "luna.test.run"}}' | grep -Fx "$RUN"
'@
        Invoke-Engine run --rm @labels --network none @connection -v "${archives}:/archives:ro" -e "RUN=$run" --entrypoint /bin/sh $client `
            -c 'exec timeout 60 /bin/sh -c "$1"' test $load
    } else { Write-Host 'Graph store: loads of saved archives skipped' }
    # Move a tag from outside the proxy. The event has no caller identity.
    # The tag serves nothing else: a pass over the receipts ends the notices.
    Invoke-Engine image tag "$run-foreign:latest" "$run-moved:latest"
    $notices = ConvertTo-BashScript @'
import json,socket,sys,time
s=socket.socket(socket.AF_UNIX)
s.settimeout(3)
s.connect("/control/control.sock")
reader=s.makefile("rb")
for _ in range(30):
    s.sendall(b'{"version":1,"command":{"op":"notices"}}\n')
    messages=json.loads(reader.readline(16384))["notices"]
    assert all(sys.argv[1] in m for m in messages), messages
    if any(sys.argv[1]+"-moved:latest" in m for m in messages):
        break
    time.sleep(.1)
else:
    raise RuntimeError("missing external tag notice")
'@
    Invoke-Engine exec $proxy python3 -c $notices $run
    if ((Invoke-Engine image inspect "$run-foreign:latest" --format '{{.Id}}') -ne $foreign) {
        throw 'Foreign tag changed'
    }
    # What another client removed loses its receipt, a volume only after ten
    # minutes. A tag it moved is no longer ours either. Tags have their turn a
    # minute after the proxy's start and then every ten, so start it again.
    foreach ($kind in 'image', 'network', 'volume') { Invoke-Engine $kind rm "$run-removed" | Out-Host }
    Invoke-Engine restart -t 2 $proxy | Out-Host
    $receipts = ConvertTo-BashScript @'
import json,sys,time
run=sys.argv[1]
def read(name):
    with open(f"/private/{name}.json") as f:
        return json.load(f)
left=None
for _ in range(150):
    tags=[t for t in read("images")["tags"] if t.endswith((f"/{run}-removed:latest",f"/{run}-moved:latest"))]
    left=tags+read("receipts")["networks"]
    if not left:
        break
    time.sleep(1)
else:
    raise RuntimeError(f"stale receipts: {left}")
assert f"{run}-removed" in read("receipts")["volumes"], "volume receipt gone too early"
assert any(t.endswith(f"/{run}-kept:latest") for t in read("images")["tags"]), "receipt of a present tag gone"
'@
    Invoke-Engine exec $proxy python3 -c $receipts $run
} finally {
    $ids = @(Invoke-Engine ps -aq --no-trunc @filter)
    if ($ids.Count) {
        if ((Invoke-Engine ps -aq @filter --filter "name=^/$proxy$")) { docker logs $proxy }
        Invoke-Engine rm -f -v @ids | Out-Host
    }
    foreach ($id in @(Invoke-Engine network ls -q --no-trunc @filter)) { Invoke-Engine network rm $id | Out-Host }
    foreach ($name in @(Invoke-Engine volume ls -q @filter)) { Invoke-Engine volume rm $name | Out-Host }
    foreach ($tag in @(Invoke-Engine image ls @filter --format '{{.Repository}}:{{.Tag}}')) {
        if ($tag.StartsWith("$run-") -or $tag -eq $source) { Invoke-Engine image rm --no-prune $tag | Out-Host }
    }
    foreach ($id in @(Invoke-Engine image ls @filter --filter dangling=true -q --no-trunc)) {
        Invoke-Engine image rm --no-prune $id | Out-Host
    }
    # A failed run can leave the image of the digest pulls behind.
    if ($source) {
        $pinRepo = $source -replace ':latest$', ''
        foreach ($ref in @(docker image ls --digests --format '{{.Repository}}@{{.Digest}}' $pinRepo)) {
            if ($ref -like "$pinRepo@sha256:*") { docker image rm --no-prune $ref | Out-Host }
        }
    }
    if ($pulled) { Invoke-Engine image rm $client | Out-Host }
    if (Test-Path -LiteralPath $exe) { Remove-Item -LiteralPath $exe }
}
