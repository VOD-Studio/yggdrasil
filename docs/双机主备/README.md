# 双机主备部署（xun / lxq）

生产环境的部署与运维手册。上海二区的 xun 对外服务，上海五区的 lxq 做热备，两台都是 EdgeOne 源站。南京三区的 rua 运行监控和加密备份容器。本目录保留线上部署文件，服务器上的同名文件从这里复制，改动先改这里再同步。源站上的 `/root/docker/yggdrasil/RUNBOOK.md` 是本文的副本。

现有 PostgreSQL 16 部署按 [PostgreSQL 18 升级手册](PostgreSQL%2018%20升级.md) 切换主备。新部署使用 PostgreSQL 18。

## 为什么是主备而不是双活

应用按单写库设计，同时跑两份 app 会出问题：

- 启动时执行迁移，只读的热备库上 `CREATE TABLE IF NOT EXISTS schema_migrations` 会失败，进程直接退出（`src/startup.rs`）。
- 跨实例缓存同步依赖 `LISTEN`，热备库不支持，第二台只能跨机连主库，未命中缓存的请求慢一个数量级。
- 后台任务没有选主：每日备份、清理孤儿素材等会在两台同时运行。
- 上传文件、备份在本地磁盘；代码运行的 SSE 流、备份进度、限流器都在进程内存里，请求落到另一台会 404 或计数翻倍。

所以平时只有 xun 跑 app，lxq 只跑热备库。人工切换见下面的手册。自动接管使用 [双机控制器](ha/README.md)。

## 拓扑

```mermaid
flowchart LR
  U[用户] --> EO[EdgeOne]
  EO -->|权重 100，回源 HTTPS + 鉴权头| X[xun nginx-proxy → app]
  EO -.->|权重 0| R[lxq nginx-proxy，app 不运行]
  X --> XP[(xun PostgreSQL 主库)]
  XP -->|流复制，SSH 隧道，复制槽 lxq_standby| RP[(lxq 热备库)]
  X -->|每分钟单向 rsync：uploads 镜像，backups 只增| R
  L[rua 监控和备份] -->|公网就绪探针| EO
  L -->|限权 SSH 状态查询| X
  L -->|限权 SSH 状态查询与备份拉取| R
```

| | 平时 | EdgeOne |
|---|---|---|
| xun | `ROLE=primary`：postgres 主库 + app | 源站组中 xun 源站权重 100 |
| lxq | `ROLE=standby`：pg-standby 热备，app 不运行（compose 的 `failover` profile） | lxq 源站权重 0 |
| rua | Compose 运行 `monitor` 和 `backup`，归档独立保存 | — |

- **角色文件** `/root/docker/yggdrasil/ROLE`：CI 的 deploy-xun / deploy-rua 先读它。deploy-rua 和 `RUA_*` 保留原有名称，发布目标是 lxq。primary 重建 app、健康检查、失败回滚；standby 只预拉 app 与 runner 镜像。deploy-rua 排在 deploy-xun 之后，standby 只在 xun 部署成功后预拉，保证故障切换时启动的版本与 xun 一致。
- **主站部署**：CI 按已验收的镜像摘要拉取应用，单次拉取最多 150 秒，应用和运行器共用 12 分钟拉取预算。lxq 接管为 primary 后独立部署，不依赖 xun；部署或就绪检查失败时尝试回滚。
- **热备同步**：lxq 优先复用本地镜像，缺少应用镜像时按发布摘要从 GHCR 拉取一次，最多 90 秒。失败后由 Actions 通过现有两条 SSH 连接中转 xun 的无标签 OCI 镜像，无需在服务器间配置密钥。仅传输本地缺少的运行器及上一版应用镜像。热备步骤总时限 16 分钟，要求两端使用 rootful Podman，生产环境提供两端的 SSH 密钥和已核验的主机公钥。
- **验收**：切换待命标签前核对主站运行镜像与发布摘要、两端镜像配置 ID、上一版 `release-manifest.json` 摘要及节点角色。失败时检查 Actions 的热备步骤，修复后重跑失败作业，不回滚已就绪的 xun。不要用 `.release-deploy-ticket` 判定版本一致，它在拉取前就写入。
- **原生发布资源**。将本目录的两份 Compose 同步到对应节点。CI 与本地部署把上一发行版的静态资源提取到 `previous-public/`，去除旧 WASM 目录。Compose 只读挂载该目录，应用仅从格式 2 的发布清单回退 JS、CSS 和 CodeMirror 分包。回滚时恢复资源指针，热备接管时随应用挂载。从 1.x 升级后，原标签页需要刷新。
- **复制**：lxq 的 `pg-tunnel.service` 用 SSH 本地转发把 xun 的 `127.0.0.1:5432` 映射到 lxq 的 podman 网关 `10.89.0.1:15432`，热备库经它流复制。xun 设 `max_slot_wal_keep_size = 2GB`，lxq 长时间断线时复制槽会被作废而不是写满 xun 的磁盘。
- **文件**：xun 的 `ygg-standby-sync.timer` 每分钟推送一次。uploads 镜像同步（`--delete`，排除 `.cache/` 与 rsync 临时文件），backups 只增不删；lxq 的 `ygg-backup-prune.timer` 每天删除 30 天前的备份，所以 lxq 保留的备份历史比 xun（只留最近 2 份）更长。
- **SSH**：两台之间没有 shell 互信。lxq 的 key 在 xun 的 `authorized_keys` 中限定为 `restrict,port-forwarding,permitopen="127.0.0.1:5432",command="/bin/false"`，只能建隧道。xun 的 `/etc/yggdrasil/lxq-sync.ssh.conf` 中的 `lxq-standby-sync` 别名指向当前 lxq 实例，且固定主机密钥。两把同步 key（`id_ygg_sync_uploads`、`id_ygg_sync_backups`）在 lxq 上用 `rrsync -wo` 限定为对应目录只写。
- **独立备份**：rua 每小时拉取最新的成对 SQL 与上传归档，检查完整标记和归档结构，使用仅有的恢复证书加密并保留历史。主备节点没有 rua 上归档的写权限。南京的独立归档用于两台上海源站同时不可用时恢复。
- **EdgeOne**：源站组按权重分流，没有健康检查，xun 宕机不会自动切到 lxq。回源协议 HTTPS:443，不校验源站证书。
- **HTML 边缘缓存**：后台「页面缓存 → 边缘缓存时长」大于 0 时，白名单匿名页（`/`、`/archives`、`/friends`、`/about`、`/changelog`、`/about/writing`、`/post/*`、`/page/*`、`/tags/*`）返回 `public, max-age=0, s-maxage=<秒>`，由 EdgeOne 节点缓存。app 在内容写入和每次启动（发版）后调用 `CreatePurgeTask` 清这些目录与页面，凭据在两台 `.env` 的 `EDGEONE_ZONE_ID`、`TENCENTCLOUD_SECRET_ID`、`TENCENTCLOUD_SECRET_KEY`（CAM 子账号，只授权该站点 `teo:CreatePurgeTask`）。故障切换到 lxq 时它的 `.env` 也要有这三项，否则写入后边缘要等 `s-maxage` 到期。规则引擎的「静态文本-非br请求不缓存」（`rule-3wtak3mhfdrt`）已扩展到这些路径及 `.html`（表达式不支持括号，按多个 OR 分支写：6 个固定页面用 `in`，`/post/`、`/page/`、`/tags/` 用 `matches '^/(post|page|tags)/[^/]+$'`），非 br 请求照常回源但不入缓存，节点只缓存源站的 br；否则节点可能缓存 EdgeOne 自己压的更大的 br。「网站加速-rua.plus」（`rule-3whyyzwmk694`）同时启用了 75% TTL 后台预刷新（`CachePrefresh`），热点页面与资源在过期前异步回源更新。改前备份在工作站 `~/.local/share/ygg-ha/edgeone-backup-20261210-0955/`（`revert-rule-br.json`、`revert-rule-main.json` 可直接 `tccli teo ModifyL7AccRule --cli-input-json file://…` 回滚）。新增白名单路由时这条规则也要同步。
- **源站证书**：两台 nginx-proxy 证书目录里 `rua.plus.crt/.key/.chain.pem` 是 10 年期自签证书（普通文件，不是指向 Let's Encrypt 目录的链接）。compose 不设 `LETSENCRYPT_*`，acme-companion 不管 `rua.plus`。
- **回源鉴权**：两台的 80/443 还承载其它不走 EdgeOne 的站点，不能按 IP 封端口。EdgeOne「修改 HTTP 回源请求头」给 `rua.plus` 加 `X-Ygg-Origin-Auth: <密钥>`，nginx `vhost.d/rua.plus` 中的 `ygg-origin-auth` 块校验，缺失或错误返回 403，`/readyz`、`/healthz` 放行。密钥存在两台的 `/root/.ygg-origin-auth`（权限 600，每行一个，任一匹配即放行）。
- **响应头**：同一条规则「修改 HTTP 节点响应头」删除 `x-ssr-cache`。EdgeOne 会连同响应头缓存首次回源的结果，边缘命中时这个头永远停在 `MISS`，没有参考价值；看边缘用 `eo-cache-status` 和 `age`，看源站要直连源站。

## 文件清单

| 本目录 | 安装位置 | 主机 |
|---|---|---|
| `xun/docker-compose.yml` | `/root/docker/yggdrasil/docker-compose.yml` | xun |
| `xun/ygg-standby-sync` | `/usr/local/sbin/ygg-standby-sync` | xun |
| `xun/ygg-standby-sync.{service,timer}` | `/etc/systemd/system/` | xun |
| `xun/ygg-network-recover` | `/usr/local/sbin/ygg-network-recover` | xun |
| `xun/ygg-network-recover.{service,timer}` | `/etc/systemd/system/` | xun |
| `lxq/docker-compose.yml` | `/root/docker/yggdrasil/docker-compose.yml` | lxq |
| `lxq/{pg-tunnel.service,yggdrasil.service}` | `/etc/systemd/system/` | lxq |
| `lxq/ygg-failover`、`lxq/ygg-rebuild-standby` | `/usr/local/sbin/` | lxq |
| `lxq/ygg-backup-prune.{service,timer}` | `/etc/systemd/system/` | lxq |
| `lxq/rua.plus_location` | `/root/docker/nginx-proxy/vhost.d/rua.plus_location` | lxq |
| `ygg-origin-auth` | `/usr/local/sbin/ygg-origin-auth` | 两台 |
| `rua/ygg-observer-node` | `/usr/local/sbin/ygg-observer-node` | xun、lxq |
| `rua/{Dockerfile,docker-compose.yml,ygg-observer,ygg-monitor}` | `/root/docker/ygg-observer/` | rua |
| `rua/ygg-monitor` | `/usr/local/sbin/ygg-monitor`，仅供工作站限权读取 | rua |
| `workstation/ygg-alert`、`workstation/ygg-verify` 和同名 `.service`、`.timer` | `~/.local/bin/` 和 `~/.config/systemd/user/` | 工作站 |
| `rua/ygg-observer.service` | `/etc/systemd/system/` | rua |

本目录不包含的配置：

- 两台 `/root/docker/yggdrasil/.env`：`POSTGRES_USER/PASSWORD/DB`、`VIRTUAL_HOST`、`VIRTUAL_PORT`、`MCP_TOKEN_ENC_KEY`、`KITE_PLAYER_*`。lxq 处于 primary 时额外有 `COMPOSE_PROFILES=failover`。
- lxq `/etc/yggdrasil/xun-pg.ssh.conf` 的 `Host xun-pg`（xun 的 SSH 地址、端口与专用隧道密钥），供 `pg-tunnel.service` 使用。
- xun 主库 `pg_hba.conf` 的 `host replication replicator all scram-sha-256` 与 `replicator` 角色；lxq 热备库数据目录中的 `standby.signal` 与 `primary_conninfo`（由 `pg_basebackup -R` 写入）。
- `/usr/local/bin/rrsync`：从 `/usr/share/doc/rsync/support/rrsync` 安装。

## 日常检查

```sh
# xun：复制是否在流
podman exec yggdrasil-postgres sh -c 'psql -U "$POSTGRES_USER" -d postgres -c "select application_name,state,replay_lag from pg_stat_replication" -c "select slot_name,active,wal_status from pg_replication_slots"'
# lxq：热备状态
podman exec yggdrasil-pgstandby sh -c 'psql -U "$POSTGRES_USER" -d postgres -c "select pg_is_in_recovery(), now()-pg_last_xact_replay_timestamp() as lag" -c "select status from pg_stat_wal_receiver"'
# xun：同步日志
journalctl -u ygg-standby-sync.service -n 20
```

没有写入时 `lag` 会一直增长，属正常；`status` 必须是 `streaming`。xun 上 `wal_status = lost` 表示复制槽已作废，按「只重建热备」处理。

### rua 监控与备份

`/etc/yggdrasil/observer/ssh.conf` 固定两台源站的 SSH 端点和主机公钥。`monitor.key` 在 xun、lxq 上限权为 `ygg-observer-node status`，仅接受空命令和 `metrics`；`backup.key` 只在 lxq 上限权为 `ygg-observer-node backup`，两种授权都使用 `restrict,command="…"`。`backup-recipient.pem` 是公开恢复证书，恢复私钥单独存放。先配置 [lxq 只读探测](ha/README.md#仅探测不接管)，在两个源站安装 `jq` 和 `ygg-observer-node`，然后更新 rua 的镜像。监控容器只读挂载备份目录，单独写入告警目录。

```sh
cd /root/docker/ygg-observer
install -d -m 700 /var/lib/ygg-observer/monitor
podman compose up -d --no-build
systemctl enable --now ygg-observer.service
podman compose ps
podman compose logs --tail=30 monitor backup
```

镜像可在工作站或能访问基础镜像仓库的机器构建，再送入 rua。部署目录里的 Compose 文件和脚本取自同一版本。

```sh
podman build --platform linux/amd64 -t localhost/ygg-observer:latest 'docs/双机主备/rua'
podman save --format docker-archive localhost/ygg-observer:latest | gzip -1 | ssh rua 'podman load'
```

监控每分钟核对公网 `/readyz`、源站各访问路径、两端数据库角色、流复制、WAL 差距（1 MiB）、文件同步（3 分钟）、应用镜像、上版资源清单、三机磁盘（85%）和加密归档（29 小时）。失败记录在容器日志和健康状态里。发版期间允许主备镜像与上版资源差异持续 15 分钟，其他异常需持续一分钟才通知。告警文件 `/var/lib/ygg-observer/monitor/status.json` 按类别保留最近一次发生和解除时间。加密归档和校验文件在 `/var/lib/ygg-observer/backups/`。

工作站用专用 SSH 密钥，私钥留在本机；在 rua 的 `authorized_keys` 为对应公钥指定 `restrict,command="/usr/local/sbin/ygg-monitor export"`。只接受 `status` 和 `archive`，后者仅导出最新的加密归档和校验文件。工作站将别名 `rua-observer` 写在 `~/.local/share/ygg-ha/observer/ssh.conf`，配置 `IdentityFile`、`IdentitiesOnly yes`、`BatchMode yes`、`StrictHostKeyChecking yes` 及核实过的 `UserKnownHostsFile`。该目录权限设为 `0700`。安装脚本和用户服务后运行：

```sh
systemctl --user daemon-reload
~/.local/bin/ygg-alert --test
systemctl --user enable --now ygg-alert.timer
```

工作站在线时每分钟拉取，连续三次读取失败或 rua 采样超过四分钟未更新也会通知。已通知的事件不重复弹出，离线期间发生又恢复的同类事件只补报最近一次。桌面通知无法在电脑离线时实时送达。

### 工作站恢复演练

工作站的 `rua-backup@yggdrasil.service` 每天从 lxq 拉取独立数据库导出和上传文件，按日、周、月保留 7、4、6 份。`ygg-verify` 另从 rua 拉取最新密文，校验 SHA-256、解密并检查 SQL 与素材归档配对。两份备份分别在无网络、无宿主目录挂载、临时数据目录的 PostgreSQL 18.7 容器中恢复。检查文章、笔记、评论和迁移表，逐条比对素材相对路径及落盘大小。`content_hash` 记录转码前的字节，不能当作落盘原图摘要。演练不连接生产数据库。

在 `~/.local/share/ygg-ha/observer/` 配置 `backup-drive` 指向备份盘挂载点，`backup-recipient.pem` 和 `backup-recovery.key` 指向本机恢复证书和受保护的私钥。需要本地已有 Docker 镜像 `postgres:18.7-alpine`、Python 3.11 以上及 OpenSSL。解密临时文件只放在 `/dev/shm`。先手动验证，再启用每周日 09:20 的持久定时器：

```sh
systemctl --user daemon-reload
systemctl --user start ygg-verify.service
journalctl --user -u ygg-verify.service -n 10
systemctl --user enable --now ygg-verify.timer
```

每次通过验证的异地密文与校验文件独立保存在备份盘 `RUABackup/yggdrasil/verified/`，不覆盖同名归档，不随日快照轮换。这是版本留存，不是不可变存储。桌面会提醒本地快照过期、演练失败或超过 8 天没有演练。需要重试时重新启动 `ygg-verify.service`。逻辑备份只能恢复到备份时刻，不提供 WAL 时间点恢复。

手动恢复时，把选中的 `.cms` 与 `.sha256` 取到持有恢复私钥的机器，先校验再解密到受保护的目录。把 SQL 和上传文件恢复到独立数据库和临时上传目录，核对数据后再决定是否切换。

```sh
sha256sum -c "$backup.cms.sha256"
openssl cms -decrypt -binary -inform DER -in "$backup.cms" \
  -recip backup-recipient.pem -inkey backup-recovery.key -out restore.tar
tar -tf restore.tar
```

### Podman 转发自愈

启用后，xun 的 `ygg-network-recover.timer` 每 15 秒检查一次。原生 nftables 主机读取 `inet netavark` 表，旧主机使用 `iptables-save`。先通过只读检查确认 80/443 和 5432 转发规则存在，再启用。规则读取失败会中断计数。仅在本机角色为 `primary`、预期的转发规则缺失、宿主机端口探测失败、容器内服务正常时计数。连续四次符合条件后，只重载对应容器的 Podman 网络并复测宿主机端口。失败时至少间隔 120 秒才重试。本机探测 PostgreSQL 只验证它能响应协议请求。热备是否恢复仍以流复制状态为准。

```sh
# xun：部署后启用检查
ygg-network-recover --check
systemctl daemon-reload
systemctl enable --now ygg-network-recover.timer
# 只读检查和运行日志
journalctl -u ygg-network-recover.service -n 20
# 暂停自愈
systemctl disable --now ygg-network-recover.timer
```

## 故障切换（xun → lxq）

已接入自动控制器的节点走 [停机确认与接续流程](ha/README.md#启用自动接管)。下列步骤用于人工管理的节点。

1. 判断：xun 整机或主库不可恢复，不是 app 短暂重启。
2. 确认旧主停写。xun 还能登录时，先停应用和数据库并改角色：`docker stop yggdrasil-app yggdrasil-postgres && echo standby > /root/docker/yggdrasil/ROLE`。SSH 不可达时，从云控制台确认实例已关机，恢复后先处理旧库和容器自启动策略。
3. lxq 上执行 `ygg-failover`。脚本依次停 `pg-tunnel`、`pg_promote`、清理 rsync 临时文件、在 `.env` 写入 `COMPOSE_PROFILES=failover`、`ROLE=primary`、启动 app 并等待 `/readyz`。
4. EdgeOne 源站组：lxq 源站权重改 100，xun 源站改 0。
5. 记录切换时间。复制是异步的，切换前最后几秒的写入可能丢失。

## 回切（lxq → xun），在计划维护窗口内进行

xun 的旧库已与 lxq 分叉，不能直接启动。数据只有几十 MB，用导出/导入重建 xun 主库，再从 xun 重建 lxq 热备。

1. **xun 保持停机**：确认 `yggdrasil-app`、`yggdrasil-postgres` 都已停止，`ROLE=standby`。
2. **lxq 停写**：`podman stop yggdrasil-app`，维护开始。
3. **导出**（两台之间没有 shell 互信，从工作站中转）：
   ```sh
   ssh lxq 'podman exec yggdrasil-pgstandby sh -c "pg_dumpall -U \$POSTGRES_USER --globals-only"' > globals.sql
   ssh lxq 'podman exec yggdrasil-pgstandby sh -c "pg_dump -U \$POSTGRES_USER -Fc \$POSTGRES_DB"' > ygg.dump
   ssh lxq 'tar -C /var/lib/containers/storage/volumes/yggdrasil_uploads_data/_data -cf - --exclude=.cache .' > uploads.tar
   ```
4. **xun 重建主库**：
   ```sh
   V=$(podman volume inspect --format '{{.Mountpoint}}' yggdrasil_postgres18_data)/18/docker
   mv $V $V.split-$(date +%Y%m%d) && install -d -m 700 -o 70 -g 70 $V
   cd /root/docker/yggdrasil && docker compose --env-file .env up -d postgres   # 重新 initdb
   ```
   从工作站导入：
   ```sh
   ssh xun 'podman exec -i yggdrasil-postgres sh -c "psql -U \$POSTGRES_USER -d postgres"' < globals.sql   # 已存在角色的报错可忽略
   ssh xun 'podman exec -i yggdrasil-postgres sh -c "pg_restore -U \$POSTGRES_USER -d \$POSTGRES_DB --clean --if-exists --no-owner --role=\$POSTGRES_USER"' < ygg.dump
   ssh xun 'tar -C /var/lib/containers/storage/volumes/yggdrasil_uploads_data/_data -xf - --numeric-owner' < uploads.tar
   ```
   在 xun 上恢复复制配置（新 initdb 的 `pg_hba.conf` 不含复制条目）：
   ```sh
   podman exec -it yggdrasil-postgres sh
   echo 'host replication replicator all scram-sha-256' >> "$PGDATA/pg_hba.conf"
   psql -U "$POSTGRES_USER" -d postgres -c "alter system set max_slot_wal_keep_size = '2GB'" -c 'select pg_reload_conf()'
   ```
5. **xun 启动 app**：`echo primary > ROLE && docker compose --env-file .env up -d --no-deps app`，`/readyz` 返回 200 后在 EdgeOne 把权重改回 xun 100、lxq 0。
6. **lxq 重建热备**：`ygg-rebuild-standby --yes`（删除 app 容器、`ROLE=standby`、去掉 `COMPOSE_PROFILES`、`pg_basebackup` 建槽并开始流复制）。
7. 确认 xun 的 `ygg-standby-sync.timer` 恢复推送；旧数据目录（xun `*.split-*`、lxq `*.old-*`）核对后删除。

## 只重建热备

热备损坏或复制槽已作废时，在 lxq 执行 `ygg-rebuild-standby --yes`，不影响 xun 对外服务。复制账号密码取自旧数据目录的 `primary_conninfo`，旧目录不可用时用环境变量 `REPL_PASSWORD` 提供。

## 轮换回源密钥

只在密钥泄露时需要。两台在过渡期同时接受新旧密钥，全程不中断：

1. 生成新密钥：`openssl rand -hex 24`。
2. 两台都把新密钥**追加**到 `/root/.ygg-origin-auth`（保留旧行），执行 `ygg-origin-auth enforce`。
3. EdgeOne「修改 HTTP 回源请求头」把 `X-Ygg-Origin-Auth` 的值改成新密钥，等配置下发（几分钟）。
4. 两台删掉旧行，再执行一次 `ygg-origin-auth enforce`。

临时停用校验：`ygg-origin-auth off`；只观测不拦截：`ygg-origin-auth observe`，经 EdgeOne 访问时响应头 `X-Ygg-Origin-Auth` 显示 `ok` 或 `missing`。

验证直连会被拦截时，要从另一台服务器 `curl --resolve rua.plus:443:<源站 IP>` 测：本地网络若有透明代理，直连源站 IP 可能被转回 EdgeOne，看到的是 EdgeOne 的证书和响应。
