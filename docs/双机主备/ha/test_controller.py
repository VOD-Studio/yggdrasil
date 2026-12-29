"""演练故障切换状态机，所有宿主机和云端操作均为模拟。"""

import contextlib
import importlib.machinery
import importlib.util
import io
import json
import os
from pathlib import Path
import subprocess
import tempfile
import unittest
from unittest.mock import Mock, patch


loader = importlib.machinery.SourceFileLoader("ygg_ha_controller", str(Path(__file__).with_name("ygg-ha-controller")))
controller = importlib.util.module_from_spec(importlib.util.spec_from_loader(loader.name, loader))
loader.exec_module(controller)

IMAGE = "a" * 64
SAMPLE = {"time": 100, "image": IMAGE}


class FailoverTests(unittest.TestCase):
    def setUp(self):
        self.hosts = Mock(spec=controller.Hosts)
        self.hosts.config = {"max_wal_gap_bytes": 1024, "max_upload_sync_age_sec": 180}
        self.hosts.xun_status.return_value = None
        self.hosts.http_ready.return_value = False
        self.hosts.standby_ok.return_value = True
        self.hosts.desired_route.return_value = True
        self.hosts.cvm_state.return_value = "STOPPED"
        messages = contextlib.redirect_stdout(io.StringIO())
        messages.__enter__()
        self.addCleanup(messages.__exit__, None, None, None)

    def outage(self, state, automatic):
        for attempt in range(controller.FAILURES_REQUIRED):
            controller.monitor(self.hosts, state, 115 + attempt * 15, automatic)

    def test_probe_reports_independent_paths_without_cloud_or_enrollment(self):
        self.hosts.xun_status.return_value = {"origin_ready": True}
        self.hosts.http_ready.side_effect = [False, True]
        with (patch.object(controller.sys, "argv", ["ygg-ha-controller", "probe"]),
              patch.object(controller, "checked", return_value="hostname 192.0.2.10"),
              patch.object(controller, "Hosts", return_value=self.hosts),
              patch.object(controller, "load_config", side_effect=AssertionError("不应加载接管配置")),
              patch.object(controller, "write_state", side_effect=AssertionError("不应写入角色状态")),
              contextlib.redirect_stdout(io.StringIO()) as result):
            controller.main()
        self.assertEqual(json.loads(result.getvalue()), {"ssh": True, "local": True, "direct": False, "edge": True})
        self.hosts.api.assert_not_called()
        self.hosts.activate_lxq.assert_not_called()
        self.hosts.stop_xun.assert_not_called()

    def test_ssh_command_error_is_not_a_healthy_probe(self):
        with (patch.object(controller, "checked", return_value="hostname 192.0.2.10"),
              patch.object(controller, "Hosts", return_value=self.hosts)):
            for status in (None, {}, {"origin_ready": False}):
                self.hosts.xun_status.return_value = status
                result = controller.probe()
                self.assertEqual(result["ssh"], bool(status))
                self.assertFalse(result["local"])

    def test_observe_does_not_revoke_xun(self):
        state = {"phase": "monitoring", "sample": SAMPLE}
        self.outage(state, automatic=False)
        self.assertEqual(state["phase"], "monitoring")
        self.hosts.stop_xun.assert_not_called()

    def test_self_heal_and_ssh_reachable_do_not_trigger_fencing(self):
        for origin_ready, status in ((True, None), (False, {})):
            with self.subTest(origin_ready=origin_ready, status=status):
                state = {"phase": "monitoring", "sample": SAMPLE}
                self.hosts.http_ready.side_effect = lambda node=None, path="/readyz": node == "xun" and origin_ready
                self.hosts.xun_status.return_value = status
                self.outage(state, automatic=True)
                self.assertEqual(state["phase"], "monitoring")
                self.assertEqual(state["failures"], 0)

    def test_valid_sample_requires_recent_upload_sync_and_wal(self):
        self.hosts.http_ready.return_value = True
        for lag, sync in ((0, 950), (1025, 950), (0, 819)):
            with self.subTest(lag=lag, sync=sync):
                state = {"phase": "monitoring"}
                self.hosts.xun_status.return_value = {"image": IMAGE, "lag": lag, "synced": sync}
                controller.monitor(self.hosts, state, 1000, automatic=True)
                self.assertEqual(state["sample"] is not None, (lag, sync) == (0, 950))

    def test_missing_or_stale_replication_evidence_cannot_fence(self):
        for sample in (None, {"time": 1, "image": IMAGE}):
            with self.subTest(sample=sample):
                state = {"phase": "monitoring", "sample": sample}
                self.outage(state, automatic=True)
                self.assertEqual(state["phase"], "monitoring")

    def test_no_promotion_until_cloud_confirms_stopped(self):
        state = {"phase": "monitoring", "sample": SAMPLE}
        self.outage(state, automatic=True)
        self.assertEqual(state["phase"], "fencing")
        self.assertEqual(controller.OWNERS[state["phase"]], "none")
        self.hosts.cvm_state.return_value = "STOPPING"
        controller.advance(self.hosts, state, 230)
        self.assertEqual(state["phase"], "fencing")
        self.hosts.activate_lxq.assert_not_called()
        self.hosts.cvm_state.return_value = "STOPPED"
        controller.advance(self.hosts, state, 245)
        self.assertEqual(state["phase"], "promoting")
        self.assertEqual(controller.OWNERS[state["phase"]], "lxq")
        self.hosts.activate_lxq.assert_not_called()
        self.hosts.cvm_state.return_value = "RUNNING"
        with self.assertRaises(controller.Error):
            controller.advance(self.hosts, state, 260)
        self.hosts.activate_lxq.assert_not_called()

    def test_stop_intent_written_before_stop_and_retries_throttled(self):
        state = {"phase": "fencing", "fence_started": 100, "image": IMAGE}
        self.hosts.cvm_state.return_value = "RUNNING"
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory)
            with patch.object(controller, "DIRECTORY", path), patch.object(controller, "STATE", path / "state.json"):
                self.hosts.stop_xun.side_effect = lambda: self.assertEqual(controller.read_state()["stop_requested"], 110)
                controller.advance(self.hosts, state, 110)
                controller.advance(self.hosts, state, 125)
            self.hosts.stop_xun.assert_called_once()

    def test_xun_recovers_before_stop(self):
        state = {"phase": "fencing", "fence_started": 100, "image": IMAGE}
        self.hosts.cvm_state.return_value = "RUNNING"
        self.hosts.xun_status.return_value = {}
        controller.advance(self.hosts, state, 110)
        self.assertEqual(state["phase"], "monitoring")
        self.hosts.stop_xun.assert_not_called()

    def test_old_fencing_observation_cannot_promote(self):
        state = {"phase": "fencing", "fence_started": 100, "image": IMAGE}
        with self.assertRaises(controller.Error):
            controller.advance(self.hosts, state, 401)
        self.assertEqual(state["phase"], "fencing")

    def test_retry_recovers_promoting_without_early_edge_write(self):
        state = {"phase": "promoting", "image": IMAGE}
        self.hosts.http_ready.side_effect = [False, True]
        with patch.object(controller, "image_id", return_value=IMAGE):
            controller.advance(self.hosts, state, 110)
            self.assertEqual(state["phase"], "promoting")
            controller.advance(self.hosts, state, 125)
        self.assertEqual(state["phase"], "routing")
        self.hosts.route_to_lxq.assert_not_called()

    def test_route_is_reconciled_and_public_check_required(self):
        state = {"phase": "routing", "image": IMAGE}
        self.hosts.desired_route.side_effect = lambda records, primary: primary == "lxq"
        self.hosts.http_ready.side_effect = lambda node=None, path="/readyz": node == "lxq"
        controller.advance(self.hosts, state, 110)
        self.assertEqual(state["phase"], "routing")
        self.hosts.http_ready.side_effect = None
        self.hosts.http_ready.return_value = True
        controller.advance(self.hosts, state, 125)
        self.assertEqual(state["phase"], "complete")
        self.hosts.route_to_lxq.assert_not_called()

    def test_edge_write_preserves_record_attributes(self):
        hosts = controller.Hosts({"lxq_ip": "192.0.2.20", "edge_zone": "zone-test", "edge_group": "og-test"})
        records = [{"Record": "192.0.2.10", "Weight": 100, "RecordId": "primary", "Private": False},
                   {"Record": "192.0.2.20", "Weight": 0, "RecordId": "backup", "PrivateParameters": []}]
        with patch.object(hosts, "api") as api:
            hosts.route_to_lxq(records)
        updated = api.call_args.kwargs["Records"]
        self.assertEqual(updated, [dict(records[0], Weight=0), dict(records[1], Weight=100)])
        self.assertEqual(records[0]["Weight"], 100)

    def test_cvm_identity_must_match_instance_and_ip(self):
        config = {"cvm_instance": "ins-test", "xun_ip": "192.0.2.10"}
        hosts = controller.Hosts(config)
        with patch.object(hosts, "api", return_value={"InstanceSet": []}):
            with self.assertRaises(controller.Error):
                hosts.cvm_state()
        wrong = {"InstanceId": "ins-test", "PublicIpAddresses": ["192.0.2.20"], "InstanceState": "STOPPED"}
        with patch.object(hosts, "api", return_value={"InstanceSet": [wrong]}):
            with self.assertRaises(controller.Error):
                hosts.cvm_state()
        expected = dict(wrong, PublicIpAddresses=[config["xun_ip"]])
        with patch.object(hosts, "api", return_value={"InstanceSet": [expected]}):
            self.assertEqual(hosts.cvm_state(), "STOPPED")

    def test_origin_probes_check_xun_externally_and_lxq_on_local_published_port(self):
        hosts = controller.Hosts({"domain": "rua.plus", "xun_ip": "192.0.2.10", "lxq_ip": "192.0.2.20",
                                  "xun_ca": "/trust/xun.crt", "lxq_ca": "/trust/lxq.crt"})
        with patch.object(controller, "checked", return_value='{"status":"ready"}') as curl:
            self.assertTrue(hosts.http_ready("xun"))
            self.assertIn("rua.plus:443:192.0.2.10", curl.call_args.args)
            self.assertIn("/trust/xun.crt", curl.call_args.args)
            self.assertTrue(hosts.http_ready("lxq"))
            self.assertIn("rua.plus:443:127.0.0.1", curl.call_args.args)
            self.assertIn("/trust/lxq.crt", curl.call_args.args)

    def test_preflight_checks_all_paths_and_needs_no_node_enrollment(self):
        self.hosts.cvm_state.side_effect = controller.Error("CVM 实例身份不匹配")
        self.hosts.http_ready.return_value = True
        with (patch.object(controller, "load_config", return_value=self.hosts.config),
              patch.object(controller, "Hosts", return_value=self.hosts),
              patch.object(controller.sys, "argv", ["ygg-ha-controller", "preflight"]),
              contextlib.redirect_stderr(io.StringIO()) as errors):
            with self.assertRaisesRegex(controller.Error, "生产观测预检未通过"):
                controller.main()
        self.assertIn("CVM 实例身份不匹配", errors.getvalue())
        self.hosts.route_records.assert_called_once()
        self.hosts.http_ready.assert_called_once_with("xun")
        self.hosts.stop_xun.assert_not_called()
        self.hosts.route_to_lxq.assert_not_called()

    def test_preflight_accepts_authenticated_local_origin_without_enrollment(self):
        self.hosts.cvm_state.return_value = "RUNNING"
        self.hosts.xun_status.return_value = {"origin_ready": True}
        controller.preflight(self.hosts)
        self.hosts.http_ready.assert_called_once_with("xun")

    def test_xun_ssh_status_accepts_local_readiness_and_distinguishes_command_timeout(self):
        hosts = controller.Hosts({"xun_status_ssh": "xun-status", "xun_status_ssh_config": "/ssh/status.conf"})
        reachable = subprocess.CompletedProcess([], 0, "unprotected|ready\n||\n", "")
        with patch.object(controller, "command", return_value=reachable) as ssh:
            self.assertEqual(hosts.xun_status(), {"origin_ready": True})
            self.assertIn("/ssh/status.conf", ssh.call_args.args)
            self.assertIn("-n", ssh.call_args.args)
            ssh.return_value = subprocess.CompletedProcess([], 255, "", "")
            self.assertIsNone(hosts.xun_status())
            ssh.side_effect = controller.Error("ssh 超时")
            self.assertEqual(hosts.xun_status(), {})

    def test_monitor_can_record_a_sample_from_the_authenticated_origin_probe(self):
        self.hosts.xun_status.return_value = {"origin_ready": True, "image": IMAGE, "lag": 0, "synced": 900}
        state = {"phase": "monitoring"}
        controller.monitor(self.hosts, state, 1000, automatic=True)
        self.assertEqual(state["sample"], {"time": 1000, "image": IMAGE})
        self.hosts.http_ready.assert_not_called()

    def test_switch_continues_across_controller_invocations(self):
        config = dict(self.hosts.config, mode="automatic", domain="rua.plus", xun_ip="192.0.2.10",
                      lxq_ip="192.0.2.20", cvm_region="ap-shanghai", cvm_instance="ins-test",
                      edge_zone="zone-test", edge_group="og-test")
        with tempfile.TemporaryDirectory() as directory:
            path = Path(directory)
            path.joinpath(".ha-node").write_text("lxq\n")
            with (patch.object(controller, "DIRECTORY", path), patch.object(controller, "STATE", path / "state.json"),
                  patch.object(controller, "DEPLOY", path), patch.object(controller, "load_config", return_value=config),
                  patch.object(controller, "Hosts", return_value=self.hosts),
                  patch.object(controller.sys, "argv", ["ygg-ha-controller", "run"]),
                  patch.object(controller.time, "time", return_value=115) as now,
                  patch.object(controller, "image_id", return_value=IMAGE)):
                controller.write_state({"phase": "monitoring", "sample": SAMPLE, "topology": controller.topology(config)})
                for attempt in range(controller.FAILURES_REQUIRED):
                    now.return_value = 115 + attempt * 15
                    controller.main()
                self.assertEqual(controller.read_state()["phase"], "fencing")
                self.hosts.cvm_state.return_value = "RUNNING"
                now.return_value = 235
                controller.main()
                self.hosts.stop_xun.assert_called_once()
                self.hosts.activate_lxq.assert_not_called()
                self.hosts.cvm_state.return_value = "STOPPED"
                now.return_value = 250
                controller.main()
                self.assertEqual(controller.read_state()["phase"], "promoting")
                self.hosts.http_ready.return_value = True
                now.return_value = 265
                controller.main()
                self.hosts.activate_lxq.assert_called_once()
                self.assertEqual(controller.read_state()["phase"], "routing")
                self.hosts.desired_route.side_effect = lambda records, primary: primary == "xun"
                now.return_value = 280
                controller.main()
                self.hosts.route_to_lxq.assert_called_once()
                self.hosts.desired_route.side_effect = lambda records, primary: primary == "lxq"
                now.return_value = 295
                controller.main()
                self.assertEqual(controller.read_state()["phase"], "complete")


class BootGuardTests(unittest.TestCase):
    def setUp(self):
        directory = tempfile.TemporaryDirectory()
        self.addCleanup(directory.cleanup)
        self.directory = Path(directory.name)
        script = Path(__file__).with_name("ygg-ha-node").read_text()
        self.node = self.directory / "node"
        self.node.write_text(script.replace("/root/docker/yggdrasil", str(self.directory)))
        self.directory.joinpath(".ha-node").write_text("xun\n")
        self.directory.joinpath("ROLE").write_text("primary\n")
        self.directory.joinpath(".env").write_text("YGG_HA_RESTART_POLICY=on-failure\n")
        self.mock("systemctl", "exit 0")
        self.mock("ssh", 'if [ "$HA_OWNER" = unavailable ]; then exit 255; fi; cat "$HA_OWNER_FILE"')
        self.mock("podman", '''case "$1" in
  inspect) echo on-failure ;;
  exec) exit 0 ;;
  start) echo "$2" >> "$HA_STARTED"; if [ "$HA_REVOKE" = yes ]; then echo lxq > "$HA_OWNER_FILE"; fi ;;
esac''')

    def mock(self, name, text):
        path = self.directory / name
        path.write_text("#!/bin/sh\n" + text + "\n")
        path.chmod(0o700)

    def start(self, owner, revoke=False):
        self.directory.joinpath("owner").write_text(owner + "\n")
        logfile = self.directory / "started"
        logfile.write_text("")
        env = dict(os.environ, PATH=f"{self.directory}:{os.environ['PATH']}", HA_OWNER=owner,
                   HA_OWNER_FILE=str(self.directory / "owner"), HA_STARTED=str(logfile),
                   HA_REVOKE="yes" if revoke else "no", YGG_HA_RESTART_POLICY="on-failure")
        result = subprocess.run(["bash", str(self.node), "start"], env=env, capture_output=True, timeout=5)
        return result.returncode, logfile.read_text().splitlines()

    def test_xun_only_starts_with_live_ownership(self):
        self.assertEqual(self.start("xun"), (0, ["yggdrasil-postgres", "yggdrasil-app"]))
        for owner in ("none", "lxq", "unavailable"):
            with self.subTest(owner=owner):
                status, started = self.start(owner)
                self.assertNotEqual(status, 0)
                self.assertEqual(started, [])

    def test_xun_checks_ownership_again_before_app(self):
        self.assertEqual(self.start("xun", revoke=True), (2, ["yggdrasil-postgres"]))


if __name__ == "__main__":
    unittest.main()
