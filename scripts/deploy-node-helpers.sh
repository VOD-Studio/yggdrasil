#!/usr/bin/env bash
# 由 CI 和本地部署在远端 Bash 中读取，工作目录为节点的部署目录。

lock_release_deploy() {
    exec 9>.release-deploy.lock
    flock -w 20 9
}

pull_release_image() {
    local engine=$1 image=$2 deadline=$3 remaining status attempt
    for attempt in 1 2 3; do
        remaining=$((deadline - SECONDS))
        if ((remaining <= 0)); then
            break
        fi
        if ((remaining > 150)); then
            remaining=150
        fi
        if timeout --kill-after=5s "${remaining}s" "$engine" pull "$image" </dev/null; then
            return 0
        else
            status=$?
        fi
        printf '镜像拉取失败（%s/3，退出码 %s）：%s\n' "$attempt" "$status" "$image" >&2
        if ((attempt < 3 && SECONDS + 5 < deadline)); then
            sleep 5
        fi
    done
    return 1
}

# 拉取或复用节点上的运行器镜像；缺少任何必需标签时阻止应用重启。
pull_release_runners() {
    local engine=$1 registry=$2 tag_prefix=$3 deadline=$4 image source target
    local -a missing=()
    for image in base python node go rust bun; do
        source="$registry/yggdrasil:runner-$image"
        target="${tag_prefix}yggdrasil-runner-$image:latest"
        if pull_release_image "$engine" "$source" "$deadline"; then
            if "$engine" tag "$source" "$target"; then
                echo "  updated $target"
            else
                echo "  WARN: tag failed $target，检查远端已有 tag"
            fi
        else
            echo "  WARN: pull failed yggdrasil:runner-$image，检查远端已有 tag"
        fi

        if ! "$engine" image inspect "$target" >/dev/null 2>&1; then
            missing+=("$target")
            echo "  ERROR: runner image unavailable: $target"
        fi
    done
    if ((${#missing[@]} > 0)); then
        echo "::error::runner 镜像不可用：${missing[*]}；已阻止 app 重启"
        return 1
    fi
}

retain_previous_public() (
    set -euo pipefail
    local engine=$1 previous=${2#sha256:} candidate=${3#sha256:} ticket=$4
    [[ -n "$previous" && "$previous" != "$candidate" ]] || exit 0
    [[ "$previous" =~ ^[0-9a-f]{64}$ && "$ticket" =~ ^[a-zA-Z0-9-]+$ ]]

    local root=previous-public staging container='' active dir
    mkdir -p -m 0755 "$root"
    staging=$(mktemp -d "$root/.stage.XXXXXX")
    trap 'if [[ -n "$container" ]]; then "$engine" rm "$container" >/dev/null || true; fi; rm -rf -- "$staging"' EXIT

    if [[ ! -d "$root/$previous" ]]; then
        container=$("$engine" create "$previous" </dev/null)
        mkdir -m 0755 "$staging/public"
        "$engine" cp "$container:/app/public/." "$staging/public" </dev/null
        # 原生发布资源窗口只需要上一版的 JS、CSS 和编辑器分包。
        rm -rf -- "$staging/public/doc" "$staging/public/pkg"
        chmod 0755 "$staging/public"
        mv -T "$staging/public" "$root/$previous"
    fi

    # 已在运行的 app 引用 active，自动回滚也会重新使用它。
    active=$(readlink "$root/current" || true)
    for dir in "$root"/*; do
        [[ -d "$dir" && ! -L "$dir" && "${dir##*/}" =~ ^[0-9a-f]{64}$ ]] || continue
        if [[ "${dir##*/}" != "$active" && "${dir##*/}" != "$previous" ]]; then
            rm -rf -- "$dir"
        fi
    done
    printf '%s\n%s\n%s\n' "$ticket" "$active" "$previous" > "$staging/prior"
    mv -T "$staging/prior" "$root/.prior"
    ln -s "$previous" "$staging/current"
    mv -Tf "$staging/current" "$root/current"
)

restore_previous_public() (
    set -euo pipefail
    local root=previous-public ticket=$1 staging
    [[ "$ticket" =~ ^[a-zA-Z0-9-]+$ ]]
    local marker="$root/.prior"
    [[ -f "$marker" ]] || exit 0
    local -a prior
    mapfile -t prior < "$marker"
    [[ "${prior[0]}" == "$ticket" ]] || exit 0
    if [[ "$(readlink "$root/current" || true)" == "${prior[2]}" ]]; then
        if [[ -n "${prior[1]}" ]]; then
            staging=$(mktemp -d "$root/.stage.XXXXXX")
            trap 'rm -rf -- "$staging"' EXIT
            ln -s "${prior[1]}" "$staging/current"
            mv -Tf "$staging/current" "$root/current"
        else
            rm -- "$root/current"
        fi
    fi
    rm -- "$marker"
)
