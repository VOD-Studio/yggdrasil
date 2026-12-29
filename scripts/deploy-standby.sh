#!/usr/bin/env bash
# Actions 中转两条独立的 SSH 连接；只有最后一次调用能更新待命标签。
set -euo pipefail
runners=(base python node go rust bun)

image_id() {
    local id
    id=$(podman image inspect "$1" --format '{{.Id}}') || return 1
    id=${id#sha256:}
    [[ $id =~ ^[0-9a-f]{64}$ ]] || return 1
    echo "$id"
}

primary_snapshot() {
    local ref=$1 running app previous manifest runner
    [[ $(cat ROLE) == primary ]]
    app=$(image_id "$ref")
    running=$(podman inspect yggdrasil-app --format '{{.Image}}')
    [[ ${running#sha256:} == "$app" ]] || { echo '主站运行镜像与发布摘要不符' >&2; exit 1; }
    previous=$(readlink previous-public/current)
    manifest=$(sha256sum previous-public/current/release-manifest.json)
    echo "$app $previous ${manifest%% *}"
    for runner in "${runners[@]}"; do
        image_id "localhost/yggdrasil-runner-$runner:latest"
    done
}

prepare_standby() {
    local ref=$1 ticket=$2 app=$3 id
    shift 3
    [[ $(cat ROLE) == standby ]]
    printf '%s\n' "$ticket" > .release-deploy-ticket
    if ! podman image exists "$app"; then
        if timeout --kill-after=5s 90s podman pull "$ref" </dev/null >&2; then
            [[ $(image_id "$ref") == "$app" ]] || { echo '直拉镜像配置 ID 不符' >&2; exit 1; }
        else
            echo 'GHCR 拉取失败，改用主站 OCI 镜像' >&2
        fi
    fi
    for id in "$app" "$@"; do
        if ! podman image exists "$id"; then echo "$id"; fi
    done
}

activate_standby() {
    local app=$2 previous=$3 manifest=$4 id i target
    # Bash 执行 EXIT 时可能已退出函数作用域，回滚记录须保留至远端进程结束。
    declare -g ticket=$1
    shift 4
    declare -ga ids=("$@") prior=() changed=()
    [[ $(cat ROLE) == standby && $(cat .release-deploy-ticket) == "$ticket" ]]
    for id in "$app" "$previous" "${ids[@]}"; do
        [[ $(image_id "$id") == "$id" ]] || { echo "镜像配置 ID 不符：$id" >&2; exit 1; }
    done
    # 以上一版主站镜像为准，即使热备错过了一次发布也能补齐资源。
    retain_previous_public podman "$previous" "$app" "$ticket"
    trap rollback_standby EXIT
    echo "$manifest  previous-public/current/release-manifest.json" | sha256sum -c -
    for i in "${!runners[@]}"; do
        target="localhost/yggdrasil-runner-${runners[i]}:latest"
        prior[i]=$(image_id "$target" 2>/dev/null || true)
        if [[ ${prior[i]} != "${ids[i]}" ]]; then
            [[ $(cat ROLE) == standby ]]
            podman tag "${ids[i]}" "$target"
            changed+=("$i")
        fi
    done
    [[ $(cat ROLE) == standby ]]
    podman tag "$app" localhost/yggdrasil:latest
    trap - EXIT
    echo "热备已就绪：$app"
}

# EXIT 在远端释放部署锁之前执行。
rollback_standby() {
    local i target
    restore_previous_public "$ticket"
    for i in "${changed[@]}"; do
        target="localhost/yggdrasil-runner-${runners[i]}:latest"
        if [[ -n ${prior[i]} ]]; then
            podman tag "${prior[i]}" "$target"
        else
            podman untag "${ids[i]}" "$target"
        fi
    done
}

# 远端脚本由下方 remote 连同共享部署函数一起发送。
if [[ ${1:-} == remote ]]; then
    cd "$2"
    lock_release_deploy
    shift 2
    "$@"
    exit 0
fi

remote() {
    local node=$1 dir=$2
    shift 2
    [[ $dir =~ ^/[a-zA-Z0-9_./-]+$ ]]
    local -n connection=$node
    cat scripts/deploy-node-helpers.sh "$0" | "${connection[@]}" bash -s -- remote "$dir" "$@"
}

sync_standby() {
    local ref=$1 ticket=$2 snapshot missing id
    local -a fields
    snapshot=$(remote primary "$primary_dir" primary_snapshot "$ref")
    read -ra fields <<< "${snapshot//$'\n'/ }"
    [[ ${#fields[@]} == $((${#runners[@]} + 3)) ]]
    for id in "${fields[@]}"; do [[ $id =~ ^[0-9a-f]{64}$ ]]; done
    missing=$(remote standby "$standby_dir" prepare_standby "$ref" "$ticket" "${fields[@]:0:2}" "${fields[@]:3}")
    for id in $missing; do
        [[ $id =~ ^[0-9a-f]{64}$ ]]
        echo "通过 SSH 同步 $id"
        # 按 ID 导出无标签归档，禁止导入过程中提前覆盖 latest。两端均须正常退出。
        "${primary[@]}" podman save -q --format oci-archive "$id" </dev/null | "${standby[@]}" podman load -q
    done
    [[ $(remote primary "$primary_dir" primary_snapshot "$ref") == "$snapshot" ]] || {
        echo '传输期间主站状态发生变化，取消热备更新' >&2; exit 1;
    }
    remote standby "$standby_dir" activate_standby "$ticket" "${fields[@]}"
}

if [[ ${BASH_SOURCE[0]} == "$0" ]]; then
    [[ $APP_DIGEST =~ ^sha256:[0-9a-f]{64}$ && $OWNER =~ ^[a-zA-Z0-9-]+$ ]]
    primary_dir=${XUN_DEPLOY_DIR:-/root/docker/yggdrasil}
    standby_dir=${RUA_DEPLOY_DIR:-/root/docker/yggdrasil}
    opts=(-o BatchMode=yes -o StrictHostKeyChecking=yes -o IdentitiesOnly=yes)
    primary=(ssh "${opts[@]}" -p "${XUN_PORT:-29888}" -i ~/.ssh/id_ed25519_xun "${XUN_USER:?}@${XUN_HOST:?}")
    standby=(ssh "${opts[@]}" -p "${RUA_PORT:-29888}" -i ~/.ssh/id_ed25519_rua "${RUA_USER:?}@${RUA_HOST:?}")
    sync_standby "ghcr.io/${OWNER,,}/yggdrasil@$APP_DIGEST" "$GITHUB_RUN_ID-$GITHUB_RUN_ATTEMPT"
fi
