import os

from ai_six.object_model import Tool, Parameter
from ai_six.tools.base.output import resolve_path, to_int

DEFAULT_READ_LIMIT = 2000
MAX_LINE_CHARS = 2000


class ReadFile(Tool):
    def __init__(self, cwd: str | None = None):
        self.cwd = cwd or os.getcwd()
        super().__init__(
            name='read_file',
            description=(
                f"Read a text file and return its lines numbered like `cat -n`. Relative paths are "
                f"resolved against {self.cwd}. Returns up to limit lines (default {DEFAULT_READ_LIMIT}) starting "
                f"at the 1-based line offset (default 1); lines longer than {MAX_LINE_CHARS} characters "
                "are truncated."
            ),
            parameters=[
                Parameter(name='path', type='string', description='Path of the file to read'),
                Parameter(name='offset', type='integer', description='1-based line number to start from'),
                Parameter(name='limit', type='integer', description='Maximum number of lines to return'),
            ],
            required={'path'},
        )

    def run(self, path: str, offset=None, limit=None, **kwargs) -> str:
        full_path = resolve_path(self.cwd, path)
        offset = to_int(offset, 'offset')
        offset = 1 if offset is None else max(offset, 1)
        limit = to_int(limit, 'limit')
        limit = DEFAULT_READ_LIMIT if limit is None else max(limit, 1)
        with open(full_path, 'rb') as f:
            text = f.read().decode(errors='replace')
        if not text:
            return '(empty file)'
        # Split like Rust's str::lines(): on \n, dropping a trailing \r and a final empty line
        lines = text.split('\n')
        if lines[-1] == '':
            lines.pop()
        lines = [line[:-1] if line.endswith('\r') else line for line in lines]
        total = len(lines)
        if offset > total:
            return f'(file has {total} lines; offset {offset} is past the end)'
        start, end = offset - 1, min(offset - 1 + limit, total)
        out = []
        for number, line in enumerate(lines[start:end], start=offset):
            if len(line) > MAX_LINE_CHARS:
                line = line[:MAX_LINE_CHARS] + '... [line truncated]'
            out.append(f'{number:>6}\t{line}\n')
        if end < total:
            out.append(f'... ({total - end} more lines; read again with offset={end + 1})\n')
        return ''.join(out)
