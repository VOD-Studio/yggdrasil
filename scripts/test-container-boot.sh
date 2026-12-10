#!/usr/bin/env bash
# 用独立网络和临时 PostgreSQL 校验发布镜像的完整启动。
set -euo pipefail

if [[ $# != 1 ]]; then
    printf '用法：scripts/test-container-boot.sh <已构建镜像>\n' >&2
    exit 2
fi
image="$1"
suffix="$(date +%s)-$$"
network="ygg-image-smoke-$suffix"
database="ygg-image-db-$suffix"
server="ygg-image-app-$suffix"
password="image-smoke-$suffix"

cleanup() {
    local result=$?
    if (( result != 0 )); then
        docker inspect --format '{{.State.Status}} ({{.State.ExitCode}}) {{.State.Error}}' \
            "$server" 2>/dev/null || true
        docker logs "$server" 2>/dev/null || true
    fi
    docker rm -fv "$server" "$database" >/dev/null 2>&1 || true
    docker network rm "$network" >/dev/null 2>&1 || true
}
trap cleanup EXIT

docker network create "$network" >/dev/null
docker run -d --name "$database" --network "$network" \
    -e "POSTGRES_PASSWORD=$password" -e POSTGRES_DB=ygg_image_test \
    postgres:18.7-alpine >/dev/null
for attempt in {1..30}; do
    if docker exec "$database" pg_isready -h 127.0.0.1 -U postgres -d ygg_image_test >/dev/null; then
        break
    fi
    sleep 1
done
docker exec "$database" pg_isready -h 127.0.0.1 -U postgres -d ygg_image_test

docker run -d --name "$server" --network "$network" -p 127.0.0.1::8080 \
    -e "DATABASE_URL=postgres://postgres:$password@$database:5432/ygg_image_test" \
    -e APP_BASE_URL=http://127.0.0.1 -e COOKIE_SECURE=false -e PORT=8080 \
    "$image" >/dev/null
base="http://$(docker port "$server" 8080/tcp)"
for attempt in {1..45}; do
    if curl --silent --fail --max-time 2 "$base/readyz" >/dev/null; then
        break
    fi
    if [[ "$(docker inspect --format '{{.State.Running}}' "$server")" != true ]]; then
        exit 1
    fi
    sleep 1
done

curl --fail --silent --show-error "$base/healthz" >/dev/null
curl --fail --silent --show-error "$base/readyz" >/dev/null
homepage="$(curl --fail --silent --show-error "$base/")"
[[ "$homepage" == *"yggdrasil-public.js?v="* ]]
[[ "$homepage" != *"<link"*"application/wasm"* ]]
style_headers="$(curl --fail --silent --show-error --head -H 'Accept-Encoding: br' "$base/style.css")"
[[ "${style_headers,,}" == *'content-encoding: br'* ]]
curl --fail --silent --show-error "$base/about/components" >/dev/null

docker stop --time 10 "$server" >/dev/null
[[ "$(docker inspect --format '{{.State.ExitCode}}' "$server")" == 0 ]]
printf '发布镜像已运行迁移、就绪、静态资源和正常退出检查。\n'
