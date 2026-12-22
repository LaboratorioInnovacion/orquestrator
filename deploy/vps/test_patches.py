import tempfile
import time
import unittest
from pathlib import Path
from unittest.mock import patch

import patches


class PatchJobsTest(unittest.TestCase):
    def setUp(self):
        self.directory = tempfile.TemporaryDirectory()
        self.addCleanup(self.directory.cleanup)
        self.jobs = patches.Jobs(Path(self.directory.name))
        self.fingerprint = 'a' * 64

    def wait(self, job, state):
        for _ in range(200):
            updated = self.jobs.submit({'action': 'status', 'id': job['id']})
            if updated['state'] == state:
                return updated
            time.sleep(0.01)
        self.fail(f"expected {state}, got {updated['state']}")

    @patch.object(patches.Jobs, 'policy', return_value={'manual-node': 'manual', 'auto-node': 'patch'})
    @patch('patches.run_node')
    def test_preview_binds_single_approval(self, execute, _policy):
        execute.side_effect = [{'state': 'ready', 'fingerprint': self.fingerprint}, {'state': 'applied'}]
        with self.assertRaises(ValueError):
            self.jobs.submit({'action': 'preview', 'host': 'auto-node'})
        initial = self.jobs.submit({'action': 'preview', 'host': 'manual-node'})
        self.wait(initial, 'ready')
        approval = {'action': 'approve', 'id': initial['id'], 'fingerprint': self.fingerprint}
        with self.assertRaises(ValueError):
            self.jobs.submit(dict(approval, fingerprint='b' * 64))
        self.jobs.submit(approval)
        self.wait(initial, 'applied')
        with self.assertRaises(ValueError):
            self.jobs.submit(approval)
        execute.assert_called_with('manual-node', 'apply-reviewed', self.fingerprint)
        self.assertEqual(execute.call_count, 2)

    @patch.object(patches.Jobs, 'policy', return_value={'local': 'manual'})
    @patch('patches.run_node')
    def test_expired_approval_and_restart_never_apply(self, execute, _policy):
        job = dict(id='b' * 32, host='local', state='ready', expiresAt=time.time()-1,
                   result={'fingerprint': self.fingerprint})
        self.jobs.save(job)
        with self.assertRaises(ValueError):
            self.jobs.submit({'action': 'approve', 'id': job['id'], 'fingerprint': self.fingerprint})
        self.jobs.save(dict(job, state='applying'))
        reopened = patches.Jobs(Path(self.directory.name))
        self.assertEqual(reopened.load(job['id'])['state'], 'unknown')
        execute.assert_not_called()

    @patch.object(patches.Jobs, 'policy', return_value={'local': 'manual', 'other': 'manual'})
    def test_history_pages_stably_and_does_not_approve_superseded_preview(self, _policy):
        for index in range(21):
            self.jobs.save(dict(id=f'{index:032x}', host='local', state='ready',
                                createdAt=100, expiresAt=time.time()+60,
                                result={'fingerprint': self.fingerprint}))
        self.jobs.save(dict(id='b' * 32, host='other', state='applied', createdAt=200))
        first = self.jobs.submit({'action': 'history', 'host': 'local'})
        second = self.jobs.submit({'action': 'history', 'host': 'local', 'before': first['nextBefore']})
        self.assertEqual([job['id'] for job in first['jobs'] + second['jobs']],
                         [f'{index:032x}' for index in reversed(range(21))])
        self.assertIsNone(second['nextBefore'])
        self.assertNotIn('result', first['jobs'][0])
        with self.assertRaisesRegex(ValueError, 'otro servidor'):
            self.jobs.submit({'action': 'history', 'host': 'local', 'before': 'b' * 32})
        with self.assertRaisesRegex(ValueError, 'más reciente'):
            self.jobs.submit({'action': 'approve', 'id': '0' * 32, 'fingerprint': self.fingerprint})
