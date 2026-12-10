# PostgreSQL 16 升级到 18

在维护窗口将 xun 主库迁到 PostgreSQL 18.7，再从新主库重建 lxq 热备。预检时业务库约 27 MB，使用现有 PostgreSQL 16 工具导出，用 18 工具恢复。新卷挂载到 `/var/lib/postgresql`，镜像将数据写入 `/var/lib/postgresql/18/docker`。16 的两个卷保留到验收结束。[PostgreSQL 升级文档](https://www.postgresql.org/docs/18/upgrading.html) · [官方镜像的 PGDATA 说明](https://github.com/docker-library/docs/blob/master/postgres/README.md#pgdata)

| 节点 | PostgreSQL 16 数据卷 | PostgreSQL 18 数据卷 |
| --- | --- | --- |
| xun | `yggdrasil_postgres_data` | `yggdrasil_postgres18_data` |
| lxq | `yggdrasil_pgstandby_data` | `yggdrasil_pgstandby18_data` |

## 窗口前

- 核对 xun 的 `ROLE=primary`、lxq 的 `ROLE=standby`、复制 `streaming`、EdgeOne 权重和两台剩余空间。升级期间暂停发布和自动接管，保留现有源站权重。
- 在两台保存本机 16 的 Compose、运维脚本、当前数据库镜像 ID 和卷名。给现有应用镜像与 PostgreSQL 16 镜像打本地回退标签，重建容器时可准确选回原镜像。提前拉取 `docker.io/library/postgres:18.7-alpine`，在两台预置同一份带 `pg_dump` 和 `psql` 18 的验收后应用镜像，先使用单独标签。生产 app 与数据库同时切换。
- 实际业务库和初始化账号均为 `yggdrasil`。确认账号、额外角色、语言环境、表空间、扩展和自定义参数与演练输入一致。预检看到 `replicator`、`pg_trgm`、UTF-8、`en_US.utf8`，以及 `max_slot_wal_keep_size=2GB`。保留已有完整 SQL 和配对的 uploads 备份。从 lxq 当前 16 热备卷的 `postgresql.auto.conf` 读取 `replicator` 的密码，首次用 `REPL_PASSWORD` 提供给重建脚本。读取或输入密码时关闭 shell 跟踪并限制权限。

## 停写和导出

1. 确认两台没有发版任务或接管任务。停止 xun 的 `yggdrasil-app` 和其他业务写入，确认 lxq 回放追平最终业务 WAL，再停止 lxq 的 `yggdrasil-pgstandby`。
2. 在工作站使用受保护的目录执行下面的导出。`roles.sql` 含密码校验值，随数据库转储一起受控保存。过滤新集群初始化时已创建的 `yggdrasil` 角色声明，保留其属性和密码。
3. 核对两个导出退出状态和校验和。记录源库的 `schema_migrations` 版本，以及文章、评论、笔记和资源等表的数量。保存此时的配对素材备份。停止 xun 的 16 主库，完成数据库停机点。

~~~sh
set -eu
umask 077
work=$(mktemp -d)
cd "$work"
ssh xun 'podman exec yggdrasil-postgres pg_dumpall -U yggdrasil --roles-only' > roles.sql
awk '$0 == "CREATE ROLE yggdrasil;" { removed++; next } { print } END { if (removed != 1) exit 1 }' \
  roles.sql > restore-roles.sql
ssh xun 'podman exec yggdrasil-postgres pg_dump -U yggdrasil -Fc -d yggdrasil' > yggdrasil.dump
sha256sum roles.sql restore-roles.sql yggdrasil.dump > SHA256SUMS
sha256sum -c SHA256SUMS
~~~

## 恢复 xun 主库

1. 确认 `yggdrasil_postgres18_data` 为本次准备的空卷。在 xun 安装升级分支的 Compose 并在 `/root/docker/yggdrasil` 下执行 `podman compose --env-file .env up -d --no-deps postgres`。检查实际挂载和 `SHOW server_version`，等待数据库就绪。保留旧卷。
2. 在工作站原导出目录运行下面的恢复。`pg_restore --create` 按归档恢复数据库本身的所有者、语言环境和设置。恢复失败时保留导出物，排查后在新的空 18 卷重试。
3. 核对源库和新库的记录数、迁移版本、扩展和抽样查询。恢复后的搜索索引已随逻辑导入重新构建。执行 `podman exec yggdrasil-postgres vacuumdb -U yggdrasil --analyze-in-stages -d yggdrasil` 补建统计信息。

~~~sh
sha256sum -c SHA256SUMS
ssh xun 'podman exec -i yggdrasil-postgres psql -X -v ON_ERROR_STOP=1 -1 -U yggdrasil -d postgres -f -' < restore-roles.sql
ssh xun 'podman exec -i yggdrasil-postgres pg_restore --exit-on-error --clean --if-exists --create -U yggdrasil -d postgres' < yggdrasil.dump
~~~

在 xun 恢复复制配置。

~~~sh
podman exec yggdrasil-postgres sh -ec '
entry="host replication replicator all scram-sha-256"
grep -Fxq "$entry" "$PGDATA/pg_hba.conf" || printf "%s\n" "$entry" >> "$PGDATA/pg_hba.conf"
psql -X -v ON_ERROR_STOP=1 -U "$POSTGRES_USER" -d postgres \
  -c "ALTER SYSTEM SET max_slot_wal_keep_size = '\''2GB'\''" -c "SELECT pg_reload_conf()"
'
~~~

## 重建热备并恢复服务

1. 在 lxq 安装升级分支的 Compose 和 `ygg-rebuild-standby`。使用 `REPL_PASSWORD` 启动 `ygg-rebuild-standby --yes`。脚本在新卷上运行 `pg_basebackup`，并创建新主库的 `lxq_standby` 复制槽。两台已安装 HA 启动保护时，同步新的 `ygg-ha-node`。
2. 确认 lxq 的版本是 18.7、`pg_is_in_recovery()` 为真、WAL receiver 为 `streaming`，且 xun 的复制槽 active。此时两边已完成数据库验收，应用仍处于停写状态，可按下节回退。
3. 把验收过的应用镜像在两台标记为 `localhost/yggdrasil:latest`，在 xun 按当前角色的正常启动流程恢复 app。核对 `/readyz`、首页、搜索和管理员登录，生成一份新的成对备份并确认归档链路接收它。观察流复制、缓存与错误日志，验收后恢复发布与原有的主备监控。

## 回退边界

在 18 接受业务写入前，停止两台 18 容器，恢复原 Compose、运维脚本和应用镜像标签。用预留镜像和原卷启动 xun 的 16，再启动 lxq 的 16 热备，检查流复制后恢复 app。回退时核对服务名、挂载目的地和镜像 ID，旧卷与新卷都保留。

18 已经接受新写入时，优先保留 18 上的数据并在该版本修复。若必须退回 16，先停写并保存新的 18 备份，确认兼容性和写入差异后制定补录方案。
