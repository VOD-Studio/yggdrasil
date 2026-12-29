"""覆盖素材缺失、同名留存冲突和桌面告警的恢复边界。"""

import importlib.machinery
import importlib.util
import json
from pathlib import Path
import tempfile
import time
import unittest
from unittest.mock import patch


def load(name):
    loader = importlib.machinery.SourceFileLoader(name, str(Path(__file__).with_name(name)))
    module = importlib.util.module_from_spec(importlib.util.spec_from_loader(name, loader))
    loader.exec_module(module)
    return module


verify = load('ygg-verify')
alert = load('ygg-alert')


class RestoreTests(unittest.TestCase):
    def test_asset_counts_alone_cannot_confirm_a_restore(self):
        for actual in ({'other.webp': 60}, {'photo.webp': 50}, {}):
            with self.assertRaisesRegex(ValueError, '1 项登记素材'):
                verify.verify_assets({'assets': {'photo.webp': 60}}, actual)
        actual = {'photo.webp': 60, 'orphan.webp': 50}
        self.assertEqual(verify.verify_assets({'assets': {'photo.webp': 60}}, actual)['assets'], 1)

    def test_an_existing_copy_is_verified_and_never_overwritten(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            archive = root / 'auto_20261229.cms'
            archive.write_bytes(b'first')
            verify.keep_verified(root, archive, verify.digest(archive))
            kept = root / 'verified' / archive.stem / archive.name
            first = kept.stat().st_ino
            verify.keep_verified(root, archive, verify.digest(archive))
            self.assertEqual(kept.stat().st_ino, first)
            archive.write_bytes(b'second')
            with self.assertRaisesRegex(ValueError, '拒绝覆盖'):
                verify.keep_verified(root, archive, verify.digest(archive))
            self.assertEqual(kept.read_bytes(), b'first')

    def test_wrong_digest_does_not_publish_a_verified_copy(self):
        with tempfile.TemporaryDirectory() as directory:
            root = Path(directory)
            archive = root / 'auto_20261229.cms'
            archive.write_bytes(b'corrupt')
            with self.assertRaisesRegex(ValueError, '校验失败'):
                verify.keep_verified(root, archive, '0' * 64)
            self.assertFalse((root / 'verified' / archive.stem).exists())

    def test_desktop_reports_stale_or_failed_rehearsal_and_missing_drive(self):
        with tempfile.TemporaryDirectory() as directory, patch.object(alert, 'ROOT', Path(directory)):
            root = Path(directory)
            drive = root / 'backup-drive'
            drive.symlink_to(root / 'mount')
            status = root / 'verify.json'
            now = int(time.time()) + 1
            status.write_text(json.dumps({'ok': False, 'time': now}))
            self.assertEqual(set(alert.backup_problems(now)), {'snapshot', 'verify'})
            dump = drive.resolve() / 'RUABackup/yggdrasil/snapshots/latest/db/yggdrasil.dump'
            dump.parent.mkdir(parents=True)
            dump.touch()
            status.write_text(json.dumps({'ok': True, 'time': now - 9 * 86400}))
            self.assertEqual(set(alert.backup_problems(now)), {'verify'})
            status.write_text(json.dumps({'ok': True, 'time': now}))
            self.assertEqual(alert.backup_problems(now), {})


if __name__ == '__main__':
    unittest.main()
