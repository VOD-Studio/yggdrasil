#!/usr/bin/env bash
set -euo pipefail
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
