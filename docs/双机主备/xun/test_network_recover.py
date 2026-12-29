"""验证两类 Netavark 规则及生产自愈边界，不调用宿主机网络命令。"""

import importlib.machinery
import importlib.util
import json
from pathlib import Path
import tempfile
import unittest
from unittest.mock import patch


loader = importlib.machinery.SourceFileLoader("network", str(Path(__file__).with_name("ygg-network-recover")))
network = importlib.util.module_from_spec(importlib.util.spec_from_loader(loader.name, loader))
loader.exec_module(network)


def rule(host, dest, protocol="tcp"):
    return {"rule": {"chain": "nv_123_nm24_dnat", "expr": [
        {"match": {"op": "==", "left": {"payload": {"protocol": "ip", "field": "daddr"}}, "right": "127.0.0.1"}},
        {"match": {"op": "==", "left": {"payload": {"protocol": protocol, "field": "dport"}}, "right": host}},
        {"mangle": {"value": 4096}},
        {"dnat": {"family": "ip", "addr": "10.0.0.2", "port": dest}},
    ]}}


class NetworkTests(unittest.TestCase):
    def test_native_nft_only_accepts_matching_tcp_mappings(self):
        tables = {"nftables": [{"table": {"family": "inet", "name": "netavark"}}]}
        rules = {"nftables": [rule(8080, 80), rule(443, 443, "udp"), rule(80, 8080), rule(5432, 5432)]}
        with (patch.object(network.shutil, "which", return_value="nft"),
              patch.object(network, "output", side_effect=[json.dumps(tables), json.dumps(rules)])):
            self.assertEqual(network.read_forwards(), {("10.0.0.2", 5432)})

    def test_legacy_iptables_and_mixed_backends(self):
        iptables = "-A NETAVARK-DN-app -p tcp -m tcp --dport 443 -j DNAT --to-destination 10.0.0.2:443"
        for nft in (True, False):
            replies = ['{"nftables":[]}', iptables] if nft else [iptables]
            with (patch.object(network.shutil, "which", side_effect=lambda name: nft or name == "iptables-save"),
                  patch.object(network, "output", side_effect=replies)):
                self.assertEqual(network.read_forwards(), {("10.0.0.2", 443)})

    def test_port_loss_needs_healthy_container_and_broken_host(self):
        for host_ok, inside_ok, expected in ((True, True, False), (False, False, False), (False, True, True)):
            with (patch.object(network, "inspect", return_value=(42, ["10.0.0.2"])),
                  patch.object(network, "output", return_value="0.0.0.0:443"),
                  patch.object(network, "probe_nginx", side_effect=[host_ok, inside_ok])):
                missing, _ = network.check_target("nginx-proxy", {("10.0.0.2", 80), ("10.0.0.3", 443)})
                self.assertEqual(missing, expected)

    def test_recovery_requires_four_consecutive_confirmations_and_primary(self):
        def probe(container, rules):
            return container == "yggdrasil-postgres", "5432 缺失"

        with (tempfile.TemporaryDirectory() as directory, patch.object(network, "is_primary") as primary,
              patch.object(network, "check_target", side_effect=probe),
              patch.object(network, "read_forwards", return_value=set()) as read,
              patch.object(network, "recover", return_value=True) as reload):
            path = Path(directory) / "state.json"
            primary.return_value = True
            for _ in range(3):
                network.assess(True, path)
            read.side_effect = PermissionError("读取失败")
            self.assertFalse(network.assess(True, path))
            read.side_effect = None
            for _ in range(3):
                network.assess(True, path)
            primary.return_value = False
            network.assess(True, path)
            primary.return_value = True
            for _ in range(3):
                network.assess(True, path)
            reload.assert_not_called()
            network.assess(True, path)
            reload.assert_called_once_with("yggdrasil-postgres")


if __name__ == "__main__":
    unittest.main()
