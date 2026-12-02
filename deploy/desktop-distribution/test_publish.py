import hashlib
import json
from pathlib import Path
import tempfile
from types import SimpleNamespace
import unittest
from unittest.mock import patch
import xml.etree.ElementTree as ET

import publish


class PublisherTest(unittest.TestCase):
    def setUp(self):
        self.sandbox = tempfile.TemporaryDirectory()
        self.addCleanup(self.sandbox.cleanup)
        self.base = Path(self.sandbox.name)
        self.root = self.base / 'public' / 'codex'

    def sync(self, prepare):
        provider = SimpleNamespace(prepare=prepare, describe=lambda name: None)
        with patch.object(publish, 'import_module', return_value=provider):
            publish.sync('codex', self.base)

    def release(self, version, payload=b'original bytes'):
        def prepare(stage, previous):
            name = f'Codex-darwin-arm64-{version}.zip'
            (stage / name).write_bytes(payload)
            (stage / 'appcast.xml').write_text(
                f'<rss><channel><item><enclosure '
                f'url="https://persistent.oaistatic.com/product/{name}" '
                f'length="{len(payload)}" /></item></channel></rss>', encoding='utf-8')
            return version, {'appcast.xml': 'appcast.xml'}
        return prepare

    def catalog(self):
        return json.loads((self.root / 'api' / 'releases.json').read_bytes())['releases']

    def test_rewrites_feed_and_keeps_old_files_after_switching(self):
        self.sync(self.release('26.1120.50957'))
        first = self.catalog()[0]
        enclosure = ET.parse(self.root / 'latest' / 'appcast.xml').find('.//enclosure')
        package = next(asset for asset in first['assets'] if asset['name'].endswith('.zip'))
        self.assertEqual(enclosure.get('url'), 'https://codex-download.cloudrelay.cn' + package['url'])
        self.assertEqual(package['sha256'], hashlib.sha256(b'original bytes').hexdigest())
        self.sync(self.release('26.1123.91003', b'new bytes'))
        self.assertEqual([row['version'] for row in self.catalog()], ['26.1123.91003', '26.1120.50957'])
        self.assertEqual((self.root / package['url'].lstrip('/')).read_bytes(), b'original bytes')

    def test_failed_or_unchanged_sync_leaves_the_published_pointer(self):
        self.sync(self.release('26.1120.50957'))
        before = (self.root / '.current').readlink()
        self.sync(self.release('26.1120.50957'))
        self.assertEqual((self.root / '.current').readlink(), before)

        def broken(stage, previous):
            (stage / 'incomplete.zip').write_bytes(b'partial')
            raise ValueError('bad vendor signature')

        with self.assertRaisesRegex(ValueError, 'bad vendor signature'):
            self.sync(broken)
        with self.assertRaisesRegex(ValueError, 'older'):
            self.sync(self.release('26.1100.1'))
        self.assertEqual((self.root / '.current').readlink(), before)
