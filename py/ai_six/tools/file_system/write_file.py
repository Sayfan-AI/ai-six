import os

from ai_six.object_model import Tool, Parameter
from ai_six.tools.base.output import resolve_path


class WriteFile(Tool):
    def __init__(self, cwd: str | None = None):
        self.cwd = cwd or os.getcwd()
        super().__init__(
            name='write_file',
            description=(
                "Create or overwrite a file with the given content, creating parent directories as "
                f"needed. Relative paths are resolved against {self.cwd}. Prefer edit_file for changes to "
                "existing files."
            ),
            parameters=[
                Parameter(name='path', type='string', description='Path of the file to write'),
                Parameter(name='content', type='string', description='The full file content'),
            ],
            required={'path', 'content'},
        )

    def run(self, path: str, content: str, **kwargs) -> str:
        full_path = resolve_path(self.cwd, path)
        parent = os.path.dirname(full_path)
        if parent:
            os.makedirs(parent, exist_ok=True)
        data = content.encode()
        with open(full_path, 'wb') as f:
            f.write(data)
        return f'Wrote {len(data)} bytes to {full_path}'
