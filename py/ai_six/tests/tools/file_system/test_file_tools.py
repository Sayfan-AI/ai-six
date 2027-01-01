import os
import tempfile
import unittest

from ai_six.tools.file_system.edit_file import EditFile
from ai_six.tools.file_system.read_file import ReadFile
from ai_six.tools.file_system.write_file import WriteFile


class TestFileTools(unittest.TestCase):
    """Mirrors rs/src/tools/files.rs tests so both implementations behave the same."""

    def setUp(self):
        self.tmp = tempfile.TemporaryDirectory()
        self.cwd = self.tmp.name

    def tearDown(self):
        self.tmp.cleanup()

    def test_writes_reads_and_edits(self):
        out = WriteFile(self.cwd).run(path='sub/a.txt', content='one\ntwo\ntwo\n')
        self.assertTrue(out.startswith('Wrote 12 bytes'))

        read = ReadFile(self.cwd)
        self.assertEqual(read.run(path='sub/a.txt'), '     1\tone\n     2\ttwo\n     3\ttwo\n')
        self.assertEqual(read.run(path='sub/a.txt', offset=2, limit=1),
                         '     2\ttwo\n... (1 more lines; read again with offset=3)\n')

        edit = EditFile(self.cwd)
        with self.assertRaisesRegex(ValueError, 'occurs 2 times'):
            edit.run(path='sub/a.txt', old_string='two', new_string='2')
        with self.assertRaisesRegex(ValueError, 'not found'):
            edit.run(path='sub/a.txt', old_string='three', new_string='3')
        edit.run(path='sub/a.txt', old_string='one\n', new_string='1\n')
        out = edit.run(path='sub/a.txt', old_string='two', new_string='2', replace_all=True)
        self.assertTrue(out.startswith('Replaced 2 occurrences'))
        with open(os.path.join(self.cwd, 'sub/a.txt')) as f:
            self.assertEqual(f.read(), '1\n2\n2\n')

    def test_rejects_empty_and_no_op_edits(self):
        with open(os.path.join(self.cwd, 'a.txt'), 'w') as f:
            f.write('x')
        edit = EditFile(self.cwd)
        with self.assertRaises(ValueError):
            edit.run(path='a.txt', old_string='', new_string='y')
        with self.assertRaises(ValueError):
            edit.run(path='a.txt', old_string='x', new_string='x')

    def test_reads_empty_and_missing_files(self):
        open(os.path.join(self.cwd, 'empty.txt'), 'w').close()
        read = ReadFile(self.cwd)
        self.assertEqual(read.run(path='empty.txt'), '(empty file)')
        with self.assertRaises(FileNotFoundError):
            read.run(path='nope.txt')

    def test_preserves_crlf_line_endings(self):
        path = os.path.join(self.cwd, 'crlf.txt')
        with open(path, 'wb') as f:
            f.write(b'a\r\nb\r\n')
        self.assertEqual(ReadFile(self.cwd).run(path='crlf.txt'), '     1\ta\n     2\tb\n')
        EditFile(self.cwd).run(path='crlf.txt', old_string='b', new_string='c')
        with open(path, 'rb') as f:
            self.assertEqual(f.read(), b'a\r\nc\r\n')


if __name__ == '__main__':
    unittest.main()
