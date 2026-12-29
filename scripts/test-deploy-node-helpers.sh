#!/usr/bin/env bash
set -euo pipefail
repo=$(cd "$(dirname "$0")/.." && pwd)
source "$(dirname "$0")/deploy-node-helpers.sh"

fixture=$(mktemp -d)
trap 'rm -rf -- "$fixture"' EXIT
cd "$fixture"

printf -v old '%064x' 1
printf -v next '%064x' 2
printf -v latest '%064x' 3
printf -v unrelated '%064x' 4

image_fixture() {
    case "$1" in
        create) printf '%s\n' "$2" ;;
        cp)
            mkdir -p "$3/pkg" "$3/doc" "$3/yggdrasil-core"
            printf '%s\n' "${2%%:*}" > "$3/yggdrasil-core/yggdrasil-public.js"
            touch "$3/pkg/test.wasm"
            touch "$3/doc/index.html"
            ;;
        rm) ;;
        *) return 1 ;;
    esac
}

retain_previous_public image_fixture "sha256:$old" "$next" test-1
[[ "$(readlink previous-public/current)" == "$old" ]]
[[ "$(cat previous-public/current/yggdrasil-core/yggdrasil-public.js)" == "$old" ]]
[[ ! -d previous-public/current/doc && ! -d previous-public/current/pkg ]]
retain_previous_public image_fixture "$next" "sha256:$next" test-retry
[[ "$(readlink previous-public/current)" == "$old" ]]
restore_previous_public test-retry
[[ "$(readlink previous-public/current)" == "$old" ]]

mkdir "previous-public/$unrelated"
retain_previous_public image_fixture "$next" "$latest" test-2
[[ "$(readlink previous-public/current)" == "$next" ]]
[[ -f "previous-public/$old/yggdrasil-core/yggdrasil-public.js" && ! -e "previous-public/$unrelated" ]]
restore_previous_public test-2
[[ "$(readlink previous-public/current)" == "$old" ]]
restore_previous_public test-2
[[ "$(readlink previous-public/current)" == "$old" ]]

retain_previous_public image_fixture "$next" "$latest" test-3
restore_previous_public test-1
[[ "$(readlink previous-public/current)" == "$next" ]]

printf '%s\n' '#!/usr/bin/env bash' 'exec sleep 30' > slow-engine
chmod +x slow-engine
started=$SECONDS
if pull_release_image ./slow-engine fixture-image "$((started + 1))" 2>pull.log; then
    echo '超过时限的拉取应失败' >&2
    exit 1
fi
grep -q '退出码 124' pull.log
[[ $((SECONDS - started)) -lt 10 ]]
echo 'PASS 旧资源切换、回滚、重试和卡住的镜像拉取'

(
    pull_release_image() { "$1" pull "$2"; }
    runner_fixture() {
        local prefix=$1
        shift
        case "$1" in
            pull) [[ "$2" != registry.test/yggdrasil:runner-python ]] ;;
            tag)
                [[ "$2" == registry.test/yggdrasil:runner-* &&
                   "$2" != *:runner-node &&
                   "$3" == "${prefix}yggdrasil-runner-${2##*:runner-}:latest" ]]
                ;;
            image)
                [[ "$2" == inspect && "$3" == "${prefix}yggdrasil-runner-"*:latest &&
                   "$3" != "${missing_tag:-}" ]]
                ;;
            *) return 1 ;;
        esac
    }
    fake_docker() { runner_fixture "" "$@"; }
    fake_podman() { runner_fixture "localhost/" "$@"; }

    check_release_runners() {
        local engine=$1 prefix=$2 image missing_tag
        pull_release_runners "$engine" registry.test "$prefix" 0 >runner.log
        for image in base go rust bun; do
            grep -Fxq "  updated ${prefix}yggdrasil-runner-$image:latest" runner.log
        done
        grep -Fq 'pull failed yggdrasil:runner-python' runner.log
        grep -Fq "tag failed ${prefix}yggdrasil-runner-node:latest" runner.log
        missing_tag="${prefix}yggdrasil-runner-python:latest"
        if pull_release_runners "$engine" registry.test "$prefix" 0 >runner.log; then
            echo "缺少 $missing_tag 时应阻止应用重启" >&2
            return 1
        fi
        grep -Fq "runner 镜像不可用：$missing_tag" runner.log
    }
    check_release_runners fake_docker ""
    check_release_runners fake_podman "localhost/"
    echo 'PASS Docker 和 Podman 的运行器标签、已有镜像复用与缺失拦截'
)

# 在两个独立目录执行实际下发的远端脚本，传输通道只传 ID，覆盖管道两端退出状态。
mkdir bin
cat > bin/ssh <<'SH'
#!/usr/bin/env bash
set -eu
while [[ $1 == -* ]]; do shift 2; done
export node=${1#*@}
shift
cd "$root/$node"
exec "$@"
SH
cat > bin/podman <<'SH'
#!/usr/bin/env bash
set -eu
case $1 in
    inspect) cat running ;;
    image)
        case $2 in
            exists) test -f "images/$3" ;;
            inspect)
                case $3 in
                    ghcr.io/*)
                        [[ $3 == "ghcr.io/test/yggdrasil@$APP_DIGEST" ]]
                        cat release ;;
                    localhost/*) cat "${3#*/}" ;;
                    *) cat "images/$3" ;;
                esac ;;
        esac ;;
    pull)
        echo pull >> "$root/events"
        case $scenario in
            direct) echo "$next" > release; echo "$next" > "images/$next" ;;
            wrong-pull) echo "$old" > release ;;
            *) exit 124 ;;
        esac ;;
    save)
        id=${!#}
        echo "$id" >> "$root/events"
        cat "images/$id"
        if [[ $scenario == interrupted ]]; then exit 1; fi ;;
    load)
        read -r id
        case $scenario in
            role) echo primary > ROLE ;;
            source-role) echo standby > "$root/xun/ROLE" ;;
            superseded) echo newer > .release-deploy-ticket ;;
            bad-import) echo "$old" > "images/$id"; exit 0 ;;
            failed-load) exit 1 ;;
        esac
        echo "$id" > "images/$id" ;;
    create) echo "$2" ;;
    cp) echo "${2%%:*}" > "$3/release-manifest.json" ;;
    rm) exit 0 ;;
    tag)
        if [[ $scenario == failed-tag && $3 == localhost/yggdrasil:latest ]]; then exit 1; fi
        echo "$2" > "${3#*/}" ;;
    *) exit 2 ;;
esac
SH
chmod +x bin/*
export PATH="$fixture/bin:$PATH" root="$fixture" old next scenario
export XUN_USER=test XUN_HOST=xun XUN_DEPLOY_DIR="$fixture/xun"
export RUA_USER=test RUA_HOST=lxq RUA_DEPLOY_DIR="$fixture/lxq"
export APP_DIGEST="sha256:$latest" OWNER=Test GITHUB_RUN_ID=10 GITHUB_RUN_ATTEMPT=2
cd "$repo"
for scenario in direct timeout cached wrong-pull wrong-source interrupted failed-load bad-import role source-role superseded manifest failed-tag; do
    : > "$root/events"
    for node in xun lxq; do
        dir="$root/$node"
        rm -rf -- "$dir"
        mkdir -p "$dir/images" "$dir/previous-public/$unrelated"
        echo "$old" > "$dir/images/$old"
        echo "$old" > "$dir/yggdrasil:latest"
        for runner in base python node go rust bun; do
            echo "$old" > "$dir/yggdrasil-runner-$runner:latest"
        done
    done
    echo primary > "$root/xun/ROLE"
    echo standby > "$root/lxq/ROLE"
    echo "$next" > "$root/xun/release"
    echo "$next" > "$root/xun/running"
    echo "$next" > "$root/xun/images/$next"
    mkdir "$root/xun/previous-public/$old"
    echo "$old" > "$root/xun/previous-public/$old/release-manifest.json"
    ln -s "$old" "$root/xun/previous-public/current"
    ln -s "$unrelated" "$root/lxq/previous-public/current"
    case $scenario in
        wrong-source) echo "$old" > "$root/xun/running" ;;
        manifest) echo mismatch > "$root/xun/previous-public/$old/release-manifest.json" ;;
        cached) echo "$next" > "$root/lxq/images/$next" ;;
        timeout|failed-tag)
            echo "$latest" > "$root/xun/images/$latest"
            echo "$latest" > "$root/xun/yggdrasil-runner-go:latest" ;;
    esac
    status=0
    bash scripts/deploy-standby.sh > "$root/$scenario.log" 2>&1 || status=$?
    trap 'cat "$root/$scenario.log" >&2' ERR
    case $scenario in
        direct|timeout|cached)
            ((status == 0))
            [[ $(cat "$root/lxq/yggdrasil:latest") == "$next" ]]
            [[ $(readlink "$root/lxq/previous-public/current") == "$old" ]]
            case $scenario in
                direct) [[ $(cat "$root/events") == pull ]] ;;
                cached) [[ ! -s "$root/events" ]] ;;
                timeout)
                    [[ $(cat "$root/events") == "$(printf 'pull\n%s\n%s' "$next" "$latest")" ]]
                    [[ $(cat "$root/lxq/yggdrasil-runner-go:latest") == "$latest" ]] ;;
            esac ;;
        *)
            ((status != 0))
            [[ $(cat "$root/lxq/yggdrasil:latest") == "$old" ]]
            [[ $(cat "$root/lxq/yggdrasil-runner-go:latest") == "$old" ]]
            [[ $(readlink "$root/lxq/previous-public/current") == "$unrelated" ]] ;;
    esac
    trap - ERR
    echo "PASS 热备交付：$scenario"
done
