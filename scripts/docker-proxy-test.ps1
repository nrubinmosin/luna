#Requires -Version 7.4
# A second label scopes cleanup to this invocation.
param([switch]$SkipBuild, [switch]$SkipRyuk)
. "$PSScriptRoot/lib.ps1"
$client = 'ghcr.io/nrubinmosin/env-luna@sha256:faa57e5c3d109c080ae00de81474c619892a2b11a4466cecf3891d8bab48bb9a'
$run = 'w13a-' + [guid]::NewGuid().ToString('N')
$labels = @('--label', 'luna.test=w13a', '--label', "luna.test.run=$run")
$filter = @('--filter', 'label=luna.test=w13a', '--filter', "label=luna.test.run=$run")
$work = "$run-work"
$ipc = "$run-ipc"
$private = "$run-private"
$proxy = "$run-proxy"
$out = Join-Path $RepoRoot 'test-build'
$exe = Join-Path $out "$run-proxy"
$network = "luna-env-$run"
$ryuk = 'testcontainers/ryuk@sha256:dd3f023a6ed7015b3f95a49ccd65a2daf0c56e681422c12952b19a810dfa6298'
$pulled = $false

function Invoke-Engine {
    & docker @args
    if ($LASTEXITCODE) { throw "Docker returned $LASTEXITCODE" }
}

if ((Invoke-Engine info --format '{{.OperatingSystem}} {{.OSType}}') -ne 'Docker Desktop linux') {
    throw 'This test requires Docker Desktop in Linux container mode.'
}
Invoke-Engine image inspect $client --format '{{.Id}}' | Out-Host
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
    if ($SkipBuild) {
        Copy-Item -LiteralPath (Join-Path $out 'proxy') -Destination $exe
    } else {
        Use-BuildLock {
            $cpus = @(Get-BuildCpuArgs)
            Invoke-Engine run --rm @cpus @labels -v "${RepoRoot}:/app:ro" -v "${out}:/out" -v luna-linux-target:/target `
                -v luna-linux-cargo-registry:/usr/local/cargo/registry -e CARGO_TARGET_DIR=/target -w /app/src-tauri `
                -e "OUTPUT=/out/$run-proxy" $toolchain bash -c 'exec 9>/target/.linux-check.lock && flock 9 && cargo clean --locked -p luna-docker-proxy && cargo build --locked -p luna-docker-proxy && cp /target/debug/luna-docker-proxy "$OUTPUT"'
        }
    }
    Invoke-Engine network create @labels --driver bridge $network | Out-Host
    if (-not $SkipRyuk) {
        docker image inspect $ryuk --format '{{.Id}}' 2>$null | Out-Null
        if ($LASTEXITCODE) {
            Invoke-Engine pull $ryuk | Out-Host
            $pulled = $true
        }
    } else { $ryuk = '' }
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
    # Approve only creation of a stopped test container. Run the controller
    # inside the sidecar as the configured peer, never in the guest.
    $request = ConvertTo-BashScript @'
set -eu
ready=0
for i in {1..30}; do
    if curl --max-time 1 -fsS --unix-socket /shared/docker.sock http://docker/_ping 2>/dev/null | grep -q OK; then ready=1; break; fi
    sleep .25
done
test "$ready" = 1
exec timeout 60 docker create --cap-add NET_BIND_SERVICE --pull=never --label luna.test=w13a --label "luna.test.run=$RUN" --name "$RUN-held" --entrypoint /bin/true "$IMAGE"
'@
    $caller = Invoke-Engine run -d @labels --network none --user 1000:1000 @connection -e "RUN=$run" -e "IMAGE=$toolchain" --entrypoint /bin/bash $client -c $request
    $approve = ConvertTo-BashScript @'
import json, socket, sys, time
peer = socket.socket(socket.AF_UNIX)
peer.settimeout(3)
for i in range(60):
    try:
        peer.connect("/control/control.sock")
        break
    except (FileNotFoundError, ConnectionRefusedError):
        time.sleep(.25)
else:
    raise RuntimeError("control socket unavailable")
reader = peer.makefile("rb")
def request(**command):
    peer.sendall(json.dumps({"version": 1, "command": command}).encode() + b"\n")
    return json.loads(reader.readline(16384))
for i in range(80):
    q = request(op="list")["held"]
    if q is not None:
        assert q["environment"] == sys.argv[1] and q["target"] == sys.argv[1] + "-held"
        assert q["image"] == sys.argv[2] and q["entrypoint"] == ["/bin/true"]
        assert q["fields"] == ['CapAdd = ["NET_BIND_SERVICE"]']
        assert request(op="approve", id=q["id"])["accepted"]
        assert not request(op="approve", id=q["id"])["accepted"]
        break
    time.sleep(.25)
else:
    raise RuntimeError("no hold")
'@
    Invoke-Engine exec $proxy timeout 45 python3 -c $approve $run $toolchain
    if ((Invoke-Engine wait $caller) -ne '0') {
        Invoke-Engine logs $caller
        throw 'Approved create failed'
    }
    $engine = Invoke-Engine version --format '{{.Server.Version}} {{.Server.Os}}/{{.Server.Arch}}'
    $case = ConvertTo-BashScript @'
set -euo pipefail
cd /work
timeout 10 docker rm "$RUN-held"
for route in json logs exec; do
    method=GET
    if test "$route" = exec; then method=POST; fi
    status=$(curl --max-time 5 --unix-socket /shared/docker.sock -sS -X "$method" -o /tmp/refusal -w '%{http_code}' "http://docker/v1.45/containers/$RUN-proxy/$route")
    test "$status" = 404
done
docker version | tee /tmp/version
grep -F '1.45 (minimum version 1.45)' /tmp/version
test "$(docker version --format '{{.Server.Version}} {{.Server.Os}}/{{.Server.Arch}}')" = "$ENGINE"
# The engine's other details stay behind the proxy.
if grep -E 'Desktop|containerd|runc' /tmp/version; then exit 1; fi
docker compose version
docker buildx version
export BUILDX_CONFIG=/tmp/buildx
docker buildx inspect default | grep -E '^BuildKit version: +v'
mkdir /tmp/context
echo built >/tmp/context/marker
printf 'FROM scratch\nCOPY marker /marker\n' >/tmp/context/Dockerfile
docker buildx build --output type=local,dest=/tmp/output /tmp/context
grep -Fx built /tmp/output/marker
labels=(--label luna.test=w13a --label luna.test.run="$RUN")
if docker create "${labels[@]}" --pull=never "$RESERVED" /bin/true >/tmp/error 2>&1; then exit 1; fi
grep -F 'reserved image label' /tmp/error
base=(--pull=never --entrypoint /bin/sh "$IMAGE")
docker run --rm "${labels[@]}" "${base[@]}" -c 'echo attached' | grep -Fx attached
docker run -d --name "$RUN-app" "${labels[@]}" "${base[@]}" -c 'echo launched; sleep 180'
docker ps --format '{{.Names}}' | grep -Fx "$RUN-app"
test "$(docker inspect -f '{{.Config.Image}}' "$RUN-app")" = "$IMAGE"
docker ps --format '{{.Image}}' | grep -Fx "$IMAGE"
test "$(docker ps -a -q | wc -l)" = 1
for i in {1..30}; do
    if timeout 2 docker logs "$RUN-app" | grep -q launched; then break; fi
    sleep .2
done
timeout 3 docker logs "$RUN-app" | grep launched
test "$(docker inspect -f '{{.HostConfig.NetworkMode}}' "$RUN-app")" = "luna-env-$RUN"
limit='{"Type":"json-file","Config":{"max-file":"3","max-size":"10m"}}'
test "$(docker inspect -f '{{json .HostConfig.LogConfig}}' "$RUN-app")" = "$limit"
docker exec "$RUN-app" echo executed | grep executed
docker rm -f "$RUN-app"
# Past the limit the oldest lines go and the newest stay.
docker create --name "$RUN-logs" "${labels[@]}" --log-opt max-size=-1 "${base[@]}" -c 'seq -f "line %.0f" 1 1000000' 2>/tmp/warning
grep -F 'WARNING: Luna: the log limit asked for' /tmp/warning
docker start "$RUN-logs"
test "$(docker wait "$RUN-logs")" = 0
docker logs "$RUN-logs" >/tmp/logs
if grep -qFx 'line 1' /tmp/logs; then exit 1; fi
tail -n 1 /tmp/logs | grep -Fx 'line 1000000'
docker rm "$RUN-logs"
docker create --name "$RUN-logs" "${labels[@]}" --log-opt max-size=200k --log-opt max-file=10 "${base[@]}" -c true 2>/tmp/warning
if test -s /tmp/warning; then cat /tmp/warning; exit 1; fi
docker inspect -f '{{json .HostConfig.LogConfig.Config}}' "$RUN-logs" | grep -Fx '{"max-file":"10","max-size":"200k"}'
docker rm "$RUN-logs"
if docker create "${labels[@]}" --log-driver syslog "${base[@]}" >/tmp/error 2>&1; then exit 1; fi
grep -F '(LogConfig)' /tmp/error
cat > compose.yaml <<EOF
services:
  logs:
    image: $IMAGE
    entrypoint: ["/bin/sleep", "180"]
    stop_grace_period: 1s
    logging: {driver: json-file, options: {max-size: "50m", max-file: "5"}}
    labels: &labels
      luna.test: w13a
      luna.test.run: $RUN
  app:
    image: $IMAGE
    entrypoint: ["/bin/sh", "-ec", "echo shared >/mnt/check; sleep 180"]
    labels: *labels
    volumes:
      - /work/missing:/mnt
      - data:/data
volumes:
  data:
    labels: *labels
networks:
  default:
    labels: *labels
EOF
docker compose -p "$RUN" up -d --pull never 2>&1 | tee /tmp/up
grep -F 'Luna: the log limit asked for' /tmp/up
# The settings the proxy put in do not make Compose recreate a container.
before=$(docker compose -p "$RUN" ps -q | sort)
for id in $before; do test "$(docker inspect -f '{{json .HostConfig.LogConfig}}' "$id")" = "$limit"; done
docker compose -p "$RUN" up -d --pull never
test "$(docker compose -p "$RUN" ps -q | sort)" = "$before"
test "$(echo "$before" | wc -l)" = 2
for i in {1..50}; do
    if grep -qx shared /work/missing/check 2>/dev/null; then break; fi
    sleep .2
done
grep -qx shared /work/missing/check
docker compose -p "$RUN" down -v
if test -n "$RYUK"; then
    docker create --name "$RUN-target" --label "w13a.ryuk=$RUN" "${labels[@]}" "${base[@]}" -c true
    docker run -d --name "$RUN-ryuk" --pull=never "${labels[@]}" --group-add 1000 -e RYUK_RECONNECTION_TIMEOUT=2s \
        -v /var/run/docker.sock:/var/run/docker.sock "$RYUK"
    ip=$(docker inspect -f '{{range .NetworkSettings.Networks}}{{.IPAddress}}{{end}}' "$RUN-ryuk")
    if test -z "$ip"; then docker logs "$RUN-ryuk"; exit 1; fi
    for i in {1..15}; do
        if exec 3<>/dev/tcp/"$ip"/8080; then break; fi
        sleep .5
    done
    echo "label=w13a.ryuk=$RUN" >&3
    read -r -t 10 ack <&3
    test "$ack" = ACK
    exec 3>&-
    for i in {1..35}; do
        if ! timeout 3 docker container inspect "$RUN-target" >/dev/null 2>&1; then break; fi
        sleep .5
    done
    timeout 20 docker wait "$RUN-ryuk" | grep -Fx 0
    test "$(curl --max-time 5 --unix-socket /shared/docker.sock -sS -o /dev/null -w '%{http_code}' "http://docker/v1.45/containers/$RUN-target/json")" = 404
    docker logs "$RUN-ryuk" 2>&1 | tee /tmp/ryuk.log
    grep 'containers=1' /tmp/ryuk.log
fi
docker run --rm "${labels[@]}" --tmpfs /plain --tmpfs /data:size=64m,mode=1777 --mount type=tmpfs,target=/mount,tmpfs-size=1m,tmpfs-mode=700 \
    "${base[@]}" -ec 'for at in /plain /data /mount; do grep -q " $at tmpfs " /proc/mounts; done; grep " /data tmpfs " /proc/mounts | grep -q size=65536k'
if docker create "${labels[@]}" --tmpfs /data:suid "${base[@]}" >/tmp/error 2>&1; then exit 1; fi
grep -F 'unsupported tmpfs option' /tmp/error
docker run --rm "${labels[@]}" -v "$RUN-new:/new" --mount "type=volume,source=$RUN-other,target=/other" "${base[@]}" -c 'echo kept >/new/file'
docker run --rm "${labels[@]}" -v "$RUN-new:/new:ro" "${base[@]}" -c 'cat /new/file' | grep -Fx kept
test "$(docker volume ls -q | grep -Fxc -e "$RUN-new" -e "$RUN-other")" = 2
docker volume rm "$RUN-new" "$RUN-other"
if docker create "${labels[@]}" -v "$RUN-private:/private" "${base[@]}" >/tmp/error 2>&1; then exit 1; fi
grep -F 'volume name is taken' /tmp/error
if timeout 2 docker run --volume=/outside:/outside "${labels[@]}" "${base[@]}" -c true; then exit 1; else test "$?" = 125; fi
if timeout 2 docker run --privileged "${labels[@]}" "${base[@]}" -c true; then exit 1; else test "$?" = 124; fi
'@
    Invoke-Engine run --rm @labels --network $network --user 1000:1000 -e "RUN=$run" -e "IMAGE=$toolchain" -e "RYUK=$ryuk" -e "RESERVED=$client" -e "ENGINE=$engine" `
        @connection -v "${work}:/work" --entrypoint /usr/bin/timeout $client 240 /bin/bash -c $case
    $compose = ConvertTo-BashScript (Get-Content -LiteralPath (Join-Path $PSScriptRoot 'env-compose.test.sh') -Raw)
    Invoke-Engine run --rm @labels --network $network --user 1000:1000 @connection --entrypoint /usr/bin/timeout $client 240 `
        /bin/bash -c $compose compose $toolchain $run 'luna.test=w13a' "luna.test.run=$run"
    if ((Invoke-Engine ps -aq @filter --filter "label=w13a.ryuk=$run")) {
        throw 'Ryuk left the target container on the engine.'
    }
} finally {
    $ids = @(Invoke-Engine ps -aq --no-trunc @filter)
    if ($ids.Count) {
        if ((Invoke-Engine ps -aq @filter --filter "name=^/$proxy$")) { docker logs $proxy }
        Invoke-Engine rm -f -v @ids | Out-Host
    }
    foreach ($id in @(Invoke-Engine network ls -q --no-trunc @filter)) { Invoke-Engine network rm $id | Out-Host }
    # A volume the proxy creates for a mount carries only Luna's labels.
    $made = @(Invoke-Engine volume ls -q --filter "name=$run-") | Where-Object { $_ -in "$run-new", "$run-other" }
    foreach ($name in @(Invoke-Engine volume ls -q @filter) + $made) { Invoke-Engine volume rm $name | Out-Host }
    if ($pulled) { Invoke-Engine image rm $ryuk | Out-Host }
    if (Test-Path -LiteralPath $exe) { Remove-Item -LiteralPath $exe }
}
