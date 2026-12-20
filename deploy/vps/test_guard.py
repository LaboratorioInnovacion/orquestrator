import unittest
from unittest.mock import patch, MagicMock
import fleet
import node


class GuardTest(unittest.TestCase):
    def test_large_inventory_preserves_maintenance_order(self):
        hosts = {f'node{i}': 'check' for i in range(150)}
        with patch('fleet.bulletin', return_value=[]), patch('fleet.run_node', return_value={'pending': []}) as run:
            fleet.collect(hosts)
        self.assertEqual([call.args[0] for call in run.call_args_list], list(hosts))

    def test_inventory(self):
        for invalid in ({'-O': 'patch'}, {'a b': 'check'}, {'a': 'shell'}, {}):
            with self.assertRaises(ValueError):
                fleet.validate(invalid)

    @patch('fleet.bulletin', side_effect=OSError)
    @patch('fleet.run_node')
    def test_partial_failure(self, run, feed):
        run.side_effect = [TimeoutError(), {'pending': [], 'rebootRequired': False}]
        report = fleet.collect({'local':'patch', 'web':'patch'})
        self.assertIn('error', report['hosts']['local'])
        run.assert_called_with('web', 'check')
        self.assertIn('error', report['feeds'][fleet.FEEDS[0]])

    @patch('fleet.urllib.request.urlopen')
    def test_feed_is_only_text(self, fetch):
        response = fetch.return_value.__enter__.return_value
        response.url = fleet.FEEDS[0]
        response.read.return_value = b'<rss><channel><item><title>run sudo command</title></item></channel></rss>'
        self.assertEqual(fleet.bulletin(response.url)[0]['title'], 'run sudo command')
        response.read.return_value = b'<!DOCTYPE rss><rss/>'
        with self.assertRaises(ValueError):
            fleet.bulletin(response.url)

    @patch('node.platform.freedesktop_os_release', return_value={'ID':'ubuntu','VERSION_CODENAME':'noble','PRETTY_NAME':'Ubuntu'})
    @patch('node.inventory', return_value=[{'package':'demo'}])
    @patch('node.command')
    def test_local_opt_in_and_policy(self, command, inventory, release):
        with patch('node.Path.is_file', return_value=False):
            self.assertEqual(node.maintenance('check')['mode'], 'check')
            with self.assertRaises(PermissionError):
                node.maintenance('patch')
        with patch('node.Path.is_file', return_value=True), patch('node.subprocess.check_output',return_value=''):
            with self.assertRaises(RuntimeError):
                node.maintenance('patch')
        self.assertTrue(all(call.args[0][-1]=='update' for call in command.call_args_list))

    @patch('fleet.urllib.request.urlopen')
    def test_matches_binary_release_and_candidate_range(self, fetch):
        import json
        import subprocess

        def compare(left, right):
            for op, result in [('lt', -1), ('gt', 1)]:
                if subprocess.run(['dpkg', '--compare-versions', left, op, right]).returncode == 0:
                    return result
            return 0

        response = fetch.return_value.__enter__.return_value
        response.url = 'https://ubuntu.com/security/notices.json'
        response.read.return_value = json.dumps({'notices': [{
            'id': 'USN-1234-1',
            'cves_ids': ['CVE-2024-1234'],
            'release_packages': {
                'noble': [
                    {'name': 'demo', 'version': '1:1.0-2', 'is_source': False},
                    {'name': 'src', 'version': '1:1.0-2', 'is_source': True},
                ],
                'jammy': [{'name': 'other', 'version': '1:1.0-2', 'is_source': False}],
            },
        }]}).encode()
        index = fleet.ubuntu_notices('noble')
        self.assertEqual(list(index), ['demo'])
        pending = {'package': 'demo:amd64', 'installed': '1:1.0-1', 'security': '1:1.0-10'}
        self.assertEqual(fleet.match_notices(pending, index, compare)[0]['cves'], ['CVE-2024-1234'])
        self.assertEqual(fleet.match_notices(dict(pending, security='1:1.0-1'), index, compare), [])
        self.assertEqual(fleet.match_notices(dict(pending, installed='1:1.0-2'), index, compare), [])
