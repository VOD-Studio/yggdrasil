# xun 故障后由 lxq 自动接管

xun 继续运行本机端口自愈和启动保护。lxq 是唯一可以发起接管的节点，平时持续记录主站与热备状态。腾讯云 CVM 的实例状态用于确认旧主停机。切到 lxq 后，回切按维护窗口处理。

控制器默认以观测模式运行。它使用直连 xun、经 EdgeOne 访问、SSH 三条路径判断故障。若从 lxq 直连 xun 公网 IP 被导向边缘，只有 xun 经认证 SSH 返回的本机 `/readyz` 才用作源站就绪证据。任一路径仍可用时交由现有自愈或人工排查。连续八轮都失败时，从最近一次健康采样检查镜像一致、WAL 差距和上传同步时间，并确认 lxq 仍在只读恢复。近一次采样不能保证故障瞬间没有丢写。

接管时先将持久状态置为隔离，xun 此时拿不到可写启动授权。lxq 通过 CVM 请求停机，读回同一实例为 `STOPPED` 后才调用升主脚本。控制器通过 lxq 宿主机的 `127.0.0.1:443` 检查源站 `/readyz`，保留 TLS 域名校验。就绪后调换两个权重并保留其他源站记录字段。读回权重并经公网验证 `/readyz` 和首页后，切换才标记为完成。若提交停机或切流时进程退出，下一次运行按持久阶段和实际云端状态接续。

## 仅探测，不接管

仍由人工切换时，在 lxq 安装 `ygg-ha-controller`，复制 xun 的公开源站证书到 `/etc/yggdrasil/xun-origin.crt`。按下节的限权 SSH 约定配置 `/etc/yggdrasil/xun-status.ssh.conf`，别名 `ygg-ha-xun-status` 的 `HostName` 填 xun 源站 IPv4，固定主机公钥。在 xun 安装 `ygg-ha-node`，只允许这把密钥执行 `status`。

运行 `ygg-ha-controller probe` 分别返回 SSH 状态命令、本机就绪、直连源站和经 EdgeOne 的结果。它不会读取云凭据、写入主角色状态或触发关机、升主和切流。独立监控按分钟调用。此模式不创建 `.ha-node`，不改容器重启策略，不启用 `ygg-ha-start.service` 和 `ygg-ha-controller.timer`。即使四项全绿，也不表示能自动接管。

## 部署观测模式

1. 在 lxq 安装 `ygg-ha-controller` 到 `/usr/local/sbin/`，安装同名服务和定时器，并将 `tccli` 放进服务的 PATH。由 `ha.example.json` 复制 `/etc/yggdrasil/ha.json`，填实际地址和 ID，保持 `"mode": "observe"`。`xun_ca` 和 `lxq_ca` 放两台当前源站证书的公开副本，同时在 xun 放一份本机的 `/etc/yggdrasil/xun-origin.crt`。分别配置 CVM 与 EdgeOne 的 tccli profile，观测阶段使用 `cvm:DescribeInstances`、`teo:DescribeAccelerationDomains`、`teo:DescribeOriginGroup`。
2. 在两台的 `/usr/local/sbin/` 安装 `ygg-ha-node`，在 `/etc/systemd/system/` 安装 `ygg-ha-start.service`。建立两把用途单一的 SSH 密钥，给两个别名配置 `IdentitiesOnly yes`、对应私钥和已核对的 `known_hosts`。从 lxq 连 xun 的 `ygg-ha-xun-status` 密钥在 xun 的 `authorized_keys` 加上 `restrict,command="/usr/local/sbin/ygg-ha-node status"`。可用 `xun_status_ssh_config` 指定独立的 SSH 配置。从 xun 连 lxq 的 `ygg-ha-lxq-owner` 密钥在 lxq 的 `authorized_keys` 加上 `restrict,command="/usr/local/sbin/ygg-ha-controller owner"`，别名配置可保存在 `/etc/yggdrasil/lxq-owner.ssh.conf`。两个别名都以空远端命令访问。
3. 先运行 `ygg-ha-controller preflight`，通过后再配置启动保护。按主备手册的文件清单同步两个 Compose 文件、xun 的 `ygg-standby-sync` 和 lxq 的 `ygg-failover`。发布工作流和 `scripts/deploy.fish` 要使用带启动授权检查的版本。部署这组配置时暂停发布。
4. 在两台的部署目录 `/root/docker/yggdrasil/` 分别写入 `.ha-node` 为 `xun`、`lxq`，在 `.env` 设置唯一一行 `YGG_HA_RESTART_POLICY=on-failure`。用 `podman update --restart=on-failure` 更新现有容器的重启策略。xun 更新 `yggdrasil-postgres`、`yggdrasil-app`，lxq 更新 `yggdrasil-pgstandby` 和可能已有的 `yggdrasil-app`。执行 `systemctl daemon-reload` 和 `systemctl enable ygg-ha-start.service`，再用 `ygg-ha-node guard` 核对。仅启用这个开机单元即可，部署时运行中的容器继续提供服务。
5. lxq 执行 `ygg-ha-controller initialize`，再执行 `systemctl daemon-reload`、`systemctl enable --now ygg-ha-controller.timer`。用 `ygg-ha-controller status` 确认 `phase` 为 `monitoring` 且 `sample` 持续更新。从 xun 执行 `ygg-ha-node check` 确认授权。在 lxq 确认 `ROLE=standby` 和流复制正常。

状态文件 `/var/lib/ygg-ha/state.json` 由 lxq 持久保存。读取失败时，此前已运行的 xun 服务继续提供服务，之后需要重新启动可写服务时会拒绝授权。按回切流程归档状态后才能重新初始化。

## 启用自动接管

- 授权控制器对实际 xun 实例执行 `cvm:StopInstances`，对当前 EdgeOne 站点执行 `teo:ModifyOriginGroup`。用观测模式核实 CVM 能查到匹配实例和公网 IP，同时核实 EdgeOne 实际使用指定源站组。
- 确认整机停机的影响范围。xun 同机上的其他服务也会停机。`SOFT` 为软关机，`SOFT_FIRST` 在软关机失败时可能强制关机。确定端到端演练通过后，将 lxq 的配置改为 `"mode": "automatic"`。
- 查看进度用 `ygg-ha-controller status` 和 `journalctl -u ygg-ha-controller.service`。暂停写操作时切回 `observe` 并停止定时器，隔离和授权状态由持久文件保留。若隔离超过等待窗口，可核对故障前的复制状态、确认可接受缺口，并在 CVM 显示 xun 已停机后用 `ygg-ha-controller confirm-stopped` 接续。
- 回切前停用控制器定时器并确认切换服务已退出。按主备手册在计划窗口停写、用 lxq 的最新数据库和上传文件重建 xun，再重建 lxq 热备。回切过程中只由操作员显式启动已重建的主库与应用。在 xun 已提供服务、EdgeOne 已指向 xun、lxq 恢复为只读热备后，归档上一轮的 `state.json`、将模式改回 `observe`，然后重新初始化。

## 演练与预检

```sh
python3 -B 'docs/双机主备/ha/test_controller.py'
```

测试模拟公网或源站恢复、旧样本、云端关机未完成、升主重试和切流读回。生产启用前，在隔离环境演练真实 CVM 停机、启动拦截、数据库升主和 EdgeOne 配置下发。观测模式用于在真实主备与证书配置上核实采样和身份。
