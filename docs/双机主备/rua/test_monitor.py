"""离线验证主备告警阈值、发版宽限期和离线补报。"""

import importlib.machinery
import importlib.util
from pathlib import Path
import unittest


def load(name):
    path = Path(__file__).parent.parent / name
    loader = importlib.machinery.SourceFileLoader(path.name, str(path))
    module = importlib.util.module_from_spec(importlib.util.spec_from_loader(loader.name, loader))
    loader.exec_module(module)
    return module


monitor = load('rua/ygg-monitor')
alert = load('workstation/ygg-alert')


class MonitoringTests(unittest.TestCase):
    def setUp(self):
        self.now = 200000
        self.xun = dict(role='primary', db='writer', wal='1048576', disk=84, sync=self.now - 180,
                        image='a' * 64, previous='b' * 64)
        self.lxq = dict(role='standby', db='recovery', wal='streaming', disk=84, image='a' * 64, previous='b' * 64,
                        probe=dict(ssh=True, local=True, direct=True, edge=True))

    def failed(self, **kwargs):
        args = dict(public=dict(status='ready', db='ok'), backup=self.now - 29 * 3600, disk=84)
        args.update(kwargs)
        results = monitor.checks(self.now, xun=self.xun, lxq=self.lxq, **args)
        return {name for name, ok in results.items() if not ok}

    def test_limits_are_inclusive_and_errors_independent(self):
        self.assertEqual(self.failed(), set())
        self.xun.update(wal='1048577', sync=self.now - 181, disk=85)
        self.lxq.update(wal='stale', image='c' * 64, previous='d' * 64)
        self.lxq['probe']['direct'] = False
        self.assertEqual(self.failed(backup=self.now - 29 * 3600 - 1, disk=85, public=dict(status='ready', db='error')),
                         {'wal', 'sync', 'disk-xun', 'streaming', 'image', 'assets', 'direct', 'backup', 'disk-rua', 'site'})

    def test_failover_requires_operator_and_missing_slot_is_not_zero(self):
        self.xun.update(wal='missing', sync=self.now + 10)
        self.lxq.update(role='primary', db='writer', wal='missing')
        self.assertEqual(self.failed(backup=None), {'wal', 'sync', 'replica', 'streaming', 'backup'})

    def test_deployment_grace_and_missing_samples(self):
        state = monitor.update({}, 100, {'image': False, 'wal': False})
        state = monitor.update(state, 160, {'image': False, 'wal': True})
        state = monitor.update(state, 999, {'image': False})
        self.assertEqual(state['events'], {})
        state = monitor.update(state, 1000, {'image': False})
        self.assertEqual(state['events']['image'], [100, 0])
        state = monitor.update(state, 1100, {'lxq': False})
        self.assertEqual(state['events']['image'], [100, 0])
        state = monitor.update(state, 1200, {'image': True})
        self.assertEqual(state['events']['image'], [100, 1200])

    def test_desktop_catches_up_once_and_reports_recovery(self):
        report = {'checked': 1000, 'events': {'site': [800, 900], 'sync': [850, 0]}}
        seen, messages = alert.changes(1005, report, {})
        self.assertIn('已恢复', messages[0])
        self.assertIn('告警', messages[1])
        self.assertEqual(alert.changes(1010, report, seen)[1], [])
        updated = {'checked': 1100, 'events': {'site': [800, 900], 'sync': [850, 1050]}}
        _, messages = alert.changes(1110, updated, seen)
        self.assertEqual(len(messages), 1)
        self.assertIn('已恢复', messages[0])

    def test_monitor_outage_is_not_silent_or_repeated(self):
        seen = {}
        for attempt in range(4):
            seen, messages = alert.changes(1000, None, seen)
            self.assertEqual(bool(messages), attempt == 2)
        seen, messages = alert.changes(1000, {'checked': 700, 'events': {}}, seen)
        self.assertIn('未更新', messages[0])
        _, messages = alert.changes(1000, {'checked': 995, 'events': {}}, seen)
        self.assertIn('已恢复', messages[0])

    def test_export_rejects_arbitrary_paths(self):
        for command in ('', 'archive ../other', 'status; id', 'check'):
            self.assertEqual(monitor.export(command), 2)


if __name__ == '__main__':
    unittest.main()
